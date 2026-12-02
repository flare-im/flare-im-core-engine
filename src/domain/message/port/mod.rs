pub(crate) mod outbox;
pub(crate) mod queue;
mod send;
pub(crate) mod store;

pub use send::*;

pub(crate) type RemoteMessage<'a> = std::pin::Pin<
    Box<
        dyn std::future::Future<Output = crate::error::Result<Option<crate::domain::IMMessage>>>
            + Send
            + 'a,
    >,
>;

/// Looks up the visible message at an exact conversation sequence.
pub(crate) trait RemoteMessageLookup: Send + Sync {
    fn message_at_seq<'a>(&'a self, conversation_id: &'a str, seq: u64) -> RemoteMessage<'a>;
}
