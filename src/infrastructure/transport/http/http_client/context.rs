use super::*;

/// 从 Bearer JWT payload 提取 `sub`（不校验签名，仅用于补齐 `x-user-id` header）。
pub(super) fn jwt_sub_unverified(token: &str) -> Option<String> {
    let payload = token.split('.').nth(1)?.trim();
    if payload.is_empty() {
        return None;
    }
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(payload))
        .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    v.get("sub")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Renews the Core bearer after Core rejected it as expired.
///
/// The long connection authenticates once at CONNECT, so an expired bearer only
/// surfaces on Core HTTP (capabilities, plugins, media). The host owns refresh
/// single-flight and replay protection; the core asks at most once per rejected bearer.
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
pub trait CoreBearerRenewal: Send + Sync {
    /// The current Core bearer (a fresh one after a successful refresh), or `None`.
    async fn renew(&self) -> Option<String>;
}

#[derive(Clone, Default)]
pub(super) struct CoreAuthState {
    token: String,
    epoch: u64,
    user: String,
    app: String,
    renewal: Option<Arc<dyn CoreBearerRenewal>>,
}

#[derive(Default)]
pub struct HttpRequestContext {
    /// Token, owner boundary and renewal authority are installed atomically.
    pub(super) core_auth: RwLock<CoreAuthState>,
    /// Bearers of route scopes an extension owns (scope name → bearer), kept apart from
    /// the Core bearer so that installing one never overwrites the other.
    scoped_bearers: RwLock<HashMap<String, String>>,
    app_id: RwLock<String>,
    user_id: RwLock<String>,
    session_id: RwLock<String>,
    trace_id: Arc<RwLock<String>>,
    language: Arc<RwLock<String>>,
    /// Concurrent expiries renew once; later waiters reuse the bearer already renewed.
    core_renewal_gate: tokio::sync::Mutex<()>,
}

impl HttpRequestContext {
    pub fn new() -> Self {
        Self::default()
    }

    /// A separate credential/principal lifecycle, sharing only non-secret metadata.
    pub fn fork_auth_scope(&self) -> Self {
        Self {
            trace_id: self.trace_id.clone(),
            language: self.language.clone(),
            ..Self::default()
        }
    }

    pub async fn set_core_bearer_renewal(&self, renewal: Option<Arc<dyn CoreBearerRenewal>>) {
        let mut core = self.core_auth.write().await;
        core.renewal = renewal;
        core.epoch = core.epoch.wrapping_add(1);
    }

    pub(super) async fn bearer_with_epoch(&self) -> Option<(String, u64)> {
        let core = self.core_auth.read().await;
        (!core.token.trim().is_empty()).then(|| (core.token.clone(), core.epoch))
    }

    pub(crate) async fn core_epoch(&self) -> u64 {
        self.core_auth.read().await.epoch
    }

    /// Capture a one-use bearer and its owner atomically. A retired operation must
    /// never borrow a different account's bearer during a local lookup.
    pub(crate) async fn bearer_for_user(&self, expected: &str) -> Option<(String, String, u64)> {
        let core = self.core_auth.read().await;
        if core.user != expected
            || expected.is_empty()
            || core.app.is_empty()
            || core.token.trim().is_empty()
        {
            return None;
        }
        Some((core.token.clone(), core.app.clone(), core.epoch))
    }

    pub(crate) async fn ensure_core_epoch(&self, expected: u64) -> Result<()> {
        if self.core_auth.read().await.epoch != expected {
            return Err(CoreSdkError::localized(
                crate::error::ErrorCode::NotConnected,
                "Core request cancelled: credential owner changed",
            ));
        }
        Ok(())
    }

    /// The expected owner was captured before the original request, not after 401.
    pub(super) async fn renew_core_bearer_for_epoch(
        &self,
        rejected: &str,
        expected: u64,
    ) -> Option<String> {
        let _gate = self.core_renewal_gate.lock().await;
        let renewal = {
            let core = self.core_auth.read().await;
            if core.epoch != expected || core.token.trim().is_empty() {
                return None;
            }
            if core.token != rejected {
                return Some(core.token.clone());
            }
            core.renewal.clone()?
        };
        let fresh = renewal
            .renew()
            .await
            .filter(|token| !token.trim().is_empty() && token != rejected)?;
        let mut core = self.core_auth.write().await;
        if core.epoch != expected || core.token.trim().is_empty() {
            return None;
        }
        if core.token != rejected {
            return Some(core.token.clone());
        }
        core.token = fresh.clone();
        Some(fresh)
    }

    pub async fn set_auth_context(&self, token: String, language: Option<String>) {
        {
            let mut core = self.core_auth.write().await;
            // Clear and the next authenticated installation are separate owner
            // boundaries. A request born without credentials cannot later borrow them.
            if token.trim().is_empty() || core.token.trim().is_empty() {
                core.epoch = core.epoch.wrapping_add(1);
            }
            if token.trim().is_empty() {
                core.user.clear();
                core.app.clear();
            }
            core.token = token;
        }
        if let Some(language) = language {
            *self.language.write().await = language;
        }
    }

    /// Install the bearer of credential `scope` with the request identity
    /// (`x-app-id` / `x-user-id` / `x-trace-id`). Clients bound to the scope
    /// ([`HttpClient::with_credential_scope`]) send it; Core HTTP never does.
    pub async fn set_scoped_context(
        &self,
        scope: &str,
        bearer: String,
        app_id: String,
        user_id: String,
        language: Option<String>,
    ) {
        self.scoped_bearers
            .write()
            .await
            .insert(scope.to_string(), bearer);
        *self.app_id.write().await = app_id;
        *self.user_id.write().await = user_id;
        if self.trace_id.read().await.is_empty() {
            *self.trace_id.write().await = Uuid::new_v4().to_string();
        }
        if let Some(language) = language {
            *self.language.write().await = language;
        }
    }

    /// Drop every scoped bearer and the request identity and session installed with them.
    pub async fn clear_scoped_context(&self) {
        self.scoped_bearers.write().await.clear();
        *self.app_id.write().await = String::new();
        *self.user_id.write().await = String::new();
        *self.session_id.write().await = String::new();
    }

    /// The session represented by the scoped bearers, sent as `x-session-id` so the
    /// backend can tell this session from the account's other active sessions.
    pub async fn set_session_id(&self, session_id: String) {
        *self.session_id.write().await = session_id.trim().to_string();
    }

    /// 补齐或刷新 `x-user-id` / `x-app-id`（IM `login` 后扩展的后台请求依赖此字段）。
    pub async fn ensure_identity(&self, user_id: &str, app_id: &str) {
        let uid = user_id.trim();
        let tid = if app_id.trim().is_empty() {
            String::new()
        } else {
            crate::domain::config::model::defaults::normalize_app_id(app_id.trim())
        };
        {
            let mut core = self.core_auth.write().await;
            if (!uid.is_empty() && core.user != uid) || (!tid.is_empty() && core.app != tid) {
                core.epoch = core.epoch.wrapping_add(1);
                if !uid.is_empty() {
                    core.user = uid.to_string();
                }
                if !tid.is_empty() {
                    core.app = tid.clone();
                }
            }
        }
        // Explicitly installed scoped contexts keep their own identity.
        if !uid.is_empty() {
            *self.user_id.write().await = uid.to_string();
        }
        if !tid.is_empty() {
            *self.app_id.write().await = tid;
        }
    }

    /// 从 `scope` 的 Bearer（为空时用 IM Bearer）解析 `sub` 并写回 `user_id`（JWT 形态：`a.b.c`）。
    pub async fn sync_user_id_from_token(&self, scope: Option<&str>) {
        let scoped = self.scoped_bearer(scope).await;
        let token = if !scoped.trim().is_empty() {
            scoped
        } else {
            self.core_auth.read().await.token.clone()
        };
        if let Some(sub) = jwt_sub_unverified(token.trim()) {
            *self.user_id.write().await = sub;
        }
    }

    pub async fn set_trace_id(&self, trace_id: String) {
        *self.trace_id.write().await = trace_id;
    }

    pub(super) async fn scoped_bearer(&self, scope: Option<&str>) -> String {
        match scope {
            Some(scope) => self
                .scoped_bearers
                .read()
                .await
                .get(scope)
                .cloned()
                .unwrap_or_default(),
            None => String::new(),
        }
    }

    /// Headers for Core HTTP (media, presence): the IM Bearer when set. Scoped
    /// bearers belong to extension backends and Core does not accept them.
    pub async fn build_core_headers(&self) -> HashMap<String, String> {
        self.core_headers_for_epoch(None).await.unwrap_or_default()
    }

    pub(super) async fn core_headers_for_epoch(
        &self,
        expected: Option<u64>,
    ) -> Result<HashMap<String, String>> {
        let core = self.core_auth.read().await.clone();
        if expected.is_some_and(|epoch| epoch != core.epoch) {
            return Err(CoreSdkError::localized(
                crate::error::ErrorCode::NotConnected,
                "Core request cancelled: credential owner changed",
            ));
        }
        let mut headers = self.metadata_headers().await;
        if !core.token.trim().is_empty() {
            headers.insert(
                "Authorization".into(),
                format!("Bearer {}", core.token.trim()),
            );
        }
        headers.insert(
            "x-app-id".into(),
            crate::domain::config::model::defaults::normalize_app_id(core.app),
        );
        if !core.user.is_empty() {
            headers.insert("x-user-id".into(), core.user);
        }
        self.ensure_core_epoch(core.epoch).await?;
        Ok(headers)
    }

    /// Headers for a request in credential `scope`: that scope's bearer when set,
    /// none without a scope. Identity and session headers are shared by all scopes.
    pub async fn build_scoped_headers(&self, scope: Option<&str>) -> HashMap<String, String> {
        let token = self.scoped_bearer(scope).await;
        let mut app_id = crate::domain::config::model::defaults::normalize_app_id(
            self.app_id.read().await.trim(),
        );
        let mut user_id = self.user_id.read().await.trim().to_string();
        if user_id.is_empty()
            && !token.trim().is_empty()
            && let Some(sub) = jwt_sub_unverified(token.trim())
        {
            user_id = sub.clone();
            *self.user_id.write().await = sub;
        }
        if app_id.is_empty() {
            app_id = "0".to_string();
        }
        *self.app_id.write().await = app_id.clone();
        let session_id = self.session_id.read().await.clone();
        let mut headers = self.metadata_headers().await;
        if !token.trim().is_empty() {
            headers.insert(
                "Authorization".to_string(),
                format!("Bearer {}", token.trim()),
            );
        }
        if !app_id.is_empty() {
            headers.insert("x-app-id".to_string(), app_id);
        }
        if !user_id.is_empty() {
            headers.insert("x-user-id".to_string(), user_id);
        }
        if !session_id.is_empty() {
            headers.insert("x-session-id".to_string(), session_id);
        }
        headers
    }

    pub(super) async fn metadata_headers(&self) -> HashMap<String, String> {
        let trace_id = self.trace_id.read().await.clone();
        let language = self.language.read().await.clone();
        let mut headers = HashMap::new();
        if trace_id.is_empty() {
            headers.insert("x-trace-id".to_string(), Uuid::new_v4().to_string());
        } else {
            headers.insert("x-trace-id".to_string(), trace_id);
        }
        headers.insert("x-request-id".to_string(), Uuid::new_v4().to_string());
        if !language.trim().is_empty() {
            headers.insert("Accept-Language".to_string(), language);
        }
        headers
    }
}
