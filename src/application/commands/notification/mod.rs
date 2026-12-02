//! Notification handler registration and inbound projection.

pub(crate) mod alert;
mod inbound;
mod registry;

pub use inbound::{NotificationInboundPipeline, partition_notification_durability};
pub use registry::NotificationHandlerRegistry;
