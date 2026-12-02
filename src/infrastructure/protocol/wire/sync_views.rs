//! JSON representations of the published Engine models.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::sync::model::{
    ConversationHistoryBackfillResponse, ConversationVersion, StartupHomeSyncRequest,
    StartupHomeSyncResponse, SyncConversationSummariesRequest, SyncConversationSummariesResponse,
};
use crate::domain::timeline::model::HomeTimelineSnapshot;

/// Version stamp used by sync summary reconciliation.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "ConversationVersion", default, rename_all = "camelCase")]
#[schemars(rename = "ConversationVersion")]
struct ConversationVersionWire {
    pub conversation_id: String,
    pub version: u64,
}

impl Default for ConversationVersionWire {
    fn default() -> Self {
        let ConversationVersion {
            conversation_id,
            version,
        } = ConversationVersion::default();
        Self {
            conversation_id,
            version,
        }
    }
}

/// Request for summary sync with client-known conversation versions.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(
    remote = "SyncConversationSummariesRequest",
    default,
    rename_all = "camelCase"
)]
#[schemars(rename = "SyncConversationSummariesRequest")]
struct SyncConversationSummariesRequestWire {
    pub known_versions: Vec<ConversationVersion>,
}

impl Default for SyncConversationSummariesRequestWire {
    fn default() -> Self {
        let SyncConversationSummariesRequest { known_versions } =
            SyncConversationSummariesRequest::default();
        Self { known_versions }
    }
}

/// Conversations whose local version is missing or newer than the caller's snapshot.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(
    remote = "SyncConversationSummariesResponse",
    default,
    rename_all = "camelCase"
)]
#[schemars(rename = "SyncConversationSummariesResponse")]
struct SyncConversationSummariesResponseWire {
    pub changed_conversations: Vec<ConversationVersion>,
}

impl Default for SyncConversationSummariesResponseWire {
    fn default() -> Self {
        let SyncConversationSummariesResponse {
            changed_conversations,
        } = SyncConversationSummariesResponse::default();
        Self {
            changed_conversations,
        }
    }
}

/// Result of direct local-store historical backfill for one conversation.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(
    remote = "ConversationHistoryBackfillResponse",
    default,
    rename_all = "camelCase"
)]
#[schemars(rename = "ConversationHistoryBackfillResponse")]
struct ConversationHistoryBackfillResponseWire {
    pub conversation_id: String,
    pub pages_loaded: u32,
    pub oldest_seq_before: u64,
    pub oldest_seq_after: u64,
    pub has_more: bool,
    pub completed: bool,
}

impl Default for ConversationHistoryBackfillResponseWire {
    fn default() -> Self {
        let ConversationHistoryBackfillResponse {
            conversation_id,
            pages_loaded,
            oldest_seq_before,
            oldest_seq_after,
            has_more,
            completed,
        } = ConversationHistoryBackfillResponse::default();
        Self {
            conversation_id,
            pages_loaded,
            oldest_seq_before,
            oldest_seq_after,
            has_more,
            completed,
        }
    }
}

/// Core-owned startup sync policy shared by all platform SDKs.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "StartupHomeSyncRequest", default, rename_all = "camelCase")]
#[schemars(rename = "StartupHomeSyncRequest")]
struct StartupHomeSyncRequestWire {
    pub conversation_limit: u32,
    pub start_background_convergence: bool,
    pub backfill_visible_histories: bool,
    pub history_backfill_limit: i32,
    pub history_backfill_max_pages_per_conversation: u32,
    pub history_backfill_max_conversations: u32,
}

impl Default for StartupHomeSyncRequestWire {
    fn default() -> Self {
        let StartupHomeSyncRequest {
            conversation_limit,
            start_background_convergence,
            backfill_visible_histories,
            history_backfill_limit,
            history_backfill_max_pages_per_conversation,
            history_backfill_max_conversations,
        } = StartupHomeSyncRequest::default();
        Self {
            conversation_limit,
            start_background_convergence,
            backfill_visible_histories,
            history_backfill_limit,
            history_backfill_max_pages_per_conversation,
            history_backfill_max_conversations,
        }
    }
}

/// First usable home snapshot plus diagnostics about the startup sync path.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "StartupHomeSyncResponse", default, rename_all = "camelCase")]
#[schemars(rename = "StartupHomeSyncResponse")]
struct StartupHomeSyncResponseWire {
    pub snapshot: HomeTimelineSnapshot,
    pub served_from_local: bool,
    pub cold_sync_performed: bool,
    pub background_convergence_started: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub degraded_reason: Option<String>,
}

impl Default for StartupHomeSyncResponseWire {
    fn default() -> Self {
        let StartupHomeSyncResponse {
            snapshot,
            served_from_local,
            cold_sync_performed,
            background_convergence_started,
            degraded_reason,
        } = StartupHomeSyncResponse::default();
        Self {
            snapshot,
            served_from_local,
            cold_sync_performed,
            background_convergence_started,
            degraded_reason,
        }
    }
}

model_wire!(ConversationVersion, ConversationVersionWire);
model_wire!(
    SyncConversationSummariesRequest,
    SyncConversationSummariesRequestWire
);
model_wire!(
    SyncConversationSummariesResponse,
    SyncConversationSummariesResponseWire
);
model_wire!(
    ConversationHistoryBackfillResponse,
    ConversationHistoryBackfillResponseWire
);
model_wire!(StartupHomeSyncRequest, StartupHomeSyncRequestWire);
model_wire!(StartupHomeSyncResponse, StartupHomeSyncResponseWire);
