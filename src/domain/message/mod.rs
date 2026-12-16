pub mod model;
pub(crate) mod policy;

pub use crate::domain::message::model::actor::{MessageActor, ResolvedMessage};
pub use crate::domain::message::model::draft::MessageDraftService;
pub use crate::domain::message::model::locator::MessageLocatorService;
pub use crate::domain::message::model::reactions::normalized_reactions;
pub use crate::domain::message::model::transport::{MessageTransportAction, PendingAction};
pub(crate) use crate::domain::message::policy::delivery::APP_UNAVAILABLE_REASON;
pub use crate::domain::message::policy::delivery::{
    DeliveryLocalSnapshot, InFlightReconcileDecision, IncomingMessageConvergenceDecision,
    MessageDeliveryService, MessageSendFailureKind, PendingDispatchDecision,
    REASON_MAX_RETRIES_EXCEEDED, REASON_ORPHAN_RECOVERED, REASON_PENDING_ANOTHER_ACCOUNT,
    REASON_RECONCILED_FAILED, REASON_SEND_FAILED_BEFORE_ACK_MAX_RETRIES,
    REASON_TIMEOUT_AFTER_RETRIES, RetryDecision, SEND_FAILURE_KIND_PARAM, SEND_FAILURE_OPERATION,
    SendFailure, classified_send_error,
};
pub(crate) use crate::domain::message::policy::edit::inbound_edit_allowed;
pub use crate::domain::message::policy::forward::{
    ForwardMessagesRequest, ForwardMessagesResponse, ForwardRefusal, ForwardRefusalScope,
    ForwardUnit, forward_refusal_scope, plan_forward_units,
};
pub(crate) use crate::domain::message::policy::mutation::{
    DELETE_SCOPE_CONVERSATION_GLOBAL, DELETE_SCOPE_USER_PRIVATE, DELETE_TYPE_SOFT,
};
pub use crate::domain::message::policy::mutation::{
    MessageLocalUpdate, MessageMutationPlan, MessageMutationService,
};
pub(crate) use crate::domain::message::policy::pending_action::queue_pending_action;

pub mod port;

pub mod event;
