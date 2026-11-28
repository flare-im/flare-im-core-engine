mod actor;
mod content_policy;
mod delivery;
mod draft;
mod edit_policy;
mod forward;
mod locator;
pub mod model;
mod mutation;
mod reactions;
mod transport;

pub use actor::{MessageActor, ResolvedMessage};
pub use content_policy::MessageContentPolicy;
pub(crate) use delivery::TENANT_UNAVAILABLE_REASON;
pub use delivery::{
    DeliveryLocalSnapshot, InFlightReconcileDecision, IncomingMessageConvergenceDecision,
    MessageDeliveryService, MessageSendFailureKind, PendingDispatchDecision,
    REASON_MAX_RETRIES_EXCEEDED, REASON_ORPHAN_RECOVERED, REASON_PENDING_ANOTHER_ACCOUNT,
    REASON_RECONCILED_FAILED, REASON_SEND_FAILED_BEFORE_ACK_MAX_RETRIES,
    REASON_TIMEOUT_AFTER_RETRIES, RetryDecision, SEND_FAILURE_KIND_PARAM, SEND_FAILURE_OPERATION,
    SendFailure, classified_send_error,
};
pub use draft::MessageDraftService;
pub(crate) use edit_policy::inbound_edit_allowed;
pub use forward::{
    ForwardMessagesRequest, ForwardMessagesResponse, ForwardRefusal, ForwardRefusalScope,
    ForwardUnit, forward_refusal_scope, plan_forward_units,
};
pub use locator::MessageLocatorService;
pub(crate) use mutation::{
    DELETE_SCOPE_CONVERSATION_GLOBAL, DELETE_SCOPE_USER_PRIVATE, DELETE_TYPE_SOFT,
};
pub use mutation::{MessageLocalUpdate, MessageMutationPlan, MessageMutationService};
pub use reactions::normalized_reactions;
pub use transport::MessageTransportAction;

pub mod port;

pub mod event;
