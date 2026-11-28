//! 领域层：消息、会话、用户展示模型；协议模型（与 flare_proto 对齐）、内容构建与解码、
//! 状态机、错误契约与领域端口也在这里。
//!
//! 所有模型均包含展示用**显示名称（display_name）**与**头像（avatar_url）**，
//! 由本地 UserProfile 缓存或同步填充，供 UI 列表与详情展示。

pub mod config;
pub mod content;
pub mod conversation;
pub mod fsm;
pub mod link;
pub mod media;
pub mod message;
pub mod notification;
mod notification_alert;
mod repository;
pub mod session;
pub mod sync;
pub mod timeline;
pub mod transaction;
pub mod util;

pub use crate::domain::media::model::cache::{
    DEFAULT_MEDIA_CACHE_MAX_BYTES, MediaCacheEntryVo, MediaCacheStatsVo, UserDownloadDirectoryVo,
    UserFileDownloadResultVo,
};
pub use crate::domain::media::model::download_manifest::{
    DownloadManifestState, MediaDownloadManifestVo, MediaDownloadPartVo,
};
pub use crate::domain::media::model::progressive::{
    MediaProgressiveEvent, MediaProgressiveStage, MediaProgressiveState,
};
pub use crate::domain::media::model::save::{
    MediaSaveKind, MediaSavePlanItem, MediaSavePlanResponse, MediaSavedKeyRequest,
    MediaSavedKeyResponse, SaveMessageMediaRequest, SaveMessageMediaResponse, SavedMediaFile,
    media_save_targets, media_saved_key,
};
pub use crate::domain::media::model::upload_manifest::{
    DirectUploadTransportKindVo, MediaUploadManifestVo, MediaUploadPartVo, UploadManifestState,
    UploadSourceKind,
};
pub use crate::domain::message::model::outbox::PendingSendVo;
pub use crate::domain::people::model::profile::UserProfile;
pub use crate::domain::people::policy::display_name::{
    ConversationTitleInput, DisplayName, MAX_TITLE_MEMBER_NAMES, NameEntity, NameSource,
    ParticipantDisplaySnapshot, PersonNameCandidates, business_name, conversation_shows_person,
    group_is_titled_by_members, id_tail, member_nicknames_apply, real_name,
    resolve_conversation_title, resolve_person_name, stored_name_is_an_id,
};
pub use crate::domain::sync::model::cursor::SyncCursorVo;
pub use conversation::*;
pub use message::*;
pub use repository::plugin_bundle_storage_repository::{
    bundle_storage_error, bundle_storage_quota_exceeded, is_bundle_storage_quota_error,
};
pub use repository::plugin_command_repository::{command_error, valid_key};
pub use repository::plugin_consent_repository::{consent_error, valid_consent_key};
pub use repository::*;
pub use sync::*;
pub use timeline::{SeqRange, TimelineCoverage};

// 协议模型（与 flare_proto 对齐），对外经 `lib.rs` 的 `model` 门面。
pub use crate::domain::conversation::model::user_settings::{
    EXT_NOTIFY_ALL, EXT_SETTINGS_DIRTY, EXT_USER_SETTINGS_VERSION, apply_remote_settings_version,
    is_settings_dirty, mark_settings_dirty, notify_all, set_notify_all, set_notify_all_in,
    user_settings_version,
};
pub use crate::domain::media::model::progress::{
    FileDownloadProgress, FileDownloadProgressCallback, UploadPhase, UploadProgress,
    UploadProgressCallback, UserFileDownloadRequest,
};
pub use crate::domain::message::model::receipt::{
    MessageReadSummary, MessageReceiptStatus, MessageReceiptView,
};
pub use crate::domain::message::model::search::{
    ConversationListQuery, MessageSearchKind, MessageSearchQuery,
};
pub use crate::domain::message::port::queue::ReliableSendQueuePort;
pub use crate::domain::sync::model::event::{Event, EventType};
pub use content::{
    BuildCardRequest, BuildLinkCardRequest, BuildLocationRequest, BuildMiniProgramRequest,
    BuildRichDocRequest, BuildScheduleRequest, BuildStickerRequest, BuiltContent, ContentBuilder,
    DEFAULT_STICKER_DISPLAY_SIDE, DecodedContent, Elem, MessagePreviewElem, NormalizeOutput,
    PreviewStoragePayload, RichDocDerived, RichDocV2Error, decode_content, decode_content_bytes,
    decoded_content_to_elem, derive_from_json_str, derive_from_value, normalize_from_doc_json,
    normalize_from_html, normalize_from_markdown, validate_doc_json,
};
pub use conversation::model::{Conversation, ConversationParticipant};
pub use fsm::{
    MessageState, MessageStateEvent, MessageStateFsm, SyncFsm, SyncState, SyncTransition,
};
pub use media::{
    MediaAccessUrl, MediaDestinationDescriptor, MediaDestinationKind, MediaResolvedAccess,
    RenderableMedia, RenderableMediaKind, UploadOptions, UploadPurpose, UploadedMedia,
};
pub use message::model::references::{ConfirmationRequest, MessageKey, SendConfirmation};
pub use message::model::{
    ConversationType, DeleteScope, DeleteType, IMMessage, MarkType, Message, MessageSource,
    MessageStatus, MessageType, ReactionAction, SendAck,
};
pub use people::model::refs::{MemberRef, UserRef};
pub use session::{model::SdkState, port::ConnectTokenRefresher};
pub use sync::model::{
    ConversationHistoryBackfillResponse, ConversationVersion, StartupHomeSyncRequest,
    StartupHomeSyncResponse, SyncConversationSummariesRequest, SyncConversationSummariesResponse,
};
pub use timeline::model::{
    BootstrapHomeTimelineRequest, CloseViewRequest, CloseViewResponse,
    ConversationTimelineSnapshot, HomeTimelineSnapshot, LoadNewerTimelineViewRequest,
    LoadOlderTimelineViewRequest, OpenConversationListViewRequest, OpenConversationTimelineRequest,
    OpenTimelineViewRequest, TimelineAnchor, TimelineSyncState, TimelineViewPageResponse,
    TimelineViewRequest, TimelineViewSnapshot, ViewDelta, ViewDeltaKind, ViewDeltaOp,
    ViewOpenResponse, ViewSnapshot, ViewUpdate, ViewUpdateKind, normalized_conversation_limit,
    normalized_message_limit,
};

pub(crate) mod people;
