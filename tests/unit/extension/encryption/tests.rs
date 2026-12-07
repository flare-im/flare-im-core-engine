use super::*;
use crate::content::MessageBuilder;
use flare_im_core_protocol_grpc_types::common::Message as ProtoMessage;

struct StaticKeyManager {
    session: Option<E2eeSessionDescriptor>,
}

#[async_trait]
impl E2eeKeyManager for StaticKeyManager {
    async fn local_identity_key(&self) -> Result<E2eeIdentityKey> {
        Ok(E2eeIdentityKey {
            user_id: "alice".to_string(),
            device_id: "device-a".to_string(),
            key_id: "identity-key-1".to_string(),
            public_key: vec![1, 2, 3],
            suite: Some("test-suite".to_string()),
        })
    }

    async fn publish_pre_key_bundle(&self, _bundle: E2eePreKeyBundle) -> Result<()> {
        Ok(())
    }

    async fn establish_session(
        &self,
        conversation_id: &str,
        _peer_bundles: Vec<E2eePreKeyBundle>,
    ) -> Result<E2eeSessionDescriptor> {
        Ok(self
            .session
            .clone()
            .unwrap_or_else(|| E2eeSessionDescriptor {
                conversation_id: conversation_id.to_string(),
                device_session_id: "device-session-1".to_string(),
                local_device_id: "device-a".to_string(),
                peer_device_ids: vec!["device-b".to_string()],
                key_id: Some("key-1".to_string()),
                sender_key_id: None,
                suite: Some("test-suite".to_string()),
            }))
    }

    async fn session_for_conversation(
        &self,
        _conversation_id: &str,
    ) -> Result<Option<E2eeSessionDescriptor>> {
        Ok(self.session.clone())
    }

    async fn revoke_device_session(&self, _device_session_id: &str) -> Result<()> {
        Ok(())
    }
}

struct PrefixCodec;

impl ContentCodec for PrefixCodec {
    fn namespace(&self) -> &str {
        "test.e2ee"
    }

    fn content_type(&self) -> &str {
        E2EE_CONTENT_TYPE
    }

    fn encode(&self, content: &ExtensionContent) -> Result<Vec<u8>> {
        assert_eq!(content.content_type, PLAINTEXT_CONTENT_TYPE);
        let mut out = b"cipher:".to_vec();
        out.extend_from_slice(&content.payload);
        Ok(out)
    }

    fn decode(&self, payload: &[u8]) -> Result<ExtensionContent> {
        let plaintext = payload.strip_prefix(b"cipher:").unwrap_or(payload).to_vec();
        Ok(ExtensionContent {
            content_type: PLAINTEXT_CONTENT_TYPE.to_string(),
            payload: plaintext,
            attributes: HashMap::new(),
        })
    }
}

fn text_message() -> IMMessage {
    IMMessage::try_from(MessageBuilder::text("conv-1", "alice", "hello").expect("text message"))
        .unwrap()
}

fn session() -> E2eeSessionDescriptor {
    E2eeSessionDescriptor {
        conversation_id: "conv-1".to_string(),
        device_session_id: "device-session-1".to_string(),
        local_device_id: "device-a".to_string(),
        peer_device_ids: vec!["device-b".to_string()],
        key_id: Some("key-1".to_string()),
        sender_key_id: Some("sender-key-1".to_string()),
        suite: Some("test-suite".to_string()),
    }
}

fn identity_key() -> E2eeIdentityKey {
    E2eeIdentityKey {
        user_id: "alice".to_string(),
        device_id: "device-a".to_string(),
        key_id: "identity-key-1".to_string(),
        public_key: vec![1, 2, 3],
        suite: Some("test-suite".to_string()),
    }
}

fn pre_key_bundle() -> E2eePreKeyBundle {
    E2eePreKeyBundle {
        user_id: "bob".to_string(),
        device_id: "device-b".to_string(),
        identity_key_id: "identity-key-b".to_string(),
        signed_pre_key_id: "signed-pre-key-1".to_string(),
        signed_pre_key: vec![4, 5, 6],
        signature: vec![7, 8, 9],
        one_time_pre_key_id: Some("one-time-pre-key-1".to_string()),
        one_time_pre_key: Some(vec![10, 11, 12]),
        suite: Some("test-suite".to_string()),
    }
}

#[tokio::test]
async fn volatile_key_manager_stores_identity_prekeys_and_sessions() {
    let manager = VolatileE2eeKeyManager::new();
    let missing_identity = manager
        .local_identity_key()
        .await
        .expect_err("identity must be explicitly configured");
    assert_eq!(missing_identity.code(), Some(ErrorCode::InvalidParameter));

    manager
        .set_local_identity_key(identity_key())
        .await
        .expect("identity key");
    assert_eq!(manager.local_identity_key().await.unwrap(), identity_key());

    manager
        .publish_pre_key_bundle(pre_key_bundle())
        .await
        .expect("pre-key bundle");
    assert_eq!(
        manager
            .pre_key_bundle("bob", "device-b", "signed-pre-key-1")
            .await
            .unwrap(),
        Some(pre_key_bundle())
    );
    assert!(
        manager
            .pre_key_bundle("bob", "device-x", "signed-pre-key-1")
            .await
            .unwrap()
            .is_none()
    );

    manager.upsert_session(session()).await.expect("session");
    assert_eq!(
        manager
            .session_for_conversation("conv-1")
            .await
            .unwrap()
            .map(|session| session.device_session_id),
        Some("device-session-1".to_string())
    );
    assert_eq!(
        manager
            .establish_session("conv-1", Vec::new())
            .await
            .unwrap(),
        session()
    );

    manager
        .revoke_device_session("device-session-1")
        .await
        .expect("revoke");
    assert!(
        manager
            .session_for_conversation("conv-1")
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn volatile_key_manager_fails_closed_without_crypto_establishment() {
    let manager = VolatileE2eeKeyManager::new();

    let err = manager
        .establish_session("conv-1", vec![pre_key_bundle()])
        .await
        .expect_err("volatile manager must not fake cryptographic session setup");

    assert_eq!(err.code(), Some(ErrorCode::ConfigurationError));
}

#[tokio::test]
async fn volatile_key_manager_rejects_incomplete_session_descriptors() {
    let manager = VolatileE2eeKeyManager::new();
    let mut invalid_session = session();
    invalid_session.key_id = None;
    invalid_session.sender_key_id = None;

    let err = manager
        .upsert_session(invalid_session)
        .await
        .expect_err("session without key material reference must fail");

    assert_eq!(err.code(), Some(ErrorCode::InvalidParameter));
}

#[tokio::test]
async fn key_managed_resolver_uses_volatile_key_manager_session() {
    let manager = Arc::new(VolatileE2eeKeyManager::new());
    manager.upsert_session(session()).await.expect("session");
    let resolver =
        KeyManagedConversationEncryptionPolicyResolver::new(manager).with_default_suite("x3dh");

    let policy = resolver.policy_for_conversation("conv-1").await.unwrap();

    assert_eq!(policy.tier, EncryptionTier::E2e);
    assert_eq!(
        policy.device_session_id.as_deref(),
        Some("device-session-1")
    );
    assert_eq!(policy.key_id.as_deref(), Some("key-1"));
    assert_eq!(policy.sender_key_id.as_deref(), Some("sender-key-1"));
}

#[tokio::test]
async fn key_managed_resolver_builds_e2e_policy_from_session() {
    let resolver =
        KeyManagedConversationEncryptionPolicyResolver::new(Arc::new(StaticKeyManager {
            session: Some(session()),
        }))
        .with_codec_namespace("test.e2ee")
        .with_default_suite("fallback-suite");

    let policy = resolver.policy_for_conversation("conv-1").await.unwrap();

    assert_eq!(policy.tier, EncryptionTier::E2e);
    assert_eq!(policy.codec_namespace.as_deref(), Some("test.e2ee"));
    assert_eq!(policy.suite.as_deref(), Some("test-suite"));
    assert_eq!(policy.key_id.as_deref(), Some("key-1"));
    assert_eq!(policy.sender_key_id.as_deref(), Some("sender-key-1"));
    assert_eq!(
        policy.device_session_id.as_deref(),
        Some("device-session-1")
    );
}

#[tokio::test]
async fn key_managed_resolver_fails_when_session_is_missing() {
    let resolver =
        KeyManagedConversationEncryptionPolicyResolver::new(Arc::new(StaticKeyManager {
            session: None,
        }));

    let err = resolver
        .policy_for_conversation("conv-1")
        .await
        .expect_err("E2EE without an established session must fail");

    assert_eq!(err.code(), Some(ErrorCode::InvalidParameter));
}

#[tokio::test]
async fn e2e_policy_wraps_plaintext_content_in_encrypted_placeholder() {
    let resolver = Arc::new(StaticConversationEncryptionPolicyResolver::new(
        ConversationEncryptionPolicy::e2e()
            .with_codec_namespace("test.e2ee")
            .with_suite("test-suite")
            .with_sender_key_id("sender-key-1")
            .with_device_session_id("device-session-1"),
    ));
    let interceptor = ContentEncryptionInterceptor::new(resolver, Arc::new(PrefixCodec));
    let ctx = MessageMiddlewareContext::new(MessageOperation::DirectSend);
    let mut message = text_message();

    interceptor.before_send(&mut message, &ctx).await.unwrap();

    assert_eq!(message.message_type, MessageType::Placeholder);
    assert!(message.content.is_none());
    let envelope = encrypted_content_envelope(&message).expect("encrypted envelope");
    assert!(envelope.ciphertext.starts_with(b"cipher:"));
    assert_eq!(envelope.codec_namespace(), Some("test.e2ee"));
    assert_eq!(envelope.suite(), Some("test-suite"));
    assert_eq!(
        envelope
            .attributes
            .get(E2EE_ATTR_SENDER_KEY_ID)
            .map(String::as_str),
        Some("sender-key-1")
    );
    assert_eq!(
        envelope
            .attributes
            .get(E2EE_ATTR_DEVICE_SESSION_ID)
            .map(String::as_str),
        Some("device-session-1")
    );
}

#[tokio::test]
async fn key_managed_resolver_feeds_session_attributes_into_envelope() {
    let resolver = Arc::new(
        KeyManagedConversationEncryptionPolicyResolver::new(Arc::new(StaticKeyManager {
            session: Some(session()),
        }))
        .with_codec_namespace("test.e2ee"),
    );
    let interceptor = ContentEncryptionInterceptor::new(resolver, Arc::new(PrefixCodec));
    let ctx = MessageMiddlewareContext::new(MessageOperation::DirectSend);
    let mut message = text_message();

    interceptor.before_send(&mut message, &ctx).await.unwrap();

    let envelope = encrypted_content_envelope(&message).expect("encrypted envelope");
    assert_eq!(envelope.key_id(), Some("key-1"));
    assert_eq!(
        envelope
            .attributes
            .get(E2EE_ATTR_DEVICE_SESSION_ID)
            .map(String::as_str),
        Some("device-session-1")
    );
    assert_eq!(
        envelope
            .attributes
            .get(E2EE_ATTR_SENDER_KEY_ID)
            .map(String::as_str),
        Some("sender-key-1")
    );
}

#[tokio::test]
async fn transport_policy_leaves_plaintext_content_unchanged() {
    let resolver = Arc::new(StaticConversationEncryptionPolicyResolver::transport());
    let interceptor = ContentEncryptionInterceptor::new(resolver, Arc::new(PrefixCodec));
    let ctx = MessageMiddlewareContext::new(MessageOperation::DirectSend);
    let mut message = text_message();

    interceptor.before_send(&mut message, &ctx).await.unwrap();

    assert_ne!(message.message_type, MessageType::Placeholder);
    assert!(encrypted_content_envelope(&message).is_none());
}

#[tokio::test]
async fn e2e_policy_rejects_empty_plaintext_content() {
    let resolver = Arc::new(StaticConversationEncryptionPolicyResolver::new(
        ConversationEncryptionPolicy::e2e(),
    ));
    let interceptor = ContentEncryptionInterceptor::new(resolver, Arc::new(PrefixCodec));
    let ctx = MessageMiddlewareContext::new(MessageOperation::DirectSend);
    let mut message = IMMessage {
        conversation_id: "conv-1".to_string(),
        ..Default::default()
    };

    let err = interceptor
        .before_send(&mut message, &ctx)
        .await
        .expect_err("empty plaintext must fail closed");
    assert_eq!(err.code(), Some(ErrorCode::InvalidParameter));
}
