//! Flare IM Core SDK.
//!
//! This crate is the client-side source of truth for IM behavior: reliable
//! send, local pending state, sync convergence, message projections, protocol
//! mapping, and extension dispatch. Platform bindings adapt this API instead
//! of duplicating delivery or synchronization rules.

#![recursion_limit = "256"]
#![cfg_attr(
    not(test),
    deny(
        clippy::await_holding_lock,
        clippy::expect_used,
        clippy::panic,
        clippy::unwrap_used
    )
)]

// Internal modules stay crate-private; the public facades below (`client`, `content`, `model`,
// `spi`, `event`, `plugin`, `storage`, `prelude`) are the only SDK surface.
// `api` and `events` shadow the `client::api` / `client::events` names the root glob re-exports;
// outside the crate those stay reachable as `client::api` and `client::events`.
#[allow(dead_code, unused_imports, hidden_glob_reexports)]
pub(crate) mod api;
#[allow(dead_code, unused_imports)]
pub(crate) mod application;
#[allow(dead_code, unused_imports)]
pub(crate) mod domain;
pub(crate) mod error;
#[allow(dead_code, unused_imports, hidden_glob_reexports)]
pub(crate) mod events;
#[allow(dead_code, unused_imports)]
pub(crate) mod extension;
#[allow(dead_code, unused_imports)]
pub(crate) mod infrastructure;
#[allow(dead_code, unused_imports)]
pub(crate) mod runtime;

/// Reading JSON text the way the browser bundle keeps small ([`shared::util::json`]).
pub use crate::domain::content::policy::json;
/// Re-export serialization crates for platform binding runtimes that must share
/// the exact same serde/serde_json crate instances as SDK model types.
pub use schemars;
pub use serde;
pub use serde_json;

pub mod event {
    pub use crate::application::queries::presence::PresenceDisplay;
    pub use crate::domain::{MessageSendFailureKind, SEND_FAILURE_KIND_PARAM, SendFailure};
    pub use crate::events::*;
}

/// Client shell: configuration and lifecycle, [`IMClient`], the message / conversation facades
/// (`client::api`), engine assembly (`builder`) and event subscription (`events`).
pub mod client {
    pub use crate::api::*;
    pub use crate::application::queries::people::profile_center;
    /// Client configuration and account storage inputs.
    pub mod lifecycle {
        pub use crate::api::session::{
            AccountStoreOpener, LoginDbKind, SdkConfigOverlay, default_sdk_data_root,
            dev_data_dir_relative_to_cwd, merge_sdk_config, merge_sdk_config_onto,
            parse_data_url_to_path, resolve_connect_token, resolve_sdk_data_root,
            sanitize_user_id_for_dir,
        };
    }
    pub use crate::domain::notification::model::push::{
        ClearPushTokenRequest, HandleRemoteMessageRequest, NotificationTapResult,
        PushLifecycleStatus, PushTokenInput, RemoteMessageOutcome, ResolveNotificationTapRequest,
        SetPushPermissionRequest,
    };

    /// Message, conversation, media, view and capability facades.
    pub mod api {
        pub use crate::api::handles::*;
    }
}

/// Message content construction, decoding, preview, and rich document support.
pub mod content {
    pub use crate::domain::content::model::{mention, message_elem};
    pub use crate::domain::content::policy::{
        builder as content_builder, decoder, preview_storage, rich_doc_v2, url_safety,
    };
    pub use crate::domain::content::*;

    /// Builds drafts with the platform clock and client id generator.
    pub type MessageBuilder = crate::domain::content::policy::message_builder::MessageBuilderFor<
        crate::runtime::executor::PlatformClock,
    >;

    pub type MessageBuilderService =
        crate::domain::content::policy::message_builder::MessageBuilderServiceFor<
            crate::runtime::executor::PlatformClock,
        >;

    pub mod message_builder {
        pub use super::{MessageBuilder, MessageBuilderService};
        pub use crate::domain::content::policy::message_builder::{
            BuildCardRequest, BuildLinkCardRequest, BuildLocationRequest, BuildMiniProgramRequest,
            BuildRichDocRequest, BuildScheduleRequest, BuildStickerRequest, validate_coordinate,
        };
    }

    mod configured {
        pub const MESSAGE_BUILDER_SERVICE: super::MessageBuilderService =
            super::MessageBuilderService::INSTANCE;
    }
    pub use configured::MESSAGE_BUILDER_SERVICE as MessageBuilderService;
}

/// Protocol models aligned with `flare_proto`; content construction lives in [`content`].
pub mod model {
    pub use crate::content::MessageBuilder;
    pub use crate::domain::conversation::model::user_settings as conversation_user_settings;
    pub use crate::domain::message::model::{receipt, search};
    pub use crate::domain::sync::model::event;
    pub use crate::domain::{media, notification};
    pub mod references {
        pub use crate::domain::message::model::references::*;
        pub use crate::domain::people::model::refs::{MemberRef, UserRef};
    }

    pub mod conversation {
        pub use crate::domain::conversation::model::*;
    }
    pub mod message {
        pub use crate::domain::message::model::*;
        pub use flare_proto::common::{SendAckDurability, send_ack};
    }
    pub mod sync {
        pub use crate::domain::sync::model::*;
    }
    pub mod timeline {
        pub use crate::domain::timeline::model::*;
    }

    pub use crate::application::queries::timeline::timeline_view_state::{
        TimelineApply, TimelineViewState,
    };
    pub use crate::domain::conversation::{
        USER_INBOX_PREFIX, is_user_inbox, user_inbox_id, user_inbox_owner,
    };
    pub use crate::domain::message::{
        ForwardMessagesRequest, ForwardMessagesResponse, ForwardRefusal, ForwardRefusalScope,
    };
    pub use crate::domain::{
        BootstrapHomeTimelineRequest, BuiltContent, CloseViewRequest, CloseViewResponse,
        ConfirmationRequest, ContentBuilder, Conversation, ConversationHistoryBackfillResponse,
        ConversationListQuery, ConversationParticipant, ConversationTimelineSnapshot,
        ConversationType, ConversationVersion, DEFAULT_STICKER_DISPLAY_SIDE, DecodedContent,
        DeleteScope, DeleteType, EXT_NOTIFY_ALL, EXT_SETTINGS_DIRTY, EXT_USER_SETTINGS_VERSION,
        Elem, Event, EventType, HomeTimelineSnapshot, IMMessage, LoadNewerTimelineViewRequest,
        LoadOlderTimelineViewRequest, MarkType, MediaAccessUrl, MediaCacheEntryVo,
        MediaCacheStatsVo, MediaDestinationDescriptor, MediaDestinationKind, MediaResolvedAccess,
        MemberRef, Message, MessageKey, MessagePreviewElem, MessageReadSummary,
        MessageReceiptStatus, MessageReceiptView, MessageSearchKind, MessageSearchQuery,
        MessageSource, MessageStatus, MessageType, NormalizeOutput,
        OpenConversationListViewRequest, OpenConversationTimelineRequest, OpenTimelineViewRequest,
        PreviewStoragePayload, ReactionAction, RenderableMedia, RenderableMediaKind,
        RichDocDerived, RichDocV2Error, SendAck, SendConfirmation, StartupHomeSyncRequest,
        StartupHomeSyncResponse, SyncConversationSummariesRequest,
        SyncConversationSummariesResponse, TimelineAnchor, TimelineSyncState,
        TimelineViewPageResponse, TimelineViewRequest, TimelineViewSnapshot, UploadOptions,
        UploadPurpose, UploadedMedia, UserRef, ViewDelta, ViewDeltaKind, ViewDeltaOp,
        ViewOpenResponse, ViewSnapshot, ViewUpdate, ViewUpdateKind, apply_remote_settings_version,
        decode_content, decode_content_bytes, decoded_content_to_elem, derive_from_json_str,
        derive_from_value, is_settings_dirty, mark_settings_dirty, normalize_from_doc_json,
        normalize_from_html, normalize_from_markdown, normalized_conversation_limit,
        normalized_message_limit, notify_all, set_notify_all, set_notify_all_in, total_unread,
        unread_counted_in_total, user_settings_version, validate_doc_json,
    };
    pub use crate::domain::{
        MediaSaveKind, MediaSavePlanItem, MediaSavePlanResponse, MediaSavedKeyRequest,
        MediaSavedKeyResponse, SaveMessageMediaRequest, SaveMessageMediaResponse, SavedMediaFile,
    };
    pub use flare_proto::common::SendAckDurability;
}

/// Stable extension SPI for business SDKs and optional plugins.
///
/// Extensions should depend on this module plus `model`, `event`, and
/// app-facing `prelude` types instead of reaching into application, domain,
/// infrastructure, or storage internals.
pub mod spi {
    pub use crate::extension::capability::port::{
        PluginCommand, PluginCommandRecord, PluginCommandScope, PluginCommandStore,
    };
    pub use crate::extension::capability::port::{
        PluginConsent, PluginConsentScope, PluginConsentStore,
    };

    pub use crate::api::HostTokenBroker;
    pub use crate::api::{connect_platform, merge_sdk_config};
    pub use crate::application::ParticipantDisplayProjectionApplier;
    pub use crate::application::commands::sync::engine::domain::SyncDomain;
    pub use crate::domain::ConnectTokenRefresher;
    pub use crate::domain::UserProfile;
    pub use crate::domain::conversation::model::ConversationType;
    pub use crate::domain::conversation::model::id::{
        CidConversationType, extract_conversation_type, generate_ai_conversation_id,
        generate_customer_conversation_id, generate_system_conversation_id,
        generate_temp_conversation_id, is_group_chat_conversation, is_single_chat_conversation,
        validate_conversation_id,
    };
    pub use crate::domain::conversation::model::{
        LocalConversationClearResult, LocalConversationVisibility,
    };
    pub use crate::domain::notification::port::{
        InboundDelivery, InboundNotificationView, NotificationDispatchReport,
        NotificationHandleResult, NotificationHandler, NotificationPreviewProvider,
        NotificationPreviewText,
    };
    pub use crate::domain::people::policy::display_name::{
        ConversationTitleInput, DisplayName, MAX_TITLE_MEMBER_NAMES, NameEntity, NameSource,
        ParticipantDisplaySnapshot, PersonNameCandidates, id_tail, resolve_conversation_title,
        resolve_person_name,
    };
    pub use crate::domain::sync::model::{
        ApplyOutcome, ConvergencePriority, DomainCursor, DomainDelta, DomainId, DomainItem,
        DomainPhase, LaneSpec, SyncFailurePolicy, SyncMode, SyncTaskResult,
    };
    pub use crate::domain::{Conversation, IMMessage};
    /// Connect failures the link recovers from by itself.
    pub use crate::error::link_keeps_session;
    /// Event bus and payloads for business SDKs.
    pub use crate::event;
    #[cfg(not(target_arch = "wasm32"))]
    pub use crate::extension::capability::bundle::provider::{
        BundleDelivery, BundleDeliveryError, BundleLease, DeliveredBundle,
    };
    pub use crate::extension::capability::{SdkCapabilityPlugin, SdkCapabilityRegistry};
    pub use crate::extension::encryption::{
        ContentEncryptionInterceptor, ConversationEncryptionPolicy,
        ConversationEncryptionPolicyResolver, E2EE_CONTENT_TYPE, E2EE_FALLBACK_TEXT,
        E2EE_PLACEHOLDER_REASON, E2eeIdentityKey, E2eeKeyManager, E2eePreKeyBundle,
        E2eeSessionDescriptor, EncryptedContentEnvelope, EncryptionTier,
        KeyManagedConversationEncryptionPolicyResolver, PLAINTEXT_CONTENT_TYPE,
        StaticConversationEncryptionPolicyResolver, VolatileE2eeKeyManager,
        encrypted_content_envelope, encrypted_content_envelope_from_bytes,
    };
    pub use crate::extension::metrics::{
        HistogramSnapshot, InMemoryMetricsSink, MetricLabel, MetricsRecorder, MetricsSink,
        MetricsSnapshot,
    };
    pub use crate::extension::middleware::{EventInterceptor, MessageInterceptor};
    pub use crate::extension::realtime::{ExtensionRealtimePacket, RealtimePacketHandler};
    pub use crate::extension::sync::{SyncContext, SyncResult, SyncTask};
    pub use crate::extension::{
        ContentCodec, ConversationProjectionReport, ConversationProjectionSource, ExtensionContent,
        ExtensionContext, ExtensionDescriptor, ExtensionLifecycle, ExtensionLifecycleContext,
        ExtensionMigration, ExtensionRegistry, ExtensionRuntime, ExtensionStore, ProfileProvider,
        SdkExtension, generate_group_conversation_id, generate_single_chat_conversation_id,
        merge_or_create_conversation, repair_single_chat_channel,
    };
    pub use crate::infrastructure::platform::ports::storage::{
        LOCAL_DATABASE_KEY_BYTES, SecureKeyDescriptor, SecureKeyStore, SecureSecret,
        VolatileSecureKeyStore, load_or_create_local_database_key, validate_local_database_key,
    };
    pub use crate::infrastructure::transport::http::{IDEMPOTENCY_KEY_HEADER, new_idempotency_key};
    /// Cross-platform async delay (JS timers on wasm, tokio on native) for
    /// bounded backoff in extensions.
    pub async fn delay(duration: std::time::Duration) {
        crate::runtime::executor::delay(duration).await;
    }

    pub use crate::extension::records::{
        CheckpointUpdate, CheckpointWrite, ExtensionPartition, ExtensionRecord, FieldType,
        PartitionBatch, PartitionDecl, PartitionState, RecordAccess, RecordBackend, RecordSchema,
        RecordScope, RecordWrite,
    };

    pub use crate::domain::message::event::CommittedMessage;
    pub use crate::extension::committed::{CommitNotice, CommitSubscription};
}

/// SDK capability plugin facade.
///
/// Plugin crates and code generators should depend on this facade instead of
/// reaching into SDK internals.
pub mod plugin {
    pub use crate::extension::capability::{
        SdkCapabilityPlugin, SdkCapabilityRegistry, SdkPluginEventManifest, SdkPluginManifest,
        SdkPluginOperationManifest, SdkPluginPermissionManifest, SdkPluginUiKitManifest,
    };
    /// Shared platform Manifest, permission/grant and lifecycle contract. Client
    /// composition manifests below remain build-time SDK package declarations.
    pub use flare_im_plugin_protocol as platform;
}

/// Storage adapter facade for core-owned persistence implementations.
///
/// Product/business extensions should prefer `spi::ExtensionStore`; this
/// module is for SDK storage adapters such as SQLite or IndexedDB.
pub mod storage {
    pub use crate::api::session::AccountStoreOpener;
    pub use crate::domain::{
        ConversationParticipantStore, DEFAULT_MEDIA_CACHE_MAX_BYTES, DirectUploadTransportKindVo,
        MediaUploadManifestVo, MediaUploadPartVo, MessageDeliveryService, RetentionEventKind,
        UploadManifestState, UploadManifestStore, UploadSourceKind, advance_message_event,
        apply_retention_event, business_name, encode_plugin_message_state,
        enforce_retention_visibility, merge_incoming_conversation_summary,
        merge_message_event_state, message_attribute_seq, message_visible_after_clear,
        retention_hides_content, validate_plugin_shared_state, write_message_mark,
        write_plugin_message_state, write_plugin_shared_state,
    };
    pub use crate::domain::{UserProfile, local_cleared_through_seq};
    pub use crate::extension::capability::port::{
        MAX_TERMINAL_ERROR_CODES, bundle_storage_error, bundle_storage_quota_exceeded,
        command_error, consent_error, is_bundle_storage_quota_error, valid_consent_key, valid_key,
    };
    pub use crate::infrastructure::persistence::search::{
        elem_search_text, message_type_values_for_search, search_text_for_content_bytes,
    };
    pub use crate::runtime::executor::spawn_background;
    pub use flare_im_transport::wall_clock_ms as now_millis;

    pub use crate::domain::{
        ConversationReader, ConversationStore, ConversationWriter, EditApplyResult,
        MediaCacheAdmin, MediaCacheEntryVo, MediaCacheStatsVo, MediaCacheStore, MessageReader,
        MessageStore, MessageWriter, OperationApplyResult, OutgoingSendStore, PendingSendReader,
        PendingSendVo, PendingSendWriter, SeqRange, SyncCursorReader, SyncCursorVo,
        SyncCursorWriter, TimelineCoverage, TimelineCoverageStore, UserFileDownloadStore,
        UserReader, UserWriter, set_local_cleared_through_seq,
    };
    pub use crate::domain::{MemberKey, ParticipantDisplaySnapshot, stored_name_is_an_id};
    pub use crate::domain::{
        copy_message_projection, message_projection_matches, projected_business_type,
    };
    /// Web bundle storage (`storage.*` of the bridge), for a store adapter
    /// such as the browser's IndexedDB.
    pub use crate::extension::capability::port::{
        PluginBundleStorage, PluginBundleStorageScope, bundle_storage_cost, bundle_storage_fits,
        valid_bundle_storage_key,
    };
    pub use crate::extension::capability::port::{
        PluginCommand, PluginCommandRecord, PluginCommandScope, PluginCommandStore,
    };
    pub use crate::extension::capability::port::{
        PluginConsent, PluginConsentScope, PluginConsentStore,
    };
    pub use crate::extension::storage::{MemoryUserProfileStore, StoreProvider};
    pub use crate::infrastructure::persistence::memory_im::{
        MemoryConversationStore, MemoryMessageStore, MemoryOutgoingStore,
    };
    pub use crate::infrastructure::persistence::message_snapshot::{
        StoredMessage, StoredPendingSend,
    };
    #[cfg(all(test, feature = "storage-sqlite", not(target_arch = "wasm32")))]
    pub use crate::infrastructure::persistence::sqlite::SqlitePluginCommandRepo;
    #[cfg(all(test, feature = "storage-sqlite", not(target_arch = "wasm32")))]
    pub use crate::infrastructure::persistence::sqlite::SqlitePluginConsentRepo;
    pub use crate::infrastructure::persistence::{
        CursorBackedTimelineCoverageStore, MemoryPendingSendStore, MemoryPluginConsentStore,
        MemorySyncCursorStore, MemoryTimelineCoverageStore, in_memory_empty_im_provider,
        in_memory_im_provider,
    };
    pub use crate::infrastructure::platform::ports::storage::{
        LOCAL_DATABASE_KEY_BYTES, SecureKeyDescriptor, SecureKeyStore, SecureSecret,
        VolatileSecureKeyStore, load_or_create_local_database_key, validate_local_database_key,
    };
    /// A namespace's quota: keys and encoded values together.
    pub use flare_im_plugin_protocol::bridge::MAX_BRIDGE_STORAGE_BYTES as MAX_PLUGIN_BUNDLE_STORAGE_BYTES;
    pub use flare_proto::common::{MessageRetentionPolicy, MessageRetentionState};
}

pub use crate::domain::SdkState;
/// Connect failures the link recovers from by itself: `login` / `connect` succeed and the session stays.
pub use crate::error::{CoreSdkError, ErrorCode, Result, link_keeps_session};
/// An error naming the messages an operation refused (`refusedMessageIds` in the binding error).
pub use crate::error::{
    MAX_REFUSED_MESSAGE_ID_BYTES, MAX_REFUSED_MESSAGE_IDS, REFUSED_MESSAGE_IDS,
    refused_message_ids, refusing_messages,
};
/// An overload error carrying the server's retry wait (`retryAfterMs` in the binding error).
pub use crate::error::{MAX_RETRY_AFTER_MS, RETRY_AFTER_MS, retry_after_ms, retrying_after};
pub use crate::events::{
    CustomEventDefinition, CustomEventSelector, EventBus, EventFilter, EventReceiver,
    FilteredEventReceiver, PublishOutcome, RawSdkEvent, SdkEvent, SdkEventKind, SdkEventType,
    SharedEventReceiver,
};
pub use client::*;
/// Unix wall clock in milliseconds; `Date.now()` on wasm, where `SystemTime::now` panics.
pub use flare_im_transport::wall_clock_ms;

/// App-facing imports for the production SDK surface.
pub mod prelude {
    pub use crate::api::im_client::{
        MediaRuntimeConfig, MediaRuntimeKind, NativeRuntimeAssembler, PlatformKind,
        RuntimeAssembler, RuntimeComponents, RuntimeConfig, StorageConfig, StorageEncryptionConfig,
        StorageKind,
    };
    pub use crate::api::{
        CapabilityApi, CapabilityDescriptorDto, CapabilityDispatchResult, ConnectedApis,
        ConversationApi, CoreEndpoints, CreateLocationRequest, CreateRichDocRequest,
        CreateStickerRequest, EditRichDocRequest, EndpointUpdate, IMClient, IMClientBuilder,
        LoginDbKind, MediaApi, MessageApi, MessageBuildApi, NetworkChangeEvent, RouteCredential,
        RuntimeHealthSnapshot, SdkAppConfig, SdkConfig, SdkConfigBuilder, SdkConfigOverlay,
        SdkResourceProfile, SdkRuntimeResources, ServerClockEstimate, ServiceRoute, TlsConfig,
    };
    pub use crate::application::NotificationHandlerRegistry;
    pub use crate::domain::SdkState;
    pub use crate::domain::config::port::{
        HttpInterceptor, HttpRequestParts, HttpResponseParts, MultipartData, MultipartForm,
        MultipartPart, RouteTokenProvider, ServiceBody, ServiceHttp, ServiceRequest, ServiceTarget,
        ServiceTransfer,
    };
    pub use crate::domain::media::port::{
        MediaByteStream, MediaDeliverMeta, MediaDeliveryResult, MediaHost, MediaHttp,
        MediaHttpRequest, MediaHttpResponse, MediaMetadata, MediaProfile, MediaServicePort,
        MediaSink, MediaSinkCapabilities, MediaSourceDescriptor, MediaSourceKind,
        MediaSourceReader, MediaTranscoder, TranscodedMedia,
    };
    pub use crate::domain::notification::port::{
        InboundNotificationView, NotificationDispatchReport, NotificationHandleResult,
        NotificationHandler, NotificationPreviewProvider, NotificationPreviewText,
    };
    pub use crate::domain::sync::model::{SyncRunContext, SyncScope, SyncTrigger, SyncVisibility};
    pub use crate::domain::{
        Conversation, IMMessage, MediaDestinationDescriptor, MediaDestinationKind, MessageStatus,
        MessageType, RenderableMedia, RenderableMediaKind, SendAck, UploadedMedia,
    };
    pub use crate::domain::{
        ConversationStore, DEFAULT_MEDIA_CACHE_MAX_BYTES, MediaCacheEntryVo, MediaCacheStatsVo,
        MessageStore, PendingSendVo, SyncCursorVo, UserDownloadDirectoryVo,
        UserFileDownloadResultVo,
    };
    pub use crate::domain::{FileDownloadProgress, FileDownloadProgressCallback};
    pub use crate::domain::{
        UploadPhase, UploadProgress, UploadProgressCallback, UserFileDownloadRequest,
    };
    pub use crate::error::{CoreSdkError, ErrorCode, Result};
    pub use crate::events::{
        ActionRequiredReason, ConnectionEvent, ConnectionEventType, ConnectionPhase,
        ConnectionStatus, ConversationEvent, ConversationEventType, CustomEventDefinition,
        CustomEventSelector, EventBus, EventFilter, EventReceiver, ExtensionEvent,
        ExtensionEventType, FilteredEventReceiver, LinkQuality, MessageEvent, MessageEventType,
        NotificationEvent, NotificationEventType, PublishOutcome, RawSdkEvent, SdkEvent,
        SdkEventKind, SdkEventType, SharedEventReceiver, Subscription, SwitchReason, SyncEventType,
        SyncNotify, SyncPhase,
    };
    /// E2EE 参考 codec（需 `e2ee` feature）。
    #[cfg(feature = "e2ee")]
    pub use crate::extension::e2ee_codec::{
        E2EE_CODEC_CONTENT_TYPE, E2EE_CODEC_NAMESPACE, X25519AeadCodec, shared_secret_codec,
    };
    pub use crate::extension::encryption::{
        ContentEncryptionInterceptor, ConversationEncryptionPolicy,
        ConversationEncryptionPolicyResolver, E2EE_CONTENT_TYPE, E2EE_FALLBACK_TEXT,
        E2EE_PLACEHOLDER_REASON, E2eeIdentityKey, E2eeKeyManager, E2eePreKeyBundle,
        E2eeSessionDescriptor, EncryptedContentEnvelope, EncryptionTier,
        KeyManagedConversationEncryptionPolicyResolver, PLAINTEXT_CONTENT_TYPE,
        StaticConversationEncryptionPolicyResolver, VolatileE2eeKeyManager,
        encrypted_content_envelope, encrypted_content_envelope_from_bytes,
    };
    pub use crate::extension::metrics::{
        HistogramSnapshot, InMemoryMetricsSink, MetricLabel, MetricsRecorder, MetricsSink,
        MetricsSnapshot,
    };
    pub use crate::extension::storage::StoreProvider;
    pub use crate::extension::{
        ContentCodec, ConversationProjectionReport, ConversationProjectionSource, ExtensionContent,
        ExtensionContext, ExtensionDescriptor, ExtensionLifecycle, ExtensionLifecycleContext,
        ExtensionMigration, ExtensionRegistry, ExtensionRuntime, ExtensionStore, ProfileProvider,
        SdkExtension,
    };
    #[cfg(all(test, feature = "storage-sqlite", not(target_arch = "wasm32")))]
    pub use crate::infrastructure::persistence::sqlite_init_schema;
    pub use crate::infrastructure::persistence::{
        in_memory_empty_im_provider, in_memory_im_provider,
    };
    pub use crate::infrastructure::platform::ports::storage::{
        LOCAL_DATABASE_KEY_BYTES, SecureKeyDescriptor, SecureKeyStore, SecureSecret,
        VolatileSecureKeyStore, load_or_create_local_database_key, validate_local_database_key,
    };
    pub use crate::infrastructure::protocol::{
        Codec, DownlinkPayload, PacketSender, ProtobufCodec,
    };
    pub use crate::infrastructure::transport::{
        HttpApiResponse, HttpClient, HttpCredentialLease, HttpCredentialOwner,
        HttpCredentialSource, HttpCredentials, HttpRequestContext, SentBytesCallback,
        unwrap_api_response, unwrap_optional_api_response, unwrap_void_api_response,
    };
    #[cfg(all(test, feature = "lifecycle-sqlite", not(target_arch = "wasm32")))]
    pub use crate::infrastructure::util::open_sqlite_store_for_user_with_secure_key_store;
    #[cfg(all(test, feature = "lifecycle-sqlite", not(target_arch = "wasm32")))]
    pub use crate::infrastructure::util::sqlite_security_config_from_secure_key_store;
    #[cfg(all(test, feature = "lifecycle-sqlite", not(target_arch = "wasm32")))]
    pub use crate::infrastructure::util::sqlite_store::ensure_core_sqlite_schema_registered;
    pub use crate::infrastructure::util::{
        CoreTokenConfig, generate_core_token, local_storage_scope,
    };
    pub use crate::plugin::{
        SdkCapabilityPlugin, SdkCapabilityRegistry, SdkPluginEventManifest, SdkPluginManifest,
        SdkPluginOperationManifest, SdkPluginPermissionManifest, SdkPluginUiKitManifest,
    };
}

// SQL-backed tests of private Engine behavior share the adapter implementation.
// Rust unit tests build a distinct copy of the Engine's model and repository types.
#[cfg(test)]
extern crate self as flare_im_core_engine;
#[cfg(all(test, feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[path = "../storage/sqlite-im/src/lib.rs"]
// A test copy: adapter entry points the Engine tests do not call are expected, and the
// shared contract cases load here and in the Engine's own stores.
#[allow(dead_code, clippy::duplicate_mod)]
mod sqlite_test_adapter;
