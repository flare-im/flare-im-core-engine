//! 设置页「提醒」三组的乐观保存：改了先显示，后台保存；同一时间只发一次保存，只带变了的项，
//! 基于上一次答复的版本；保存途中又改了，等这一次答复后接着发。保存失败时重新读服务端的值
//! （别的设备先改了会让基于旧版本的保存被拒，这样也一并读到）并退回去。
//!
//! 状态跟着 NotifyCenter，换账号时随会话一起丢掉。

use std::sync::Mutex;

use tokio::sync::Notify;

use crate::domain::notification::{
    NotificationAlertPreferences, NotificationAlertSaveResult, UserNotificationSettings,
    alert_preferences_of, alert_update_of,
};
use crate::domain::timeline::model::ReadResult;
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::runtime::notification::center::NotifyCenter;

#[derive(Default)]
pub(crate) struct AlertStore {
    state: Mutex<AlertState>,
    settled: Notify,
}

#[derive(Default)]
struct AlertState {
    /// 服务端最近一次答复的设置。
    stored: Option<UserNotificationSettings>,
    /// 页面显示的值。
    value: Option<NotificationAlertPreferences>,
    /// 还没保存出去的新值和它的改动号。
    wanted: Option<(u64, NotificationAlertPreferences)>,
    /// 发出的最后一个改动号。
    ticket: u64,
    saving: bool,
    /// 这一轮保存里有过失败。
    failed: bool,
    /// 最近落定的一轮覆盖到的改动号与结果。
    settled_ticket: u64,
    settled_failed: bool,
}

impl AlertStore {
    fn lock(&self) -> std::sync::MutexGuard<'_, AlertState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

/// 跑保存的那次调用结束（含被取消）时落定这一轮，等着的改动都放行。
struct SavingRound<'a>(&'a AlertStore);

impl Drop for SavingRound<'_> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.saving = false;
        state.settled_ticket = state.ticket;
        state.settled_failed = std::mem::take(&mut state.failed);
        drop(state);
        self.0.settled.notify_waiters();
    }
}

impl NotifyCenter {
    /// Read the local settings view and keep its optimistic value while a save is pending.
    pub(crate) async fn alert_preferences(
        &self,
    ) -> Result<ReadResult<Option<NotificationAlertPreferences>>> {
        let read = self.settings().await?;
        let mut state = self.alert_store.lock();
        let value = if state.saving {
            state.value
        } else {
            read.value.map(|settings| {
                let value = alert_preferences_of(&settings, state.value.as_ref());
                state.stored = Some(settings);
                state.value = Some(value);
                value
            })
        };
        Ok(ReadResult {
            value,
            freshness: read.freshness,
        })
    }

    /// `notification.change_alert_preferences`：页面改了一行。等这次改动落定后答复；之后又改了的，
    /// 答复带 `superseded`。没读过设置时不收。
    pub(crate) async fn change_alert_preferences(
        &self,
        next: NotificationAlertPreferences,
    ) -> Result<NotificationAlertSaveResult> {
        let store = &self.alert_store;
        let (ticket, run) = {
            let mut state = store.lock();
            if state.stored.is_none() {
                return Err(CoreSdkError::localized(
                    ErrorCode::InvalidParameter,
                    "read the alert preferences before changing them",
                ));
            }
            state.ticket += 1;
            let ticket = state.ticket;
            state.value = Some(next);
            state.wanted = Some((ticket, next));
            let run = !state.saving;
            state.saving = true;
            (ticket, run)
        };
        if run {
            let _round = SavingRound(store);
            self.save_alert_preferences().await;
        }
        loop {
            let settled = store.settled.notified();
            tokio::pin!(settled);
            settled.as_mut().enable();
            {
                let state = store.lock();
                if state.settled_ticket >= ticket {
                    return Ok(NotificationAlertSaveResult {
                        value: state.value.unwrap_or(next),
                        save_failed: state.settled_failed,
                        superseded: state.settled_ticket > ticket,
                    });
                }
            }
            settled.await;
        }
    }

    async fn save_alert_preferences(&self) {
        let store = &self.alert_store;
        loop {
            let (ticket, target, update) = {
                let mut state = store.lock();
                let (Some(base), Some((ticket, target))) = (state.stored.as_ref(), state.wanted)
                else {
                    return;
                };
                let Some(update) = alert_update_of(base, &target) else {
                    state.wanted = None;
                    return;
                };
                (ticket, target, update)
            };
            match self.update_settings(update).await {
                Ok(saved) => {
                    let mut state = store.lock();
                    let shown = alert_preferences_of(&saved, Some(&target));
                    state.stored = Some(saved);
                    if state.wanted.is_some_and(|(wanted, _)| wanted == ticket) {
                        state.wanted = None;
                        state.value = Some(shown);
                        return;
                    }
                }
                Err(error) => {
                    tracing::debug!(%error, "notification alert preferences not saved");
                    {
                        let mut state = store.lock();
                        state.failed = true;
                        state.wanted = None;
                    }
                    let current = self.refresh_settings().await.ok();
                    let mut state = store.lock();
                    if let Some(current) = current {
                        state.stored = Some(current);
                    }
                    if state.wanted.is_none() {
                        let shown = state.value;
                        state.value = state
                            .stored
                            .as_ref()
                            .map(|stored| alert_preferences_of(stored, shown.as_ref()));
                        return;
                    }
                }
            }
        }
    }
}
