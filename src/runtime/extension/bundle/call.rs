use super::*;

struct RunningRequest<'a> {
    sessions: &'a bundle::broker::BundleSessions,
    id: &'a str,
    session_id: &'a str,
    transferred: bool,
}

impl Drop for RunningRequest<'_> {
    fn drop(&mut self) {
        if !self.transferred {
            self.sessions
                .with(self.session_id, |session| session.finish(self.id));
        }
    }
}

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
        let (id, request, command_id) = match admission {
            Admission::Answer(envelope) => {
                self.recover_flows(&call.session_id).await;
                return Ok(answered(&envelope));
            }
            Admission::Run {
                id,
                request,
                command_id,
            } => (id, request, command_id),
        };
        let mut running = RunningRequest {
            sessions,
            id: &id,
            session_id: &call.session_id,
            transferred: false,
        };
        let Some((context, hello)) =
            sessions.with(&call.session_id, |s| (s.context.clone(), s.hello().clone()))
        else {
            return Ok(answered(&bundle::broker::failure(
                Some(id.clone()),
                BridgeErrorCode::Revoked,
            )));
        };
        let outcome = match request {
            BridgeRequest::PluginHttp(params) => Outcome::Http(
                self.http(host, &context, &call.session_id, params, command_id)
                    .await
                    .map(|result| json!(result))
                    .map_err(BridgeFailure::from),
            ),
            BridgeRequest::PluginBatch(params) => Outcome::Http(Ok(json!(
                self.batch(host, &context, &call.session_id, params).await
            ))),
            request => {
                self.run_bridge_request(
                    host,
                    &context,
                    &call.session_id,
                    &hello,
                    request,
                    call.user_gesture,
                )
                .await
            }
        };
        let result = match outcome {
            Outcome::Host { method, params } => {
                let handed = sessions
                    .with(&call.session_id, |s| s.hand_to_host(&id, method))
                    .unwrap_or(false);
                if !handed {
                    return Ok(answered(&bundle::broker::failure(
                        Some(id.clone()),
                        BridgeErrorCode::RateLimited,
                    )));
                }
                running.transferred = true;
                return Ok(json!({"host": {"id": id, "method": method.name(), "params": params}}));
            }
            Outcome::Done(result) => result.map_err(BridgeFailure::from),
            Outcome::Http(result) => result,
        };
        let live = sessions
            .with(&call.session_id, |s| s.revoked().is_none())
            .unwrap_or(false);
        drop(running);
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
        // The host's record of a recent touch is independent of the bundle.
        if !user_gesture
            && matches!(
                request,
                BridgeRequest::ClipboardWrite(_)
                    | BridgeRequest::HostCapability(_)
                    | BridgeRequest::SealedRun(_)
            )
        {
            return fixed(BridgeErrorCode::GestureRequired);
        }
        match request {
            BridgeRequest::PluginHttp(_) | BridgeRequest::PluginBatch(_) => {
                fixed(BridgeErrorCode::Internal)
            }
            BridgeRequest::UiNavigate(params) => {
                Box::pin(self.navigate(host, context, session_id, params))
            }
            BridgeRequest::UiClose(params) => now(to_host(BridgeMethod::UiClose, &params)),
            BridgeRequest::UiSetTitle(params) => now(to_host(BridgeMethod::UiSetTitle, &params)),
            BridgeRequest::UiToast(params) => now(to_host(BridgeMethod::UiToast, &params)),
            BridgeRequest::UiConfirm(params) => now(to_host(BridgeMethod::UiConfirm, &params)),
            BridgeRequest::UiResize(params) => now(to_host(BridgeMethod::UiResize, &params)),
            BridgeRequest::UiOpenExternal(params) => {
                now(to_host(BridgeMethod::UiOpenExternal, &params))
            }
            BridgeRequest::ClipboardWrite(params) => {
                now(to_host(BridgeMethod::ClipboardWrite, &params))
            }
            BridgeRequest::UiSaveState(params) => {
                self.plugin_host
                    .bundles
                    .sessions
                    .save_state(context, params.state);
                now(Outcome::Done(Ok(json!({}))))
            }
            BridgeRequest::HostCapability(params) => Box::pin(async move {
                Outcome::Done(
                    self.bundle_capability(host, context, session_id, hello, params)
                        .await,
                )
            }),
            BridgeRequest::SealedRun(params) => Box::pin(async move {
                Outcome::Done(self.sealed(host, context, session_id, hello, params).await)
            }),
            BridgeRequest::UiViewProtected(params) => {
                if !hello.methods.contains(&BridgeMethod::UiViewProtected) {
                    return fixed(BridgeErrorCode::Unavailable);
                }
                Box::pin(async move {
                    Outcome::Done(host.view_protected(context, session_id, params).await)
                })
            }
            BridgeRequest::FlowStart(params) => Box::pin(async move {
                Outcome::Done(
                    self.start_flow(host, context, session_id, hello, params)
                        .await,
                )
            }),
            BridgeRequest::FlowComplete(params) => now(Outcome::Done(self.complete_flow(
                context,
                session_id,
                params.output,
            ))),
            BridgeRequest::PeopleResolve(params) => Box::pin(async move {
                Outcome::Done(self.bundle_people(context, &params.user_ids).await)
            }),
            BridgeRequest::MediaRead(params) => Box::pin(async move {
                Outcome::Done(
                    self.bundle_media_read(host, context, session_id, &params.file_id)
                        .await,
                )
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

    async fn navigate(
        &self,
        host: &dyn BundleHost,
        context: &SessionContext,
        session_id: &str,
        mut params: flare_im_plugin_sdk_protocol::bridge::UiNavigateParams,
    ) -> Outcome {
        let Some(page) = params.page.as_deref() else {
            return to_host(BridgeMethod::UiNavigate, &params);
        };
        let target = self
            .plugin_host
            .bundles
            .sessions
            .with(session_id, |session| {
                session
                    .grant
                    .resolve_navigation_plugin_id(params.plugin_id.as_deref())
                    .map(str::to_owned)
            })
            .flatten();
        if let Some(target) = target {
            let page = if params
                .plugin_id
                .as_deref()
                .is_some_and(|id| id.starts_with('@'))
            {
                format!("{target}.{page}")
            } else {
                page.to_owned()
            };
            if self
                .offers_page(host, context, params.plugin_id.as_deref(), &target, &page)
                .await
            {
                params.plugin_id = Some(target);
                params.page = Some(page);
                return to_host(BridgeMethod::UiNavigate, &params);
            }
        }
        Outcome::Done(Err(BridgeError::new(BridgeErrorCode::NotFound)))
    }

    async fn sealed(
        &self,
        host: &dyn BundleHost,
        context: &SessionContext,
        session_id: &str,
        hello: &HelloResult,
        params: flare_im_plugin_sdk_protocol::bridge::SealedRunParams,
    ) -> std::result::Result<Value, BridgeError> {
        let sealed = self
            .plugin_host
            .bundles
            .sessions
            .with(session_id, |session| {
                session
                    .grant
                    .sealed_operations
                    .get(&params.operation)
                    .cloned()
            })
            .flatten()
            .ok_or_else(|| BridgeError::new(BridgeErrorCode::PermissionDenied))?;
        if !hello.sealed_kinds.contains(&sealed.kind) {
            return Err(BridgeError::new(BridgeErrorCode::Unavailable));
        }
        host.sealed_command(context, session_id, params, sealed, &hello.locale)
            .await
    }

    pub(super) async fn bundle_capability(
        &self,
        host: &dyn BundleHost,
        context: &SessionContext,
        session_id: &str,
        hello: &HelloResult,
        params: flare_im_plugin_sdk_protocol::bridge::HostCapabilityParams,
    ) -> std::result::Result<Value, BridgeError> {
        if let Some(params) = params.reauthenticate() {
            return host.reauthenticate(context, session_id, params).await;
        }
        let name = params.name;
        if super::page_capability(name) {
            if hello.presentation != BridgePresentation::Page {
                return Err(BridgeError::new(BridgeErrorCode::PermissionDenied));
            }
            let params = params
                .upload()
                .ok_or_else(|| BridgeError::new(BridgeErrorCode::InvalidParams))?;
            return host.upload_slot(context, session_id, name, params).await;
        }
        let params = params.params;
        let platform = host.plugin_client().descriptor.platform;
        let mut request = json!({
            "pluginId": context.plugin_id,
            "capability": name,
            "platform": platform,
            "userGesture": true,
        });
        match name {
            NativeCapability::LocationOnce => {
                if let Some(params) = params {
                    request["params"] = params;
                }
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
        session_id: &str,
        file_id: &str,
    ) -> std::result::Result<Value, BridgeError> {
        use base64::Engine as _;
        if !self.plugin_host.uploads.owns_readable(context, file_id) {
            return Err(BridgeError::new(BridgeErrorCode::NotFound));
        }
        let (bytes, stored_type) =
            if let Some(slot) = self.plugin_host.uploads.readable_slot(context, file_id) {
                let (bytes, content_type) = host
                    .slot_media_bytes(context, session_id, file_id, &slot)
                    .await
                    .map_err(|error| {
                        if error.code() == Some(ErrorCode::ResourceExhausted) {
                            BridgeError::new(BridgeErrorCode::PayloadTooLarge)
                        } else {
                            bundle::broker::bridge_error_of(&error)
                        }
                    })?;
                (bytes, Some(content_type))
            } else {
                let MediaBytes::Read(bytes, stored_type) = host
                    .media_bytes(file_id)
                    .await
                    .ok_or_else(|| BridgeError::new(BridgeErrorCode::Unavailable))?
                    .map_err(|e| bundle::broker::bridge_error_of(&e))?
                else {
                    return Err(BridgeError::new(BridgeErrorCode::PayloadTooLarge));
                };
                (bytes, stored_type)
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
        requested: Option<&str>,
        target: &str,
        page: &str,
    ) -> bool {
        let Ok(catalog) = host.catalog().await else {
            return false;
        };
        if requested.is_some_and(|id| id != context.plugin_id)
            && !catalog.plugins.iter().any(|plugin| {
                plugin.plugin_id == context.plugin_id
                    && requested.is_some_and(|id| {
                        plugin.navigation_targets.contains(id)
                            && id.strip_prefix('@').map_or(id == target, |alias| {
                                plugin
                                    .dependency_aliases
                                    .get(alias)
                                    .is_some_and(|id| id == target)
                            })
                    })
            })
        {
            return false;
        }
        catalog
            .page(
                target,
                page,
                &flare_im_plugin_sdk_protocol::ui::UiRenderContext {
                    app: &context.app_id,
                    platform: host.plugin_client().descriptor.platform,
                    kind: flare_im_plugin_sdk_protocol::manifest::UiContributionKind::Page,
                    locale: "",
                    viewer: &context.viewer,
                    now_ms: crate::extension::capability::ui_page::now_ms(),
                },
            )
            .is_ok()
    }
}
