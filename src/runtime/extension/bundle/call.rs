use super::*;

impl BundleBridge {
    pub(crate) async fn bridge(&self, host: &dyn BundleHost, request: Value) -> Result<Value> {
        let call = BridgeCall::read(request).ok_or_else(invalid)?;
        let host_bridge = host
            .plugin_client()
            .descriptor
            .bundle
            .map_or(BRIDGE_VERSION, |runtime| runtime.bridge.min(BRIDGE_VERSION));
        let now = chrono::Utc::now().timestamp_millis();
        let sessions = &self.plugin_host.bundles.sessions;
        let Some(admission) = sessions.with(&call.session_id, |session| {
            session.admit(call.envelope.as_bytes(), host_bridge, now)
        }) else {
            // The page outlived its session (closed, revoked, signed out).
            let id = serde_json::from_slice::<Value>(call.envelope.as_bytes())
                .ok()
                .and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_owned));
            return Ok(answered(&bundle::broker::failure(
                id,
                BridgeErrorCode::Revoked,
            )));
        };
        let (id, request) = match admission {
            Admission::Answer(envelope) => return Ok(answered(&envelope)),
            Admission::Run { id, request } => (id, request),
        };
        let Some((context, hello)) =
            sessions.with(&call.session_id, |s| (s.context.clone(), s.hello().clone()))
        else {
            return Ok(answered(&bundle::broker::failure(
                Some(id),
                BridgeErrorCode::Revoked,
            )));
        };
        let outcome = self
            .run_bridge_request(
                host,
                &context,
                &call.session_id,
                &hello,
                request,
                call.user_gesture,
            )
            .await;
        match outcome {
            Outcome::Host { method, params } => {
                let handed = sessions
                    .with(&call.session_id, |s| s.hand_to_host(&id, method))
                    .unwrap_or(false);
                if !handed {
                    sessions.with(&call.session_id, |s| s.finish(&id));
                    return Ok(answered(&bundle::broker::failure(
                        Some(id),
                        BridgeErrorCode::RateLimited,
                    )));
                }
                Ok(json!({"host": {"id": id, "method": method.name(), "params": params}}))
            }
            Outcome::Done(result) => {
                let live = sessions
                    .with(&call.session_id, |s| {
                        s.finish(&id);
                        s.revoked().is_none()
                    })
                    .unwrap_or(false);
                if !live {
                    return Ok(answered(&bundle::broker::failure(
                        Some(id),
                        BridgeErrorCode::Revoked,
                    )));
                }
                let envelope = match result {
                    Ok(value) => BridgeEnvelope::success(id, value),
                    Err(error) => BridgeEnvelope::failure(Some(id), error),
                };
                Ok(answered(&envelope))
            }
        }
    }

    /// Runs a request that passed the broker's checks. Each kind of request
    /// runs as its own future, so this is a plain dispatch rather than one
    /// state machine holding every call a bundle can make.
    pub(super) fn run_bridge_request<'a>(
        &'a self,
        host: &'a dyn BundleHost,
        context: &'a SessionContext,
        session_id: &'a str,
        hello: &'a HelloResult,
        request: BridgeRequest,
        user_gesture: bool,
    ) -> Running<'a> {
        let now = |outcome: Outcome| -> Running<'a> { Box::pin(std::future::ready(outcome)) };
        let fixed = |code: BridgeErrorCode| now(Outcome::Done(Err(BridgeError::new(code))));
        match request {
            BridgeRequest::PluginQuery(params) => Box::pin(async move {
                Outcome::Done(host.query(context, &params.operation, params.input).await)
            }),
            BridgeRequest::PluginCommand(params) => Box::pin(async move {
                Outcome::Done(
                    host.command(context, &params.operation, params.input, params.command_id)
                        .await,
                )
            }),
            BridgeRequest::UiNavigate(params) => match params.page.clone() {
                Some(page) => Box::pin(async move {
                    if self.offers_page(host, context, &page).await {
                        to_host(BridgeMethod::UiNavigate, &params)
                    } else {
                        Outcome::Done(Err(BridgeError::new(BridgeErrorCode::NotFound)))
                    }
                }),
                None => now(to_host(BridgeMethod::UiNavigate, &params)),
            },
            BridgeRequest::UiClose(params) => now(to_host(BridgeMethod::UiClose, &params)),
            BridgeRequest::UiSetTitle(params) => now(to_host(BridgeMethod::UiSetTitle, &params)),
            BridgeRequest::UiToast(params) => now(to_host(BridgeMethod::UiToast, &params)),
            BridgeRequest::UiConfirm(params) => now(to_host(BridgeMethod::UiConfirm, &params)),
            BridgeRequest::UiResize(params) => now(to_host(BridgeMethod::UiResize, &params)),
            BridgeRequest::UiOpenExternal(params) => {
                now(to_host(BridgeMethod::UiOpenExternal, &params))
            }
            BridgeRequest::ClipboardWrite(params) => {
                // The host's own record of a touch; the bundle cannot claim one.
                if !user_gesture {
                    return fixed(BridgeErrorCode::GestureRequired);
                }
                now(to_host(BridgeMethod::ClipboardWrite, &params))
            }
            BridgeRequest::UiSaveState(params) => {
                self.plugin_host
                    .bundles
                    .sessions
                    .save_state(context, params.state);
                now(Outcome::Done(Ok(json!({}))))
            }
            BridgeRequest::HostCapability(params) => {
                if !user_gesture {
                    return fixed(BridgeErrorCode::GestureRequired);
                }
                Box::pin(async move {
                    Outcome::Done(
                        self.bundle_capability(
                            host,
                            context,
                            session_id,
                            hello,
                            params.name,
                            params.params,
                        )
                        .await,
                    )
                })
            }
            BridgeRequest::PeopleResolve(params) => Box::pin(async move {
                Outcome::Done(self.bundle_people(context, &params.user_ids).await)
            }),
            BridgeRequest::MediaRead(params) => Box::pin(async move {
                Outcome::Done(self.bundle_media_read(host, context, &params.file_id).await)
            }),
            request @ (BridgeRequest::StorageGet(_)
            | BridgeRequest::StorageSet(_)
            | BridgeRequest::StorageRemove(_)
            | BridgeRequest::StorageKeys(_)) => Box::pin(async move {
                let scope = crate::extension::capability::port::PluginBundleStorageScope {
                    app_id: context.app_id.clone(),
                    user_id: context.viewer.clone(),
                    plugin_id: context.plugin_id.clone(),
                };
                Outcome::Done(
                    bundle::storage::run_storage(self.storage.as_ref(), &scope, &request)
                        .await
                        .map_err(BridgeError::new),
                )
            }),
            // Answered by the broker itself.
            BridgeRequest::Hello(_)
            | BridgeRequest::EventsSubscribe(_)
            | BridgeRequest::DiagLog(_) => fixed(BridgeErrorCode::Internal),
        }
    }

    /// `host.capability`: a payment confirmation (the only way to a transient
    /// operation) of an order a `plugin.command` of this plugin returned,
    /// named by `{orderId}`, or a location fix (`{precision}`), through the
    /// capability dispatch with its allowlists and consent. A confirmed
    /// payment answers with the order operation's `data`, a fix with
    /// `{location}`.
    pub(super) async fn bundle_capability(
        &self,
        host: &dyn BundleHost,
        context: &SessionContext,
        session_id: &str,
        hello: &HelloResult,
        name: NativeCapability,
        params: Option<Value>,
    ) -> std::result::Result<Value, BridgeError> {
        let platform = host.plugin_client().descriptor.platform;
        let mut request = json!({
            "pluginId": context.plugin_id,
            "capability": name,
            "platform": platform,
            "userGesture": true,
        });
        match name {
            NativeCapability::PaymentConfirmation => {
                let order_id = params
                    .as_ref()
                    .and_then(|p| p.get("orderId"))
                    .filter(|id| id.is_string())
                    .cloned()
                    .ok_or_else(|| BridgeError::new(BridgeErrorCode::InvalidParams))?;
                request["orderId"] = order_id;
            }
            NativeCapability::LocationOnce => {
                if let Some(params) = params {
                    request["params"] = params;
                }
            }
            NativeCapability::Camera
            | NativeCapability::Microphone
            | NativeCapability::SelectImage
            | NativeCapability::SelectFile => {
                if hello.presentation != BridgePresentation::Page {
                    return Err(BridgeError::new(BridgeErrorCode::Unavailable));
                }
                let mut params = Fields::new(params.unwrap_or(Value::Null), &["into"])
                    .ok_or_else(|| BridgeError::new(BridgeErrorCode::InvalidParams))?;
                let into = params
                    .string("into")
                    .filter(|id| valid_id(id))
                    .ok_or_else(|| BridgeError::new(BridgeErrorCode::InvalidParams))?;
                request["page"] =
                    json!({"pluginId": context.plugin_id, "page": context.contribution_id});
                request["into"] = json!(into);
                request["locale"] = json!(hello.locale);
                request["arguments"] = json!(hello.arguments);
            }
            NativeCapability::ScanCode if params.is_none() => {}
            NativeCapability::ScanCode => {
                return Err(BridgeError::new(BridgeErrorCode::InvalidParams));
            }
            _ => return Err(BridgeError::new(BridgeErrorCode::Unavailable)),
        }
        if let Some(conversation) = &context.conversation_id {
            request["conversationId"] = Value::String(conversation.clone());
        }
        let mut outcome = host
            .capability(request, session_id)
            .await
            .map_err(|e| bundle::broker::bridge_error_of(&e))?;
        match outcome.get("kind").and_then(Value::as_str) {
            Some("operation") => {
                let response = outcome["response"].take();
                if response["success"] != Value::Bool(true) {
                    let code = response["data"]["errorCode"].as_str();
                    return Err(BridgeError::operation_failed(code.filter(|code| {
                        !code.starts_with("PLUGIN_") && !code.starts_with("CAPABILITY_")
                    })));
                }
                Ok(json!({ "data": response["data"] }))
            }
            Some("location") => Ok(json!({ "location": outcome["location"] })),
            Some("input") => Ok(outcome["value"].take()),
            Some("scan") => Ok(json!({"text": outcome["text"], "format": outcome["format"]})),
            Some("denied" | "cancelled") => Err(BridgeError::new(BridgeErrorCode::Cancelled)),
            _ => Err(BridgeError::new(BridgeErrorCode::Unavailable)),
        }
    }

    /// `media.read`: a private file this plugin uploaded for this viewer
    /// through the engine ([`crate::runtime::extension::host::PluginUploads`]; any other
    /// id, a chat file's included, answers `not_found`), read through the
    /// path hosts read image blocks' files with (`resolve_media_access`),
    /// answered as a `data:`
    /// address, the one form a bundle's policy loads on every platform
    /// (`img-src` allows `data:`; the page's own origin and the app's
    /// `blob:` addresses are not the same). The bytes are read by the engine:
    /// the cached copy on native targets, the short-lived address otherwise.
    /// Files over [`MAX_BUNDLE_MEDIA_BYTES`] answer `payload_too_large`.
    pub(super) async fn bundle_media_read(
        &self,
        host: &dyn BundleHost,
        context: &SessionContext,
        file_id: &str,
    ) -> std::result::Result<Value, BridgeError> {
        use base64::Engine as _;
        if !self.plugin_host.uploads.owns(
            &context.app_id,
            &context.viewer,
            &context.plugin_id,
            file_id,
        ) {
            return Err(BridgeError::new(BridgeErrorCode::NotFound));
        }
        let MediaBytes::Read(bytes, stored_type) = host
            .media_bytes(file_id)
            .await
            .ok_or_else(|| BridgeError::new(BridgeErrorCode::Unavailable))?
            .map_err(|e| bundle::broker::bridge_error_of(&e))?
        else {
            return Err(BridgeError::new(BridgeErrorCode::PayloadTooLarge));
        };
        if bytes.is_empty() {
            return Err(BridgeError::new(BridgeErrorCode::NotFound));
        }
        let content_type = sniff_content_type(&bytes)
            .map(str::to_owned)
            .or(stored_type.filter(|t| valid_content_type(t)))
            .unwrap_or_else(|| "application/octet-stream".to_owned());
        let url = format!(
            "data:{content_type};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&bytes)
        );
        serde_json::to_value(flare_im_plugin_sdk_protocol::bridge::MediaReadResult {
            url,
            content_type: Some(content_type),
            size: Some(bytes.len() as u64),
        })
        .map_err(|_| BridgeError::new(BridgeErrorCode::Internal))
    }

    pub(super) async fn offers_page(
        &self,
        host: &dyn BundleHost,
        context: &SessionContext,
        page: &str,
    ) -> bool {
        let Ok(catalog) = host.catalog().await else {
            return false;
        };
        catalog.plugins.iter().any(|plugin| {
            plugin.plugin_id == context.plugin_id
                && plugin.extensions.contributions.iter().any(|c| {
                    c.id == page
                        && c.kind
                            == flare_im_plugin_sdk_protocol::manifest::UiContributionKind::Page
                })
        })
    }
}
