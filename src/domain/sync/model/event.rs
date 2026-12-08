//! 领域事件 — 与 proto Event / EventType 一致

pub use flare_im_core_protocol::common::{Event, EventType};
pub use flare_im_core_protocol::common::{
    MarkEvent, MessageDeleteEvent, PinEvent, ReactionEvent, ReadReceiptEvent, UnmarkEvent,
    UnpinEvent,
};
