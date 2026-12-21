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
    pub use crate::application::queries::presence::{PresenceDisplay, PresenceFreshness};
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
            LoginDbKind, SdkConfigOverlay, default_sdk_data_root, dev_data_dir_relative_to_cwd,
            merge_sdk_config, merge_sdk_config_onto, parse_data_url_to_path, resolve_connect_token,
            resolve_sdk_data_root, sanitize_user_id_for_dir,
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
    pub mod mention {
        pub use crate::domain::content::model::mention::*;

        pub fn mentions_from_content(
            content: &flare_im_core_protocol::common::MessageContent,
        ) -> ParsedMentions {
            crate::infrastructure::protocol::wire::content::mentions_from_content(content)
        }
    }
    pub use mention::mentions_from_content;

    pub mod message_elem {
        pub use crate::domain::content::model::message_elem::*;

        pub fn decoded_content_to_elem(
            decoded: &super::DecodedContent,
        ) -> crate::error::Result<Option<Elem>> {
            crate::infrastructure::protocol::wire::content::decoded_content_to_elem(decoded)
        }

        pub fn elem_to_message_content(
            elem: &Elem,
        ) -> flare_im_core_protocol::common::MessageContent {
            crate::infrastructure::protocol::wire::content::elem_to_message_content(elem)
        }

        pub fn proto_image_content_is_motion(
            image: &flare_im_core_protocol::common::ImageContent,
        ) -> bool {
            crate::infrastructure::protocol::wire::content::proto_image_content_is_motion(image)
        }
    }

    pub mod decoder {
        pub use crate::domain::content::model::decoded::DecodedContent;

        pub fn decode_content(message: &crate::model::Message) -> crate::Result<DecodedContent> {
            crate::infrastructure::protocol::wire::content::decode_content(message)
        }

        pub fn decode_content_bytes(bytes: &[u8]) -> crate::Result<DecodedContent> {
            crate::infrastructure::protocol::wire::content::decode_content_bytes(bytes)
        }
    }
    pub mod content_builder {
        pub use crate::api::content::{BuiltContent, ContentBuilder};
        pub use crate::domain::content::DEFAULT_STICKER_DISPLAY_SIDE;
    }
    pub use crate::domain::content::policy::message_body_links::rich_doc_body_links;
    pub use crate::domain::content::policy::{preview_storage, rich_doc_v2, url_safety};
    pub use crate::domain::content::*;
    pub use crate::domain::content::{model::body_link::*, policy::body_link::*};
    pub use content_builder::{BuiltContent, ContentBuilder};
    pub use decoder::{DecodedContent, decode_content, decode_content_bytes};
    pub use message_elem::decoded_content_to_elem;

    /// Builds drafts with the platform clock and client id generator.
    pub type MessageBuilder =
        crate::runtime::assembler::MessageBuilderFor<crate::runtime::executor::PlatformClock>;

    pub type MessageBuilderService = crate::runtime::assembler::MessageBuilderServiceFor<
        crate::runtime::executor::PlatformClock,
    >;

    pub mod message_builder {
        pub use super::{MessageBuilder, MessageBuilderService};
        pub use crate::domain::content::policy::message_builder::{
            BuildCardRequest, BuildLinkCardRequest, BuildLocationRequest, BuildRichDocRequest,
            BuildStickerRequest, validate_coordinate,
        };
    }

    mod configured {
        pub const MESSAGE_BUILDER_SERVICE: super::MessageBuilderService =
            super::MessageBuilderService::INSTANCE;
    }
    pub use configured::MESSAGE_BUILDER_SERVICE as MessageBuilderService;
}

/// Protocol models aligned with `flare_im_core_protocol`; content construction lives in [`content`].
pub mod model {
    pub use crate::content::{BuiltContent, ContentBuilder, MessageBuilder};
    pub use crate::domain::MediaCacheWatchSnapshot;
    pub use crate::domain::conversation::model::user_settings as conversation_user_settings;
    pub use crate::domain::message::model::{OpenedMessage, receipt, search};
    pub use crate::domain::sync::model::event;
    pub use crate::domain::timeline::model::ReadResult;
    pub use crate::domain::{media, notification};
    pub mod references {
        pub use crate::domain::message::model::references::*;
        pub use crate::domain::people::model::refs::{MemberRef, UserRef};
    }

    pub mod conversation {
        pub use crate::domain::conversation::model::*;
    }
    pub mod link {
        pub use crate::domain::link::model::{
            ReachCheck, ReachDiagnosis, ReachDiagnosisRequest, ReachFacts, ReachLevel, ReachPlan,
            WakeRequest, WakeResult,
        };
    }
    pub mod message {
        pub use crate::domain::message::model::*;
        pub use flare_im_core_protocol::common::{SendAckDurability, send_ack};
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
    pub use crate::content::{
        DecodedContent, decode_content, decode_content_bytes, decoded_content_to_elem,
    };
    pub use crate::domain::conversation::{
        USER_INBOX_PREFIX, is_user_inbox, user_inbox_id, user_inbox_owner,
    };
    pub use crate::domain::message::{
        ForwardMessagesRequest, ForwardMessagesResponse, ForwardRefusal, ForwardRefusalScope,
    };
    pub use crate::domain::{
        BootstrapHomeTimelineRequest, CloseViewRequest, CloseViewResponse, ConfirmationRequest,
        Conversation, ConversationHistoryBackfillResponse, ConversationListQuery,
        ConversationParticipant, ConversationParticipantView, ConversationTimelineSnapshot,
        ConversationType, ConversationVersion, ConversationView, DEFAULT_STICKER_DISPLAY_SIDE,
        DeleteScope, DeleteType, EXT_NOTIFY_ALL, EXT_SETTINGS_DIRTY, EXT_USER_SETTINGS_VERSION,
        Elem, Event, EventType, HomeTimelineSnapshot, IMMessage, LoadNewerTimelineViewRequest,
        LoadOlderTimelineViewRequest, MarkType, MediaAccessUrl, MediaCacheEntryVo,
        MediaCacheStatsVo, MediaDestinationDescriptor, MediaDestinationKind, MediaResolvedAccess,
        MemberRef, Message, MessageKey, MessagePreviewElem, MessageReadSummary,
        MessageReceiptStatus, MessageReceiptView, MessageSearchKind, MessageSearchQuery,
        MessageSource, MessageStatus, MessageType, NormalizeOutput,
        OpenConversationListViewRequest, OpenConversationTimelineRequest, OpenTimelineViewRequest,
        PrefetchGalleryRequest, PreviewStoragePayload, ReactionAction, RenderableMedia,
        RenderableMediaKind, RichDocDerived, RichDocV2Error, SendAck, SendConfirmation,
        StartupHomeSyncRequest, StartupHomeSyncResponse, SyncConversationSummariesRequest,
        SyncConversationSummariesResponse, TimelineAnchor, TimelineFreshness, TimelineSyncState,
        TimelineViewPageResponse, TimelineViewRequest, TimelineViewSnapshot, UploadOptions,
        UploadPurpose, UploadedMedia, UserRef, ViewDelta, ViewDeltaKind, ViewDeltaOp,
        ViewOpenResponse, ViewSnapshot, ViewUpdate, ViewUpdateKind, apply_remote_settings_version,
        derive_from_json_str, derive_from_value, is_settings_dirty, mark_settings_dirty,
        normalize_from_doc_json, normalize_from_html, normalize_from_markdown,
        normalized_conversation_limit, normalized_message_limit, notify_all, set_notify_all,
        set_notify_all_in, total_unread, unread_counted_in_total, user_settings_version,
        validate_doc_json,
    };
    pub use crate::domain::{
        MediaSaveKind, MediaSavePlanItem, MediaSavePlanResponse, MediaSavedKeyRequest,
        MediaSavedKeyResponse, SaveMessageMediaRequest, SaveMessageMediaResponse, SavedMediaFile,
    };
    pub use flare_im_core_protocol::common::SendAckDurability;
}

/// Stable extension SPI for business SDKs and optional plugins.
///
/// Extensions should depend on this module plus `model`, `event`, and
/// app-facing `prelude` types instead of reaching into application, domain,
/// infrastructure, or storage internals.
pub mod spi {
    pub use crate::domain::config::port::{
        ServiceCredentialLease, ServiceCredentialOwner, ServiceCredentialSource, ServiceCredentials,
    };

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
    pub use crate::domain::ConversationTombstone;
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
    pub use crate::domain::media::port::{MediaProcessor, MediaUploader};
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
        BundleDelivery, BundleDeliveryError, BundleLease, DeliveredBundle, PreviousGoodBundle,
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
    /// Detaches a background future on the native SDK runtime.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn spawn_background(task: impl std::future::Future<Output = ()> + Send + 'static) {
        crate::runtime::executor::spawn_background(task);
    }

    /// Detaches a browser-local background future.
    #[cfg(target_arch = "wasm32")]
    pub fn spawn_background(task: impl std::future::Future<Output = ()> + 'static) {
        crate::runtime::executor::spawn_background(task);
    }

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
    pub use flare_im_plugin_sdk_protocol as platform;
}

/// Storage adapter facade for core-owned persistence implementations.
///
/// Product/business extensions should prefer `spi::ExtensionStore`; this
/// module is for SDK storage adapters such as SQLite or IndexedDB.
pub mod storage {
    pub use crate::domain::message::policy::search_projection::{
        elem_search_text, message_types_for_search,
    };
    pub use crate::domain::transaction::{
        LOCAL_DATABASE_KEY_BYTES, SecureKeyDescriptor, SecureKeyStore, SecureSecret,
        validate_local_database_key,
    };
    pub use crate::domain::{
        ConversationParticipantStore, DEFAULT_MEDIA_CACHE_MAX_BYTES, DirectUploadTransportKindVo,
        MediaUploadManifestVo, MediaUploadPartVo, MessageDeliveryService, RetentionEventKind,
        UploadManifestState, UploadManifestStore, UploadSourceKind, advance_message_event,
        apply_retention_event, business_name, encode_plugin_message_state,
        enforce_retention_visibility, merge_authoritative_user_settings,
        merge_incoming_conversation_summary,
        merge_message_event_state, message_attribute_seq, message_visible_after_clear,
        retention_hides_content, validate_plugin_shared_state, write_message_mark,
        write_plugin_message_state, write_plugin_shared_state,
    };
    pub use crate::domain::{
        UserProfile, conversation_tombstone_key, local_cleared_through_seq,
        parse_conversation_tombstone,
    };
    pub use crate::extension::capability::port::{
        MAX_TERMINAL_ERROR_CODES, bundle_storage_error, bundle_storage_quota_exceeded,
        command_error, consent_error, is_bundle_storage_quota_error, valid_consent_key, valid_key,
    };
    pub use crate::extension::storage::{
        AccountStoreOpener, AccountStoreResources, OpenedAccountStore,
    };
    pub use flare_im_transport::wall_clock_ms as now_millis;

    pub use crate::api::storage::in_memory_im_provider;
    #[cfg(target_arch = "wasm32")]
    pub use crate::domain::SentPictureCacheWriter;
    pub use crate::domain::config::policy::local_storage_scope;
    pub use crate::domain::{
        ConversationReader, ConversationStore, ConversationWriter, EditApplyResult,
        MediaCacheAdmin, MediaCacheEntryVo, MediaCacheInvalidator, MediaCacheStatsVo,
        MediaCacheStore, MessageReader, MessageStore, MessageWriter, OperationApplyResult,
        OutgoingSendStore, PendingSendReader, PendingSendVo, PendingSendWriter, SeqRange,
        SyncCursorReader, SyncCursorStore, SyncCursorVo, SyncCursorWriter, TimelineCoverage,
        TimelineCoverageStore, UserFileDownloadStore, UserReader, UserWriter,
        set_local_cleared_through_seq,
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
    pub use crate::extension::storage::StoreProvider;
    pub fn search_text_for_content_bytes(bytes: &[u8]) -> Option<String> {
        crate::infrastructure::protocol::wire::content::search_text_for_content_bytes(bytes)
    }

    /// Cache contracts used by persistent storage adapters.
    pub mod cache {
        pub use crate::api::storage::{in_memory_cache, timeline_coverage_for};
        pub use crate::extension::storage::cache::{
            ConversationCache, MessageCache, OutgoingCache, OutgoingPersistence, StorageCache,
        };
    }
    pub use crate::extension::storage::snapshot::{StoredMessage, StoredPendingSend};
    pub use flare_im_core_protocol::common::{MessageRetentionPolicy, MessageRetentionState};
    /// A namespace's quota: keys and encoded values together.
    pub use flare_im_plugin_sdk_protocol::bridge::MAX_BRIDGE_STORAGE_BYTES as MAX_PLUGIN_BUNDLE_STORAGE_BYTES;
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
    SessionEvents, SharedEventReceiver,
};
pub use client::*;
/// Unix wall clock in milliseconds; `Date.now()` on wasm, where `SystemTime::now` panics.
pub use flare_im_transport::wall_clock_ms;

/// App-facing imports for the production SDK surface.
pub mod prelude {
    pub use crate::api::{
        CapabilityApi, CapabilityDescriptorDto, CapabilityDispatchResult, ConnectedApis,
        ConversationApi, CoreEndpoints, CreateLocationRequest, CreateRichDocRequest,
        CreateStickerRequest, EditRichDocRequest, EndpointUpdate, IMClient, IMClientBuilder,
        ImageGroupBuildItem, LinkHeartbeat, LinkPolicy, LoginDbKind, MediaApi, MediaSource,
        MessageApi, MessageBuildApi, NetworkChangeEvent, RouteCredential, RuntimeHealthSnapshot,
        SdkAppConfig, SdkConfig, SdkConfigBuilder, SdkConfigOverlay, SdkResourceProfile,
        SdkRuntimeResources, ServerClockEstimate, ServiceRoute, TlsConfig,
    };
    pub use crate::application::NotificationHandlerRegistry;
    pub use crate::domain::SdkState;
    pub use crate::domain::config::model::platform::{
        PlatformKind, StorageConfig, StorageEncryptionConfig, StorageKind,
    };
    pub use crate::domain::config::port::SentBytesCallback;
    pub use crate::domain::config::port::{
        HttpInterceptor, HttpRequestParts, HttpResponseParts, MultipartData, MultipartForm,
        MultipartPart, RouteTokenProvider, ServiceBody, ServiceHttp, ServiceRequest, ServiceTarget,
        ServiceTransfer,
    };
    pub use crate::domain::media::port::{
        CopyImageSource, EncodedImage, ImageVariants, MediaByteStream, MediaDeliverMeta,
        MediaDeliveryResult, MediaHost, MediaHttp, MediaHttpRequest, MediaHttpResponse,
        MediaMetadata, MediaServiceAdapter, MediaSink, MediaSinkCapabilities, MediaSourceReader,
        MediaTranscoder, UploadInput, UploadInputKind,
    };
    pub use crate::domain::media::{
        ImageHeader, ImageVariantMode, ImageVariantPlan, ImageVariantPolicy, admitted_image_header,
        blurhash, inline_picture_bytes, picture_variant_plan,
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
        SdkEventKind, SdkEventType, SessionEvents, SharedEventReceiver, Subscription, SwitchReason,
        SyncEventType, SyncNotify, SyncPhase,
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
    #[cfg(all(test, feature = "lifecycle-sqlite", not(target_arch = "wasm32")))]
    pub use crate::sqlite_test_adapter::provider::ensure_core_sqlite_schema_registered;
    #[cfg(all(test, feature = "lifecycle-sqlite", not(target_arch = "wasm32")))]
    pub use crate::sqlite_test_adapter::provider::open_sqlite_store_for_user_with_secure_key_store;
    #[cfg(all(test, feature = "lifecycle-sqlite", not(target_arch = "wasm32")))]
    pub use crate::sqlite_test_adapter::provider::sqlite_security_config_from_secure_key_store;
}

// SQL-backed tests of private Engine behavior share the adapter implementation.
// Rust unit tests build a distinct copy of the Engine's model and repository types.
#[cfg(test)]
extern crate self as flare_im_core_engine;
#[cfg(all(test, feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[path = "../storage/sqlite/src/lib.rs"]
// A test copy: adapter entry points the Engine tests do not call are expected, and the
// shared contract cases load here and in the Engine's own stores.
#[allow(dead_code, unused_imports, clippy::duplicate_mod)]
mod sqlite_test_adapter;

#[cfg(test)]
mod secure_key_fixture {
    include!("../tests/support/secure_key_store.rs");
}

#[cfg(all(not(target_arch = "wasm32"), feature = "dev-proofs"))]
#[path = "../tests/support/partition_message_proof.rs"]
mod partition_message_proof;

#[cfg(all(not(target_arch = "wasm32"), feature = "dev-proofs"))]
#[doc(hidden)]
pub use partition_message_proof::run_partition_message_proof;
