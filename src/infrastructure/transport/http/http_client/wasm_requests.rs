use super::*;

impl HttpClient {
    #[cfg(target_arch = "wasm32")]
    pub async fn get<T>(&self, path: &str, query: Option<&HashMap<String, String>>) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request_wasm_json("GET", RequestTarget::path(path), query, None, None)
            .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn get_with_headers<T>(
        &self,
        path: &str,
        query: Option<&HashMap<String, String>>,
        extra_headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request_wasm_json(
            "GET",
            RequestTarget::path(path),
            query,
            None,
            Some(extra_headers),
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn get_full_url<T>(
        &self,
        url: &str,
        query: Option<&HashMap<String, String>>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        wasm_http::fetch_json(
            self.local_tasks,
            "GET",
            url.to_string(),
            query,
            None,
            HashMap::new(),
            None,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn post<B, T>(&self, path: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        self.request_wasm_json(
            "POST",
            RequestTarget::path(path),
            None,
            Some(&body_json),
            None,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn post_with_headers<B, T>(
        &self,
        path: &str,
        body: &B,
        extra_headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        self.request_wasm_json(
            "POST",
            RequestTarget::path(path),
            None,
            Some(&body_json),
            Some(extra_headers),
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn post_full_url<B, T>(&self, url: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        wasm_http::fetch_json(
            self.local_tasks,
            "POST",
            url.to_string(),
            None,
            Some(&body_json),
            HashMap::new(),
            None,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn put<B, T>(&self, path: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        self.request_wasm_json(
            "PUT",
            RequestTarget::path(path),
            None,
            Some(&body_json),
            None,
        )
        .await
    }

    /// PUT 带额外请求头（如 `Idempotency-Key`）。
    #[cfg(target_arch = "wasm32")]
    pub async fn put_with_headers<B, T>(
        &self,
        path: &str,
        body: &B,
        extra_headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        self.request_wasm_json(
            "PUT",
            RequestTarget::path(path),
            None,
            Some(&body_json),
            Some(extra_headers),
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn put_full_url<B, T>(&self, url: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        wasm_http::fetch_json(
            self.local_tasks,
            "PUT",
            url.to_string(),
            None,
            Some(&body_json),
            HashMap::new(),
            None,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn put_bytes_full_url(
        &self,
        url: &str,
        data: &[u8],
        extra_headers: &HashMap<String, String>,
    ) -> Result<HashMap<String, String>> {
        self.put_bytes_full_url_with_progress(url, data, extra_headers, None)
            .await
    }

    /// 同 [`Self::put_bytes_full_url`]；带回调时走 XHR（`fetch` 拿不到上传进度）。
    #[cfg(target_arch = "wasm32")]
    pub async fn put_bytes_full_url_with_progress(
        &self,
        url: &str,
        data: &[u8],
        extra_headers: &HashMap<String, String>,
        on_sent: Option<SentBytesCallback>,
    ) -> Result<HashMap<String, String>> {
        if let Some(on_sent) = on_sent {
            return super::super::wasm_upload_progress::put_bytes_with_progress(
                self.local_tasks,
                url.to_string(),
                data.to_vec(),
                extra_headers.clone(),
                on_sent,
            )
            .await;
        }
        wasm_http::put_object_bytes(
            self.local_tasks,
            url.to_string(),
            data.to_vec(),
            extra_headers,
            false,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) async fn put_browser_file_part(
        &self,
        url: &str,
        data: &[u8],
        extra_headers: &HashMap<String, String>,
    ) -> Result<HashMap<String, String>> {
        wasm_http::put_object_bytes(
            self.local_tasks,
            url.to_string(),
            data.to_vec(),
            extra_headers,
            true,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn delete<T>(&self, path: &str, query: Option<&HashMap<String, String>>) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request_wasm_json("DELETE", RequestTarget::path(path), query, None, None)
            .await
    }

    /// DELETE 带额外请求头（如 `Idempotency-Key`）。
    #[cfg(target_arch = "wasm32")]
    pub async fn delete_with_headers<T>(
        &self,
        path: &str,
        query: Option<&HashMap<String, String>>,
        extra_headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request_wasm_json(
            "DELETE",
            RequestTarget::path(path),
            query,
            None,
            Some(extra_headers),
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn delete_full_url<T>(
        &self,
        url: &str,
        query: Option<&HashMap<String, String>>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        wasm_http::fetch_json(
            self.local_tasks,
            "DELETE",
            url.to_string(),
            query,
            None,
            HashMap::new(),
            None,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn delete_with_body<B, T>(&self, path: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        self.request_wasm_json(
            "DELETE",
            RequestTarget::path(path),
            None,
            Some(&body_json),
            None,
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn delete_with_body_headers<B, T>(
        &self,
        path: &str,
        body: &B,
        extra_headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let body_json = serde_json::to_string(body)
            .map_err(|e| CoreSdkError::system(format!("encode http json body failed: {e}")))?;
        self.request_wasm_json(
            "DELETE",
            RequestTarget::path(path),
            None,
            Some(&body_json),
            Some(extra_headers),
        )
        .await
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn get_bytes_direct_url(&self, url: &str) -> Result<Vec<u8>> {
        wasm_http::fetch_bytes(
            self.local_tasks,
            wasm_http::FetchRequest {
                method: "GET",
                url: url.to_string(),
                query: None,
                body: None,
                content_type: None,
                context_headers: HashMap::new(),
                extra_headers: None,
            },
        )
        .await
    }

    /// 浏览器端的请求循环：与原生同一张重试表（§3.9）。fetch 区分不了「没发出去」与「发出去后
    /// 断了」，只有浏览器报告离线时才确定没发出去；其余网络错误按结果未知处理。
    #[cfg(target_arch = "wasm32")]
    pub(super) async fn request_wasm_json<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        target: RequestTarget,
        query: Option<&HashMap<String, String>>,
        body: Option<&str>,
        extra_headers: Option<&HashMap<String, String>>,
    ) -> Result<T> {
        let core_epoch = self.core_request_epoch().await;
        let client = self.clone();
        let method = method.to_owned();
        let query = query.cloned();
        let body = body.map(|value| value.as_bytes().to_vec());
        let extra = extra_headers.cloned().unwrap_or_default();
        let bytes = wasm_http::spawn_browser_request(self.local_tasks, async move {
            client
                .request_wasm_loop(&method, &target, query.as_ref(), body, &extra, core_epoch)
                .await
        })
        .await?;
        self.decode_scoped_json(&bytes, core_epoch).await
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) async fn request_wasm_loop(
        &self,
        method: &str,
        target: &RequestTarget,
        query: Option<&HashMap<String, String>>,
        body: Option<Vec<u8>>,
        extra: &HashMap<String, String>,
        core_epoch: Option<u64>,
    ) -> Result<Vec<u8>> {
        use crate::infrastructure::transport::http::router::{
            HttpFailure, HttpRetry, classify_status, has_idempotency_key, method_safety,
            network_uncertain, retry_decision,
        };
        self.validate_credential_headers(extra)?;
        let safety = method_safety(method, has_idempotency_key(extra));
        let content_type = body.as_ref().map(|_| "application/json");
        let mut excluded: Vec<u32> = Vec::new();
        let mut pinned: Option<u32> = None;
        let mut retried = false;
        let mut renewed = false;
        loop {
            let resolved = self.resolve(target, &excluded, pinned).await?;
            let headers = self.context_headers(core_epoch).await?;
            let sent = self.core_bearer_in_headers(&headers, extra);
            self.ensure_request_scope(core_epoch).await?;
            let outcome = wasm_http::fetch_bytes(
                self.local_tasks,
                wasm_http::FetchRequest {
                    method,
                    url: resolved.url.clone(),
                    query,
                    body: body.clone(),
                    content_type,
                    context_headers: headers,
                    extra_headers: Some(extra),
                },
            )
            .await;
            self.ensure_request_scope(core_epoch).await?;
            let error = match outcome {
                Ok(bytes) => {
                    return Ok(bytes);
                }
                Err(error) => error,
            };
            if !renewed
                && self
                    .renew_after_core_expiry(&error, sent.as_deref(), core_epoch)
                    .await
            {
                renewed = true;
                continue;
            }
            let failure = match error.as_localized().and_then(|error| error.params) {
                // 有 HTTP 状态：服务端给了响应。
                Some(params) if params.contains_key("httpStatus") => {
                    let status = params
                        .get("httpStatus")
                        .and_then(|status| status.parse::<u16>().ok())
                        .unwrap_or(0);
                    classify_status(
                        status,
                        params.get("retryAfter").map(String::as_str),
                        params.get("machineReason").map(String::as_str),
                    )
                }
                _ if error.code() == Some(crate::error::ErrorCode::NetworkUnreachable) => {
                    Some(HttpFailure::ConnectPhase)
                }
                _ => Some(HttpFailure::Uncertain),
            };
            let Some(failure) = failure else {
                return Err(error);
            };
            let error = match failure {
                HttpFailure::Overloaded { retry_after_ms } => {
                    crate::infrastructure::transport::http::router::overloaded_error(
                        error,
                        retry_after_ms,
                    )
                }
                _ => error,
            };

            if !self.retry_enabled || retried {
                return Err(error);
            }
            retried = true;
            match retry_decision(safety, failure) {
                HttpRetry::AfterEndpointReplacement => {
                    if let Some(ap) = resolved.revision {
                        excluded.push(ap);
                    }
                }
                HttpRetry::AfterOverload { delay_ms } => {
                    pinned = resolved.revision;
                    flare_im_transport::platform::async_time::sleep(
                        std::time::Duration::from_millis(delay_ms),
                    )
                    .await;
                }
                HttpRetry::AfterBackoff { delay_ms } => {
                    flare_im_transport::platform::async_time::sleep(
                        std::time::Duration::from_millis(delay_ms),
                    )
                    .await;
                }
                HttpRetry::Uncertain => return Err(network_uncertain(method, &resolved.url)),
                HttpRetry::GiveUp => return Err(error),
            }
        }
    }
}
