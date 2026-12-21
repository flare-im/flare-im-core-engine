use super::*;

impl HttpClient {
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn get<T>(&self, path: &str, query: Option<&HashMap<String, String>>) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::GET,
            RequestTarget::path(path),
            query,
            None::<&()>,
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn get_with_headers<T>(
        &self,
        path: &str,
        query: Option<&HashMap<String, String>>,
        headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request_with_headers(
            reqwest::Method::GET,
            RequestTarget::path(path),
            query,
            None::<&()>,
            headers,
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn get_full_url<T>(
        &self,
        url: &str,
        query: Option<&HashMap<String, String>>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::GET,
            RequestTarget::url(url),
            query,
            None::<&()>,
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn post<B, T>(&self, path: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::POST,
            RequestTarget::path(path),
            None,
            Some(body),
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn post_with_headers<B, T>(
        &self,
        path: &str,
        body: &B,
        headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request_with_headers(
            reqwest::Method::POST,
            RequestTarget::path(path),
            None,
            Some(body),
            headers,
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn post_full_url<B, T>(&self, url: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::POST,
            RequestTarget::url(url),
            None,
            Some(body),
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn put<B, T>(&self, path: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::PUT,
            RequestTarget::path(path),
            None,
            Some(body),
        )
        .await
    }

    /// PUT 带额外请求头（如 `Idempotency-Key`）。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn put_with_headers<B, T>(
        &self,
        path: &str,
        body: &B,
        headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request_with_headers(
            reqwest::Method::PUT,
            RequestTarget::path(path),
            None,
            Some(body),
            headers,
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn put_full_url<B, T>(&self, url: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::PUT,
            RequestTarget::url(url),
            None,
            Some(body),
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn put_bytes_full_url(
        &self,
        url: &str,
        data: &[u8],
        headers: &HashMap<String, String>,
    ) -> Result<HashMap<String, String>> {
        self.put_bytes_full_url_with_progress(url, data, headers, None)
            .await
    }

    /// 同 [`Self::put_bytes_full_url`]，上传过程中按块回报已发送字节数。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn put_bytes_full_url_with_progress(
        &self,
        url: &str,
        data: &[u8],
        headers: &HashMap<String, String>,
        on_sent: Option<SentBytesCallback>,
    ) -> Result<HashMap<String, String>> {
        self.ensure_tls_ready()?;
        let client = self.client_for_url(url)?;
        let total = data.len() as u64;
        let mut req = match on_sent.clone() {
            // 流式 body 长度未知，不显式给 Content-Length 就会变成 chunked，
            // 对象存储的预签名 PUT 不接受 chunked。
            Some(on_sent) => client
                .put(url.to_string())
                .body(counted_bytes_body(
                    bytes::Bytes::copy_from_slice(data),
                    on_sent,
                ))
                .header(reqwest::header::CONTENT_LENGTH, total.to_string()),
            None => client.put(url.to_string()).body(data.to_vec()),
        };
        for (key, value) in headers {
            if on_sent.is_some()
                && key.eq_ignore_ascii_case(reqwest::header::CONTENT_LENGTH.as_str())
            {
                continue;
            }
            req = req.header(key, value);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| CoreSdkError::system(format!("http put bytes failed: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(CoreSdkError::general_error(format!(
                "http put bytes status not success: {status}"
            )));
        }
        if let Some(on_sent) = on_sent.as_ref() {
            on_sent(total);
        }
        let mut out = HashMap::new();
        for (key, value) in resp.headers() {
            if let Ok(text) = value.to_str() {
                out.insert(key.as_str().to_string(), text.to_string());
            }
        }
        Ok(out)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn put_file_full_url(
        &self,
        url: &str,
        path: &std::path::Path,
        content_len: u64,
        headers: &HashMap<String, String>,
    ) -> Result<HashMap<String, String>> {
        self.put_file_full_url_with_progress(url, path, content_len, headers, None)
            .await
    }

    /// 同 [`Self::put_file_full_url`]，边读文件边回报已发送字节数。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn put_file_full_url_with_progress(
        &self,
        url: &str,
        path: &std::path::Path,
        content_len: u64,
        headers: &HashMap<String, String>,
        on_sent: Option<SentBytesCallback>,
    ) -> Result<HashMap<String, String>> {
        self.ensure_tls_ready()?;
        let client = self.client_for_url(url)?;
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|e| CoreSdkError::general_error(format!("open upload file failed: {e}")))?;
        let mut req = client.put(url.to_string()).body(match on_sent.clone() {
            Some(on_sent) => counted_file_body(file, on_sent),
            None => reqwest::Body::from(file),
        });
        for (key, value) in headers {
            if !key.eq_ignore_ascii_case(reqwest::header::CONTENT_LENGTH.as_str()) {
                req = req.header(key, value);
            }
        }
        req = req.header(reqwest::header::CONTENT_LENGTH, content_len.to_string());
        let resp = req
            .send()
            .await
            .map_err(|e| CoreSdkError::system(format!("http put file failed: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(CoreSdkError::general_error(format!(
                "http put file status not success: {status}"
            )));
        }
        if let Some(on_sent) = on_sent.as_ref() {
            on_sent(content_len);
        }
        let mut out = HashMap::new();
        for (key, value) in resp.headers() {
            if let Ok(text) = value.to_str() {
                out.insert(key.as_str().to_string(), text.to_string());
            }
        }
        Ok(out)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn delete<T>(&self, path: &str, query: Option<&HashMap<String, String>>) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::DELETE,
            RequestTarget::path(path),
            query,
            None::<&()>,
        )
        .await
    }

    /// DELETE 带额外请求头（如 `Idempotency-Key`）。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn delete_with_headers<T>(
        &self,
        path: &str,
        query: Option<&HashMap<String, String>>,
        headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request_with_headers(
            reqwest::Method::DELETE,
            RequestTarget::path(path),
            query,
            None::<&()>,
            headers,
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn delete_full_url<T>(
        &self,
        url: &str,
        query: Option<&HashMap<String, String>>,
    ) -> Result<T>
    where
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::DELETE,
            RequestTarget::url(url),
            query,
            None::<&()>,
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn delete_with_body<B, T>(&self, path: &str, body: &B) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request(
            reqwest::Method::DELETE,
            RequestTarget::path(path),
            None,
            Some(body),
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub async fn delete_with_body_headers<B, T>(
        &self,
        path: &str,
        body: &B,
        headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request_with_headers(
            reqwest::Method::DELETE,
            RequestTarget::path(path),
            None,
            Some(body),
            headers,
        )
        .await
    }

    /// GET 任意 http(s) URL，返回原始字节（不附加鉴权头，适用于 S3/RustFS 等预签名直链）。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn get_bytes_direct_url(&self, url: &str) -> Result<Vec<u8>> {
        let resp = self
            .client_for_url(url)?
            .get(url)
            .send()
            .await
            .map_err(|e| CoreSdkError::system(format!("http get bytes failed: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(CoreSdkError::general_error(format!(
                "http get bytes status not success: {status}"
            )));
        }
        resp.bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| CoreSdkError::system(format!("http read body failed: {e}")))
    }

    /// GET 任意 http(s) URL，返回成功响应体流（不附加鉴权头，适用于预签名直链）；调用方负责消费 `bytes_stream`。
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn get_response_direct_url(
        &self,
        url: &str,
        retryable_status: bool,
    ) -> Result<reqwest::Response> {
        use crate::infrastructure::transport::http::router::{HttpFailure, classify_status};

        let resp = self
            .client_for_url(url)?
            .get(url)
            .send()
            .await
            .map_err(|e| CoreSdkError::system(format!("http get stream failed: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            let failure = retryable_status
                .then_some(status)
                .and_then(|status| classify_status(status.as_u16(), None, None));
            let code = match failure {
                Some(HttpFailure::BadGateway) => ErrorCode::ServiceUnavailable,
                Some(HttpFailure::Overloaded { .. }) => ErrorCode::Overloaded,
                _ => ErrorCode::GeneralError,
            };
            return Err(CoreSdkError::localized(
                code,
                format!("http get stream status not success: {status}"),
            ));
        }
        Ok(resp)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) async fn request<B, T>(
        &self,
        method: reqwest::Method,
        target: RequestTarget,
        query: Option<&HashMap<String, String>>,
        body: Option<&B>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        self.request_with_headers(method, target, query, body, &HashMap::new())
            .await
    }

    /// 请求循环：按服务取接入点、发请求、按 §3.9 决定是否重试（每个请求最多一次；401 续期另算一次），
    /// 结果回写健康簿。
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) async fn request_with_headers<B, T>(
        &self,
        method: reqwest::Method,
        target: RequestTarget,
        query: Option<&HashMap<String, String>>,
        body: Option<&B>,
        headers: &HashMap<String, String>,
    ) -> Result<T>
    where
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        use crate::infrastructure::transport::http::router::{
            HttpFailure, HttpRetry, has_idempotency_key, method_safety, network_uncertain,
            retry_decision,
        };
        let core_epoch = self.core_request_epoch().await;
        self.validate_credential_headers(headers)?;
        self.ensure_tls_ready()?;
        let safety = method_safety(method.as_str(), has_idempotency_key(headers));
        let mut excluded: Vec<u32> = Vec::new();
        let mut pinned: Option<u32> = None;
        let mut retried = false;
        let mut renewed = false;
        loop {
            let resolved = self.resolve(&target, &excluded, pinned).await?;
            let context_headers = self.context_headers(core_epoch).await?;
            let sent = self.core_bearer_in_headers(&context_headers, headers);

            self.ensure_request_scope(core_epoch).await?;
            let sent_result = self
                .send_native(
                    method.clone(),
                    &resolved,
                    query,
                    body,
                    &context_headers,
                    headers,
                )
                .await;
            self.ensure_request_scope(core_epoch).await?;
            let (failure, error) = match sent_result {
                // 接入点的钉扎本身无效：这个接入点建不起受信连接，按 TLS 失败换下一个。
                Err(error) => (HttpFailure::Tls, error),
                Ok(Ok(resp)) if resp.status().is_success() => {
                    let result = resp
                        .json()
                        .await
                        .map_err(|e| CoreSdkError::system(format!("parse http json failed: {e}")));
                    self.ensure_request_scope(core_epoch).await?;
                    return result;
                }
                Ok(Ok(resp)) => {
                    let status = resp.status().as_u16();
                    let retry_after = resp
                        .headers()
                        .get(reqwest::header::RETRY_AFTER)
                        .and_then(|value| value.to_str().ok())
                        .map(str::to_owned);
                    let text = resp.text().await.unwrap_or_default();
                    self.ensure_request_scope(core_epoch).await?;
                    let error = http_error_from_response_status(status, &text);
                    if !renewed
                        && self
                            .renew_after_core_expiry(&error, sent.as_deref(), core_epoch)
                            .await
                    {
                        renewed = true;
                        continue;
                    }
                    classify_rejected_response(status, retry_after.as_deref(), error)?
                }
                Ok(Err(error)) => classify_send_error(error),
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
                    flare_im_transport::platform::async_time::sleep(Duration::from_millis(
                        delay_ms,
                    ))
                    .await;
                }
                HttpRetry::AfterBackoff { delay_ms } => {
                    flare_im_transport::platform::async_time::sleep(Duration::from_millis(
                        delay_ms,
                    ))
                    .await;
                }
                HttpRetry::Uncertain => {
                    return Err(network_uncertain(method.as_str(), &resolved.url));
                }
                HttpRetry::GiveUp => return Err(error),
            }
        }
    }

    /// 外层错误：这个接入点的钉扎无效，没有发请求；内层是 reqwest 的发送结果。
    #[cfg(not(target_arch = "wasm32"))]
    async fn send_native<B>(
        &self,
        method: reqwest::Method,
        resolved: &ResolvedRequest,
        query: Option<&HashMap<String, String>>,
        body: Option<&B>,
        context_headers: &HashMap<String, String>,
        headers: &HashMap<String, String>,
    ) -> Result<std::result::Result<reqwest::Response, reqwest::Error>>
    where
        B: serde::Serialize + ?Sized,
    {
        let client = self.client_for(&[])?;
        let mut req = client.request(method, &resolved.url);
        for (key, value) in context_headers {
            req = req.header(key, value);
        }
        if let Some(q) = query {
            req = req.query(q);
        }
        for (key, value) in headers {
            req = req.header(key, value);
        }
        if let Some(b) = body {
            req = req.json(b);
        }
        let request = match req.build() {
            Ok(request) => request,
            Err(error) => return Ok(Err(error)),
        };
        let first = client.execute(request).await;
        Ok(first)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn classify_rejected_response(
    status: u16,
    retry_after: Option<&str>,
    error: CoreSdkError,
) -> Result<(
    crate::infrastructure::transport::http::router::HttpFailure,
    CoreSdkError,
)> {
    use crate::infrastructure::transport::http::router::{HttpFailure, classify_status};
    let machine_reason = error
        .as_localized()
        .and_then(|error| error.params)
        .and_then(|params| params.get("machineReason").cloned());
    match classify_status(status, retry_after, machine_reason.as_deref()) {
        Some(failure @ HttpFailure::Overloaded { retry_after_ms }) => Ok((
            failure,
            crate::infrastructure::transport::http::router::overloaded_error(error, retry_after_ms),
        )),
        Some(failure) => Ok((failure, error)),
        None => Err(error),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn classify_send_error(
    error: reqwest::Error,
) -> (
    crate::infrastructure::transport::http::router::HttpFailure,
    CoreSdkError,
) {
    use crate::infrastructure::transport::http::router::HttpFailure;
    // 证书或钉扎不符同样发生在连接阶段，单独认出来，健康簿记作 TLS 失败。
    let failure = if crate::infrastructure::transport::http::router::is_tls_failure(&error) {
        HttpFailure::Tls
    } else if error.is_connect()
        && crate::infrastructure::transport::http::router::is_local_network_failure(&error)
    {
        HttpFailure::NoNetworkRoute
    } else if error.is_connect() {
        HttpFailure::ConnectPhase
    } else {
        HttpFailure::Uncertain
    };
    (failure, send_failure(error))
}
