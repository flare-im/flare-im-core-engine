use super::*;

impl HttpClient {
    /// One owner-scoped attempt for a body holding transient credentials.
    /// Transport failures and unrecognized replies leave the outcome unknown.
    pub(crate) async fn post_sensitive_json<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: zeroize::Zeroizing<Vec<u8>>,
    ) -> Result<T> {
        let epoch = self.core_request_epoch().await;
        let resolved = self.resolve(&RequestTarget::path(path), &[], None).await?;
        let headers = self.context_headers(epoch).await?;
        self.ensure_request_scope(epoch).await?;
        let failed = || CoreSdkError::system("sensitive HTTP request outcome unknown");

        #[cfg(not(target_arch = "wasm32"))]
        let bytes = {
            let mut request = self
                .private_client_for_url(&resolved.url)?
                .post(&resolved.url);
            for (name, value) in headers {
                request = request.header(name, value);
            }
            let len = body.len();
            let stream = futures::stream::once(async move {
                Ok::<_, std::io::Error>(bytes::Bytes::from_owner(body))
            });
            let response = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header(reqwest::header::CONTENT_LENGTH, len)
                .body(reqwest::Body::wrap_stream(stream))
                .send()
                .await
                .map_err(|_| failed())?;
            if !response.status().is_success() {
                return Err(failed());
            }
            response.bytes().await.map_err(|_| failed())?
        };
        #[cfg(target_arch = "wasm32")]
        let bytes = crate::infrastructure::transport::http::http_client_wasm::post_sensitive_json(
            self.local_tasks,
            resolved.url,
            body,
            headers,
        )
        .await
        .map_err(|_| failed())?;

        self.ensure_request_scope(epoch).await?;
        crate::domain::content::policy::json::from_slice(&bytes).map_err(|_| failed())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn private_client_for_url(&self, _url: &str) -> Result<reqwest::Client> {
        self.ensure_tls_ready()?;
        let pins = Vec::new();
        let mut cache = self
            .private_clients
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !cache.contains_key(&pins) && cache.len() >= MAX_PINNED_CLIENTS {
            cache.clear();
        }
        cache
            .entry(pins)
            .or_insert_with_key(|pins| {
                let tls = self.tls.clone().with_spki_sha256_pins(pins.clone());
                let (builder, tls_error) = Self::reqwest_builder(Some(&tls));
                if tls_error.is_some() {
                    Err("private HTTP TLS configuration unavailable".to_owned())
                } else {
                    builder
                        .redirect(reqwest::redirect::Policy::none())
                        .referer(false)
                        .build()
                        .map_err(|_| "private HTTP client unavailable".to_owned())
                }
            })
            .clone()
            .map_err(|_| {
                CoreSdkError::localized(
                    crate::error::ErrorCode::ConfigurationError,
                    "private HTTP transport unavailable",
                )
            })
    }

    /// Bounded raw PUT for object-bound private transfer URLs. Never forwards
    /// request identity, cookies or a redirect, and never logs the signed URL
    /// or response body. Uses the normal TLS roots/pins and request timeout.
    pub async fn put_private_bytes_full_url(
        &self,
        url: &str,
        data: &[u8],
        content_type: &str,
        max_bytes: usize,
    ) -> Result<()> {
        self.put_private_bytes_full_url_with_headers(
            url,
            data,
            content_type,
            &HashMap::new(),
            max_bytes,
        )
        .await
    }

    /// [`Self::put_private_bytes_full_url`] with caller-supplied, non-identity
    /// headers (e.g. the app build headers a gateway's version gate reads). They
    /// pass the same checks as a private read's headers: no session, cookie,
    /// app or forwarding header is accepted.
    pub async fn put_private_bytes_full_url_with_headers(
        &self,
        url: &str,
        data: &[u8],
        content_type: &str,
        explicit_headers: &HashMap<String, String>,
        max_bytes: usize,
    ) -> Result<()> {
        if !explicit_headers.is_empty() {
            crate::infrastructure::transport::http::private_download::validate(
                url,
                explicit_headers,
                max_bytes,
            )
            .map_err(|_| {
                CoreSdkError::localized(
                    crate::error::ErrorCode::InvalidParameter,
                    "invalid private upload input",
                )
            })?;
        }
        // 带 userinfo 的地址在解析时就被拒绝。
        let target = flare_im_core_protocol::access::ParsedUrl::parse(url).map_err(|_| {
            CoreSdkError::localized(
                crate::error::ErrorCode::InvalidParameter,
                "invalid private upload URL",
            )
        })?;
        if !matches!(target.scheme(), "http" | "https")
            || target.fragment().is_some()
            || max_bytes == 0
            || data.len() > max_bytes
            || content_type.is_empty()
            || content_type.len() > 256
            || content_type.chars().any(char::is_control)
        {
            return Err(CoreSdkError::localized(
                crate::error::ErrorCode::InvalidParameter,
                "invalid private upload input",
            ));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut request = self
                .private_client_for_url(url)?
                .put(url)
                .header(reqwest::header::CONTENT_TYPE, content_type);
            for (name, value) in explicit_headers {
                request = request.header(name.as_str(), value.as_str());
            }
            let response = request.body(data.to_vec()).send().await.map_err(|error| {
                CoreSdkError::localized(
                    if error.is_timeout() {
                        crate::error::ErrorCode::OperationTimeout
                    } else {
                        crate::error::ErrorCode::ServiceUnavailable
                    },
                    "private upload transport failed",
                )
            })?;
            if !response.status().is_success() {
                return Err(CoreSdkError::localized(
                    crate::error::ErrorCode::ServiceUnavailable,
                    "private upload rejected",
                ));
            }
            Ok(())
        }
        #[cfg(target_arch = "wasm32")]
        {
            wasm_http::put_private_bytes(
                self.local_tasks,
                url.to_owned(),
                data.to_vec(),
                content_type.to_owned(),
                explicit_headers.clone(),
            )
            .await
        }
    }

    /// An object-capability read with only caller-supplied, non-identity headers.
    /// Never merges the current session, follows a redirect, caches private bytes
    /// or includes a URL, credential, response header or body in diagnostics.
    /// `max_bytes` bounds the streamed body (up to 64 MiB); the whole transfer uses
    /// the normal request deadline. Only a final HTTP403 is PermissionDenied.
    pub async fn get_private_bytes_full_url(
        &self,
        url: &str,
        explicit_headers: &HashMap<String, String>,
        max_bytes: usize,
    ) -> Result<(Vec<u8>, String)> {
        use crate::infrastructure::transport::http::private_download as private;
        private::validate(url, explicit_headers, max_bytes)?;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut request = self
                .private_client_for_url(url)
                .map_err(|_| private::configuration())?
                .get(url)
                .header(reqwest::header::CACHE_CONTROL, "no-store")
                .header(reqwest::header::PRAGMA, "no-cache");
            for (key, value) in explicit_headers {
                request = request.header(key, value);
            }
            let mut response = request
                .send()
                .await
                .map_err(|error| private::transport(error.is_timeout()))?;
            if !response.status().is_success() {
                return Err(private::rejected(response.status().as_u16()));
            }
            if response
                .content_length()
                .is_some_and(|size| size > max_bytes as u64)
            {
                return Err(private::too_large());
            }
            let content_type = private::content_type(
                response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .ok_or_else(private::response)?,
            )?;
            let mut bytes = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|error| private::transport(error.is_timeout()))?
            {
                private::append(&mut bytes, &chunk, max_bytes)?;
            }
            Ok((bytes, content_type))
        }
        #[cfg(target_arch = "wasm32")]
        {
            wasm_http::get_private_bytes(
                self.local_tasks,
                url.to_owned(),
                explicit_headers.clone(),
                max_bytes,
            )
            .await
        }
    }
}
