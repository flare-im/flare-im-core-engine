//! 会话装配和持有的观察视图句柄。
//!
//! 窗口状态机在 `application::queries`，持有打开中视图与刷新任务的是 `runtime::view`。

use std::sync::Arc;

use super::TimelineReads;
use crate::domain::sync::port::SessionSyncRunner;
use crate::events::EventBus;
use crate::runtime::sync::scheduler::AttentionRegistry;
use crate::runtime::timeline::view::ViewEngine;

#[derive(Clone)]
pub struct ViewApi {
    pub(crate) engine: ViewEngine,
}

impl ViewApi {
    pub(crate) fn for_session(self, watch: crate::runtime::session::SessionEndWatch) -> Self {
        Self {
            engine: self.engine.for_session(watch),
        }
    }

    pub(crate) fn from_reads(
        timeline: TimelineReads,
        session_sync: Option<Arc<dyn SessionSyncRunner>>,
        bus: EventBus,
        attention: AttentionRegistry,
        media: Option<Arc<dyn crate::domain::media::port::MediaServiceAdapter>>,
    ) -> Self {
        Self {
            engine: ViewEngine::new(timeline, session_sync, bus, attention, media),
        }
    }
}
