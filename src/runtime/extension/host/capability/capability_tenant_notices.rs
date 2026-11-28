//! Tenant config notices (`DataPacket.tenant_notice`): "topic `T` of this
//! tenant moved to version `V`". The notices of a topic that arrive before it is
//! handled merge into the newest one, and a topic is handled after a random part
//! of the notice's spread (never sooner than a spread after the last time), so a
//! tenant's clients do not all re-read in the same instant.
//!
//! The plugin catalog (`flare.plugin.catalog`) is the SDK's own topic: its
//! notice invalidates the catalog at once and announces
//! `PluginEvent::CatalogChanged` to hosts. Any other topic belongs to an extension and is announced as
//! `SdkEvent::Extension` from [`TENANT_NOTICE_SOURCE`], named by the topic, with
//! `{"version": "<decimal>", "tenantWide": bool}`. Core never interprets a topic.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use flare_proto::common::TenantNotice;
use rand::Rng;

use crate::events::{
    EventBus, ExtensionEvent, PLUGIN_CATALOG_TOPIC, PluginEvent, SdkEvent, TENANT_NOTICE_SOURCE,
};
use crate::runtime::TenantNoticePort;
use crate::runtime::executor::delay;
use crate::runtime::executor::now_millis;
use crate::runtime::executor::spawn_background;
use crate::runtime::extension::host::capability::CapabilityApi;

/// The shortest and the longest spread honored, whatever a notice says.
pub(super) const MIN_SPREAD_MS: u64 = 3_000;
pub(super) const MAX_SPREAD_MS: u64 = 60_000;
/// Topics tracked at once; a tenant has a handful.
const MAX_TOPICS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Pending {
    pub version: u64,
    pub tenant_wide: bool,
}

/// When to handle one topic: once per burst of notices, at least a spread
/// after the previous time.
#[derive(Debug, Default)]
pub(super) struct NoticeWindow {
    pending: Option<Pending>,
    last_handled_at_ms: Option<u64>,
}

impl NoticeWindow {
    /// Records a notice at `now_ms`. Returns the delay of the handling it
    /// schedules (`jitter_ms` capped at `spread_ms`, and never sooner than a
    /// spread after the last handling), or `None` when one is already
    /// scheduled: that one handles the newest version.
    pub(super) fn notice(
        &mut self,
        notice: Pending,
        now_ms: u64,
        jitter_ms: u64,
        spread_ms: u64,
    ) -> Option<u64> {
        let scheduled = self.pending.is_some();
        let newest = match self.pending {
            Some(pending) if pending.version >= notice.version => Pending {
                tenant_wide: pending.tenant_wide || notice.tenant_wide,
                ..pending
            },
            Some(pending) => Pending {
                tenant_wide: pending.tenant_wide || notice.tenant_wide,
                ..notice
            },
            None => notice,
        };
        self.pending = Some(newest);
        if scheduled {
            return None;
        }
        let gap_ms = self
            .last_handled_at_ms
            .map_or(0, |last| (last + spread_ms).saturating_sub(now_ms));
        Some(jitter_ms.min(spread_ms).max(gap_ms))
    }

    /// The notice to handle at `now_ms`; `None` when nothing is pending.
    pub(super) fn take(&mut self, now_ms: u64) -> Option<Pending> {
        let pending = self.pending.take()?;
        self.last_handled_at_ms = Some(now_ms);
        Some(pending)
    }
}

fn spread_of(notice: &TenantNotice) -> u64 {
    u64::from(notice.spread_ms).clamp(MIN_SPREAD_MS, MAX_SPREAD_MS)
}

fn random_jitter_ms(spread_ms: u64) -> u64 {
    rand::thread_rng().gen_range(0..=spread_ms)
}

/// [`TenantNoticePort`] of a client: refreshes the plugin catalog and announces
/// the other topics to extensions on its event bus.
#[derive(Clone)]
pub(crate) struct TenantNotices {
    capability: CapabilityApi,

    bus: EventBus,
    windows: Arc<Mutex<HashMap<String, NoticeWindow>>>,
    jitter_ms: fn(u64) -> u64,
}

impl TenantNotices {
    pub(crate) fn new(capability: CapabilityApi, bus: EventBus) -> Self {
        Self::with_jitter(capability, bus, random_jitter_ms)
    }

    fn with_jitter(capability: CapabilityApi, bus: EventBus, jitter_ms: fn(u64) -> u64) -> Self {
        Self {
            capability,
            bus,
            windows: Arc::new(Mutex::new(HashMap::new())),
            jitter_ms,
        }
    }

    fn windows(&self) -> std::sync::MutexGuard<'_, HashMap<String, NoticeWindow>> {
        self.windows.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn handle(&self, topic: &str) {
        let Some(pending) = self
            .windows()
            .get_mut(topic)
            .and_then(|window| window.take(now_millis()))
        else {
            return;
        };
        if topic == PLUGIN_CATALOG_TOPIC {
            // Re-announce the recent plugin cards against the fresh catalog, then tell hosts
            // to read their plugin entries again.
            if let Err(error) = self.capability.invalidate_plugin_catalog().await {
                tracing::debug!(target: "flare_sdk.plugin", %error, "plugin catalog invalidation failed");
            }
            self.capability.refresh_bundle_sessions().await;
            self.bus
                .publish(SdkEvent::Plugin(PluginEvent::CatalogChanged {
                    version: pending.version.to_string(),
                }));
            return;
        }
        let payload = serde_json::json!({
            "version": pending.version.to_string(),
            "tenantWide": pending.tenant_wide,
        });
        self.bus.publish(SdkEvent::Extension(ExtensionEvent {
            source: TENANT_NOTICE_SOURCE.to_string(),
            event_type: topic.to_string(),
            payload: payload.to_string().into_bytes(),
        }));
    }
}

impl TenantNoticePort for TenantNotices {
    fn notice(&self, notice: TenantNotice) {
        if notice.topic.is_empty() || notice.version == 0 {
            return;
        }
        if notice.topic == PLUGIN_CATALOG_TOPIC {
            // Reads in flight now answer for the old catalog: never share them.
            self.capability.invalidate_catalog_reads();
        }
        let spread_ms = spread_of(&notice);
        let jitter_ms = (self.jitter_ms)(spread_ms);
        let pending = Pending {
            version: notice.version,
            tenant_wide: notice.tenant_wide,
        };
        let scheduled = {
            let mut windows = self.windows();
            if windows.len() >= MAX_TOPICS && !windows.contains_key(&notice.topic) {
                tracing::debug!(topic = %notice.topic, "too many tenant notice topics; dropped");
                return;
            }
            windows.entry(notice.topic.clone()).or_default().notice(
                pending,
                now_millis(),
                jitter_ms,
                spread_ms,
            )
        };
        let Some(delay_ms) = scheduled else {
            return;
        };
        let this = self.clone();
        spawn_background(async move {
            delay(Duration::from_millis(delay_ms)).await;
            this.handle(&notice.topic).await;
        });
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/capability_tenant_notices/tests.rs"]
mod tests;
