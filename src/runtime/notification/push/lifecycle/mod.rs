//! Product-neutral OS token lifecycle. Intent is saved BEFORE a possible write;
//! logout can revoke by capability without retaining a bearer or an OS token on disk.
//!
//! The browser has no OS push token (APNs, FCM, Getui): registration needs a native host, so
//! a wasm32 build never configures, attaches or reconciles, and reports `disabled`. Those
//! paths return before any journal, URL or HTTP work, which keeps that code out of the
//! web bundle.
pub use crate::domain::notification::model::push::{
    ClearPushTokenRequest, PushLifecycleStatus, PushTokenInput, SetPushPermissionRequest,
};
use crate::{
    error::{CoreSdkError, ErrorCode, Result},
    infrastructure::transport::http::{
        HttpApiResponse, HttpClient, encode_path_segment, unwrap_api_response,
    },
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
mod diagnosis;
mod journal;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/unit/runtime/notification/push/lifecycle/tests.rs"]
pub(crate) mod tests;
use journal::{Confirmed, Intent, Journal, JournalChange, JournalLease};

#[derive(Clone)]
struct Session {
    epoch: u64,
    generation: Arc<AtomicU64>,
    push_token_path: String,
    http: HttpClient,
    /// The binding's `expiresAtMs` is checked against the server's clock.
    server_clock: crate::runtime::link::server_clock::ServerClock,
    /// Digest of the session identity (user, app, device) a binding belongs to.
    owner: String,
}
impl Session {
    fn current(&self) -> bool {
        self.generation.load(Ordering::Acquire) == self.epoch
    }
}
pub(crate) struct AttachPushSession {
    pub epoch: u64,
    pub generation: Arc<AtomicU64>,
    pub user: String,
    pub app: String,
    pub device: String,
    pub http: HttpClient,
    pub token: String,
    pub root: PathBuf,
    pub server_clock: crate::runtime::link::server_clock::ServerClock,
}
struct Attempt {
    /// The session generation that registered or claimed it; `None` for a binding confirmed
    /// before a restart that no session has claimed yet.
    epoch: Option<u64>,
    provider: String,
    /// Digest of the identity it was registered for.
    owner: String,
    /// Digest of the registered input.
    digest: String,
    confirmed: bool,
}
impl Attempt {
    /// A binding confirmed before a restart. It is read back once a session claims it.
    fn restored(provider: &str, confirmed: &Confirmed) -> Self {
        Self {
            epoch: None,
            provider: provider.to_owned(),
            owner: confirmed.owner.clone(),
            digest: confirmed.input.clone(),
            confirmed: false,
        }
    }
}
#[derive(Default)]
struct State {
    permission: bool,
    desired: BTreeMap<String, PushTokenInput>,
    session: Option<Session>,
    transport: Option<HttpClient>,
    journal: Option<Journal>,
    attempts: BTreeMap<String, Attempt>,
    last_error: Option<String>,
}
#[derive(Clone, Default)]
pub(crate) struct PushLifecycle {
    state: Arc<Mutex<State>>,
    io: Arc<tokio::sync::Mutex<()>>,
}
/// `deliverable`: the app has this channel enabled and published; absent (old server) delivers.
#[derive(Deserialize)]
struct View {
    #[serde(default)]
    version: String,
    #[serde(default)]
    current_binding_id: String,
    state: String,
    #[serde(default)]
    deliverable: Option<bool>,
}
#[derive(Deserialize)]
struct Registered {
    success: bool,
    binding_id: String,
    #[serde(default)]
    deliverable: Option<bool>,
}
#[derive(Deserialize)]
struct Revoked {
    success: bool,
}
fn failure(code: ErrorCode) -> CoreSdkError {
    CoreSdkError::localized(code, "push lifecycle unavailable; reconcile pending intent")
}
fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
/// 登记的身份：令牌之外，登记附带的元数据也算在内。任何一项变了都和换了令牌一样，下一次对账时
/// 撤销旧登记、按 CAS 重新登记，服务端才会按新的包名、环境、语言去推。
fn input_digest(input: &PushTokenInput) -> String {
    let field = |value: &Option<String>| {
        value
            .as_deref()
            .map_or_else(|| "-".to_owned(), |value| format!("+{value}"))
    };
    // 能力的先后不算变化。
    let capabilities = input.capabilities.as_ref().map_or_else(
        || "-".to_owned(),
        |capabilities| {
            let mut sorted = capabilities.clone();
            sorted.sort();
            format!("+{}", sorted.join(","))
        },
    );
    digest(&format!(
        "{}:{}:{}\0{}\0{}\0{}\0{}\0{}\0{}",
        input.provider,
        input.platform,
        input.token,
        field(&input.app_bundle),
        field(&input.environment),
        field(&input.locale),
        field(&input.time_zone),
        field(&input.app_version),
        capabilities
    ))
}
/// PUT 登记请求体使用网关契约字段，包含令牌、CAS 和已提供的设备元数据。
fn binding_body(
    input: &PushTokenInput,
    binding_id: &str,
    expected_version: &str,
    expires_at_ms: i64,
) -> serde_json::Value {
    let mut body = serde_json::Map::new();
    body.insert("provider".into(), input.provider.clone().into());
    body.insert("platform".into(), input.platform.clone().into());
    body.insert("token".into(), input.token.clone().into());
    body.insert("binding_id".into(), binding_id.into());
    body.insert("expected_version".into(), expected_version.into());
    body.insert("expires_at_ms".into(), expires_at_ms.into());
    for (key, value) in [
        ("app_bundle", &input.app_bundle),
        ("environment", &input.environment),
        ("locale", &input.locale),
        ("time_zone", &input.time_zone),
        ("app_version", &input.app_version),
    ] {
        if let Some(value) = value {
            body.insert(key.into(), value.clone().into());
        }
    }
    if let Some(capabilities) = &input.capabilities {
        body.insert("capabilities".into(), capabilities.clone().into());
    }
    serde_json::Value::Object(body)
}
fn valid_provider(provider: &str) -> bool {
    matches!(provider, "apns" | "fcm" | "getui" | "jpush")
}
/// 已知的推送能力：Android FCM 收数据消息、iOS 通知服务扩展。
const KNOWN_CAPABILITIES: &[&str] = &["dataMessages", "serviceExtension"];
/// 元数据只做轻校验：长度、字符集、取值在已知集合里。不认识的值直接拒绝，不静默丢弃。
fn valid_metadata(input: &PushTokenInput) -> bool {
    let plain = |value: &str, max: usize, extra: &[u8]| {
        !value.is_empty()
            && value.len() <= max
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
    };
    input
        .app_bundle
        .as_deref()
        .is_none_or(|value| plain(value, 255, b"._-".as_slice()))
        && match input.environment.as_deref() {
            None => true,
            Some("sandbox" | "production") => {
                input.provider == "apns"
                    || (input.provider == "jpush"
                        && flare_im_core_protocol::client_platform::normalize_device_platform(
                            &input.platform,
                        ) == Some("ios"))
            }
            Some(_) => false,
        }
        && input
            .locale
            .as_deref()
            .is_none_or(|value| plain(value, 35, b"-_".as_slice()))
        && input
            .time_zone
            .as_deref()
            .is_none_or(|value| plain(value, 64, b"/_-+".as_slice()))
        && input.app_version.as_deref().is_none_or(|value| {
            !value.trim().is_empty() && value.len() <= 64 && !value.chars().any(char::is_control)
        })
        && input.capabilities.as_deref().is_none_or(|capabilities| {
            capabilities.iter().enumerate().all(|(index, capability)| {
                KNOWN_CAPABILITIES.contains(&capability.as_str())
                    && !capabilities[..index].contains(capability)
            })
        })
}
fn validate(input: &PushTokenInput) -> Result<()> {
    if cfg!(target_arch = "wasm32") {
        return Err(CoreSdkError::localized(
            ErrorCode::OperationNotSupported,
            "native OS push registration requires a native host",
        ));
    }
    if !valid_provider(&input.provider)
        || !matches!(input.platform.as_str(), "ios" | "android" | "harmony")
        || input.token.is_empty()
        || input.token.len() > 4096
        || input
            .token
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
        || (input.provider == "apns"
            && (!input.token.bytes().all(|b| b.is_ascii_hexdigit()) || input.token.len() > 512))
        || !valid_metadata(input)
    {
        return Err(failure(ErrorCode::InvalidParameter));
    }
    Ok(())
}
impl PushLifecycle {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn update(&self, input: PushTokenInput) -> Result<()> {
        validate(&input)?;
        let mut s = self.lock();
        s.desired.insert(input.provider.clone(), input);
        s.last_error = None;
        Ok(())
    }
    /// The host withdrew the provider's token: its bindings are revoked.
    pub fn clear(&self, provider: &str) -> Result<()> {
        if !valid_provider(provider) {
            return Err(failure(ErrorCode::InvalidParameter));
        }
        let mut s = self.lock();
        s.desired.remove(provider);
        s.attempts.retain(|_, attempt| attempt.provider != provider);
        Ok(())
    }
    /// Whether the user allows notifications (as the platform last reported).
    pub fn notifications_allowed(&self) -> bool {
        self.lock().permission
    }
    /// Push can alert this device: permission, a session, and a binding of it the server confirmed
    /// (restored ones too) whose channel was not reported undeliverable. Never before login.
    pub fn push_ready(&self) -> bool {
        let s = self.lock();
        s.permission
            && s.session.as_ref().is_some_and(Session::current)
            && s.journal.as_ref().is_some_and(|journal| {
                journal.entries.iter().any(|entry| {
                    entry
                        .confirmed
                        .as_ref()
                        .is_some_and(|confirmed| confirmed.deliverable != Some(false))
                        && self.keep_unlocked(&s, &digest(&entry.revocation_token))
                })
            })
    }
    /// Permission starts unknown (`false`) and keeps restored bindings; an explicit denial revokes.
    pub fn permission(&self, allowed: bool) {
        let mut s = self.lock();
        s.permission = allowed;
        if !allowed {
            s.attempts.clear();
        }
    }
    /// The session is gone for now (reconnect, account open). Confirmed bindings wait for the next
    /// session, which keeps them if it is the same identity; unconfirmed ones are revoked.
    pub fn detach(&self) {
        self.lock().session = None;
    }
    /// Explicit logout: every binding on this device is revoked, claimed or not.
    pub fn sign_out(&self) {
        let mut s = self.lock();
        s.session = None;
        s.attempts.clear();
    }
    /// Load revoke-only intent without a login. Serializes endpoint changes with IO;
    /// old capabilities are never forwarded to a newly configured deployment.
    pub async fn configure(&self, http: HttpClient, root: PathBuf, device: &str) -> Result<()> {
        let lease = self.journal_lease().await;
        self.configure_under_lease(&lease, http, root, device).await
    }
    async fn configure_under_lease(
        &self,
        lease: &JournalLease,
        http: HttpClient,
        root: PathBuf,
        device: &str,
    ) -> Result<()> {
        if cfg!(target_arch = "wasm32") {
            return Ok(());
        }
        // 路由客户端的入口来自验签后的接入清单（开发模式来自本机配置），不再逐个校验地址；
        // 固定入口（测试替身）仍只接受 https 或本机 http。
        if !http.is_routed() {
            // 带 userinfo 的地址在解析时就被拒绝。
            let endpoint = flare_im_core_protocol::access::ParsedUrl::parse(http.base_url())
                .map_err(|_| failure(ErrorCode::ConfigurationError))?;
            let host = endpoint.host_str();
            let local = host == "localhost"
                || host.ends_with(".localhost")
                || host
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback());
            if endpoint.query().is_some()
                || endpoint.fragment().is_some()
                || !(endpoint.scheme() == "https" || endpoint.scheme() == "http" && local)
            {
                return Err(failure(ErrorCode::ConfigurationError));
            }
        }
        if matches!(device, "" | "." | "..")
            || device.len() > 128
            || device.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(failure(ErrorCode::InvalidParameter));
        }
        let root = root
            .join("push-lifecycle")
            .join(digest(&format!("{}\0{device}", http.endpoint_identity())));
        let transport = http.anonymous_clone();
        {
            let mut state = self.lock();
            if state
                .journal
                .as_ref()
                .is_some_and(|journal| journal.root() == root)
            {
                state.transport = Some(transport);
                return Ok(());
            }
        }
        self.run_journal_io(lease, move |lifecycle| {
            lifecycle.open_journal(root, transport)
        })
        .await
    }
    pub async fn attach(&self, request: AttachPushSession) -> Result<()> {
        if cfg!(target_arch = "wasm32") {
            return Ok(());
        }
        let AttachPushSession {
            epoch,
            generation,
            user,
            app,
            device,
            http,
            token,
            root,
            server_clock,
        } = request;
        use base64::Engine;
        let claims = token
            .split('.')
            .nth(1)
            .filter(|v| v.len() <= 16384)
            .and_then(|v| {
                base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .decode(v)
                    .ok()
            })
            .and_then(|v| serde_json::from_slice::<serde_json::Value>(&v).ok());
        if claims.as_ref().is_none_or(|v| {
            v["sub"].as_str() != Some(user.as_str())
                || v["app_id"].as_str() != Some(app.as_str())
                || v["device_id"].as_str() != Some(device.as_str())
        }) || device.is_empty()
            || device.len() > 128
        {
            return Err(failure(ErrorCode::AuthenticationFailed));
        }
        let segment =
            encode_path_segment(&device).ok_or_else(|| failure(ErrorCode::InvalidParameter))?;
        let push_token_path = format!("/api/v1/devices/{segment}/push-token");
        let pinned = http.pinned_core_auth(token, &user, &app).await;
        let lease = self.journal_lease().await;
        if generation.load(Ordering::Acquire) != epoch {
            return Err(failure(ErrorCode::NotConnected));
        }
        self.configure_under_lease(&lease, pinned.clone(), root, &device)
            .await?;
        let owner = digest(&format!("{user}\0{app}\0{device}"));
        let mut s = self.lock();
        if generation.load(Ordering::Acquire) != epoch {
            return Err(failure(ErrorCode::NotConnected));
        }
        // Bindings of the same identity (kept across a restart or a re-login) belong to this
        // session; another identity's (an account switch) are revoked.
        for attempt in s.attempts.values_mut() {
            if attempt.owner == owner {
                attempt.epoch = Some(epoch);
            }
        }
        s.session = Some(Session {
            epoch,
            generation,
            push_token_path,
            http: pinned,
            server_clock,
            owner,
        });
        s.last_error = None;
        Ok(())
    }
    pub fn status(&self) -> PushLifecycleStatus {
        if cfg!(target_arch = "wasm32") {
            return PushLifecycleStatus {
                state: "disabled".into(),
                configured_providers: 0,
                registered_providers: 0,
                pending_revocations: 0,
                last_error: None,
            };
        }
        let s = self.lock();
        let confirmed = s
            .attempts
            .values()
            .filter(|a| a.confirmed && Self::serves(&s, a))
            .count();
        let pending = s.journal.as_ref().map_or(0, |j| {
            j.entries
                .iter()
                .filter(|e| !self.keep_unlocked(&s, &digest(&e.revocation_token)))
                .count()
        });
        PushLifecycleStatus {
            state: if pending > 0 || s.last_error.is_some() {
                "pending"
            } else if !s.permission {
                "disabled"
            } else if s.session.as_ref().is_none_or(|v| !v.current()) {
                "waitingForSession"
            } else if s.desired.is_empty() {
                "waitingForToken"
            } else if confirmed == s.desired.len() {
                "registered"
            } else {
                "pending"
            }
            .into(),
            configured_providers: s.desired.len() as u32,
            registered_providers: confirmed as u32,
            pending_revocations: pending as u32,
            last_error: s.last_error.clone(),
        }
    }
    fn keep(&self, id: &str) -> bool {
        let s = self.lock();
        self.keep_unlocked(&s, id)
    }
    pub async fn reconcile(&self) -> PushLifecycleStatus {
        let result = crate::runtime::executor::timeout(Duration::from_secs(20), self.run()).await;
        if !matches!(result, Ok(Ok(()))) {
            self.lock().last_error = Some("unavailable".into());
        }
        self.status()
    }
    async fn run(&self) -> Result<()> {
        if cfg!(target_arch = "wasm32") {
            return Ok(());
        }
        let lease = self.journal_lease().await;
        let Some(transport) = self.lock().transport.clone() else {
            return Ok(());
        };
        let endpoint = digest(&transport.endpoint_identity());
        self.reconcile_journal(&lease, &transport, &endpoint, true)
            .await?;
        let (session, desired, permission) = {
            let s = self.lock();
            (s.session.clone(), s.desired.clone(), s.permission)
        };
        let Some(session) = session.filter(|s| permission && s.current()) else {
            self.lock().last_error = None;
            return Ok(());
        };
        let mut registered = false;
        for input in desired.into_values() {
            let already_registered = {
                let s = self.lock();
                s.attempts
                    .values()
                    .any(|a| a.provider == input.provider && a.confirmed && Self::serves(&s, a))
            };
            if already_registered {
                continue;
            }
            if !self
                .register_provider(&lease, &session, &endpoint, &input)
                .await?
            {
                return Ok(());
            }
            registered = true;
        }
        if registered {
            // Establish before breaking: the bindings a new one replaced go only now.
            self.reconcile_journal(&lease, &transport, &endpoint, false)
                .await?;
        }
        self.lock().last_error = None;
        Ok(())
    }
    async fn register_provider(
        &self,
        lease: &JournalLease,
        session: &Session,
        endpoint: &str,
        input: &PushTokenInput,
    ) -> Result<bool> {
        let attempt = Attempt {
            epoch: Some(session.epoch),
            provider: input.provider.clone(),
            owner: session.owner.clone(),
            digest: input_digest(input),
            confirmed: false,
        };
        if !session.current() || !Self::serves(&self.lock(), &attempt) {
            return Ok(false);
        }
        let view = self.inspect(session, &input.provider, "").await?;
        if !Self::serves(&self.lock(), &attempt) {
            return Ok(false);
        }
        let secret = rand::random::<[u8; 32]>()
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>();
        let id = digest(&secret);
        let intent = Intent {
            revocation_token: secret,
            endpoint: endpoint.to_owned(),
            provider: input.provider.clone(),
            confirmed: None,
        };
        self.persist_journal_change(lease, JournalChange::Record(intent))
            .await?;
        {
            let mut state = self.lock();
            if !Self::serves(&state, &attempt) {
                return Ok(false);
            }
            state.attempts.insert(id.clone(), attempt);
        }
        // The server enforces the deadline against its own clock.
        let now = session.server_clock.now_ms();
        let body = binding_body(input, &id, &view.version, now + 120_000);
        let response: HttpApiResponse<Registered> =
            io(session.http.put(&session.push_token_path, &body)).await?;
        let response = unwrap_api_response(response, "register push binding")?;
        if !response.success || response.binding_id != id {
            return Err(failure(ErrorCode::InternalError));
        }
        self.confirm_binding(lease, &id, response.deliverable)
            .await?;
        Ok(true)
    }

    /// The server confirmed the binding: write whose it is, what it registered and whether its
    /// channel delivers to the journal first, so a restart keeps it, then mark it confirmed.
    async fn confirm_binding(
        &self,
        lease: &JournalLease,
        id: &str,
        deliverable: Option<bool>,
    ) -> Result<()> {
        let confirmed = {
            let s = self.lock();
            s.attempts
                .get(id)
                .filter(|_| self.keep_unlocked(&s, id))
                .map(|a| Confirmed {
                    owner: a.owner.clone(),
                    input: a.digest.clone(),
                    deliverable,
                })
        };
        match confirmed {
            Some(confirmed) => {
                self.persist_journal_change(
                    lease,
                    JournalChange::Confirm(id.to_owned(), Some(confirmed)),
                )
                .await
            }
            None => Ok(()),
        }
    }

    async fn retain_registered_binding(
        &self,
        lease: &JournalLease,
        id: &str,
        provider: &str,
        read_deliverable: bool,
    ) -> Result<bool> {
        let (confirmed, session) = {
            let s = self.lock();
            if !self.keep_unlocked(&s, id) {
                return Ok(false);
            }
            (
                s.attempts.get(id).is_some_and(|a| a.confirmed),
                s.session.clone(),
            )
        };
        // Kept between sessions only when confirmed: read back once a session claims it.
        let Some(session) = session.filter(Session::current) else {
            return Ok(true);
        };
        if confirmed {
            // Staff may have switched the channel since: read it once per reconcile. A failed read
            // keeps what was known and is not an error.
            if read_deliverable
                && let Ok(view) = self.inspect(&session, provider, id).await
                && view.state == "active"
                && view.current_binding_id == id
            {
                let _ = self.confirm_binding(lease, id, view.deliverable).await;
            }
            return Ok(true);
        }
        let view = self.inspect(&session, provider, id).await?;
        if view.state != "active" || view.current_binding_id != id || !self.keep(id) {
            return Ok(false);
        }
        self.confirm_binding(lease, id, view.deliverable).await?;
        Ok(true)
    }

    /// `read_deliverable`: read confirmed bindings' `deliverable` back too (first pass only).
    async fn reconcile_journal(
        &self,
        lease: &JournalLease,
        transport: &HttpClient,
        endpoint: &str,
        read_deliverable: bool,
    ) -> Result<()> {
        let entries = self
            .lock()
            .journal
            .as_ref()
            .map(|j| j.entries.clone())
            .unwrap_or_default();
        for intent in entries {
            if intent.endpoint != endpoint {
                return Err(failure(ErrorCode::ConfigurationError));
            }
            let id = digest(&intent.revocation_token);
            if self
                .retain_registered_binding(lease, &id, &intent.provider, read_deliverable)
                .await?
            {
                continue;
            }
            // Drop the confirmed mark before the request: a revoke lost offline is retried after a
            // restart instead of being kept.
            if intent.confirmed.is_some() {
                self.persist_journal_change(lease, JournalChange::Confirm(id.clone(), None))
                    .await?;
            }
            let response: HttpApiResponse<Revoked> = io(transport.post(
                "/api/v1/push/bindings/revoke",
                &serde_json::json!({"revocation_token":intent.revocation_token}),
            ))
            .await?;
            if !unwrap_api_response(response, "revoke push binding")?.success {
                return Err(failure(ErrorCode::InternalError));
            }
            self.persist_journal_change(lease, JournalChange::Remove(id))
                .await?;
        }
        Ok(())
    }

    /// Whether the journal keeps this binding (I2: establish before breaking). A confirmed binding
    /// goes only on logout, an account switch, a denied permission or a withdrawn token, or once a
    /// replacement for its provider is registered. Until a session, permission and token are
    /// known (a restart, a background launch, a re-login) it stays.
    fn keep_unlocked(&self, s: &State, id: &str) -> bool {
        let Some(attempt) = s.attempts.get(id) else {
            return false;
        };
        // A stale session is one being detached (account open): treat it as none.
        let Some(session) = s.session.as_ref().filter(|session| session.current()) else {
            // Between sessions a binding stays once the server confirmed it (marked in the journal).
            return s.journal.as_ref().is_some_and(|j| {
                j.entries
                    .iter()
                    .any(|e| e.confirmed.is_some() && digest(&e.revocation_token) == id)
            });
        };
        // The session claims its identity's bindings on attach; one it did not claim is another
        // account's.
        attempt.epoch == Some(session.epoch)
            && (Self::serves(s, attempt) || !Self::replaced(s, id, attempt))
    }

    /// The binding is the one this session wants now: permission given, same identity and input.
    fn serves(state: &State, attempt: &Attempt) -> bool {
        state.permission
            && state.session.as_ref().is_some_and(|session| {
                session.current()
                    && Some(session.epoch) == attempt.epoch
                    && session.owner == attempt.owner
            })
            && state
                .desired
                .get(&attempt.provider)
                .is_some_and(|input| input_digest(input) == attempt.digest)
    }

    /// Another confirmed binding of the same provider now serves in its place.
    fn replaced(state: &State, id: &str, attempt: &Attempt) -> bool {
        state.attempts.iter().any(|(other_id, other)| {
            other_id != id
                && other.provider == attempt.provider
                && other.confirmed
                && Self::serves(state, other)
        })
    }
    async fn inspect(&self, session: &Session, provider: &str, id: &str) -> Result<View> {
        let query = std::collections::HashMap::from([
            ("provider".into(), provider.into()),
            ("binding_id".into(), id.into()),
        ]);
        let result: HttpApiResponse<View> =
            io(session.http.get(&session.push_token_path, Some(&query))).await?;
        let value = unwrap_api_response(result, "inspect push binding")?;
        if (!value.version.is_empty() && !hex_id(&value.version))
            || (!value.current_binding_id.is_empty() && !hex_id(&value.current_binding_id))
            || !matches!(
                value.state.as_str(),
                "absent" | "active" | "revoked" | "notCurrent"
            )
        {
            return Err(failure(ErrorCode::InternalError));
        }
        Ok(value)
    }
}
fn hex_id(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
async fn io<T>(future: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    let request = std::pin::pin!(future);
    let deadline = std::pin::pin!(crate::runtime::executor::delay(Duration::from_secs(5)));
    match futures::future::select(request, deadline).await {
        futures::future::Either::Left((result, _)) => {
            result.map_err(|_| failure(ErrorCode::InternalError))
        }
        futures::future::Either::Right(_) => Err(failure(ErrorCode::OperationTimeout)),
    }
}
