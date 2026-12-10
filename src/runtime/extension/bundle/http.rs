use super::*;
use flare_im_plugin_sdk_protocol::bridge::{
    PluginBatchItem, PluginBatchParams, PluginBatchResult, PluginHttpError, PluginHttpParams,
    PluginHttpResult,
};
use flare_im_plugin_sdk_protocol::manifest::{HttpBinding, HttpMethod, PluginErrorDeclaration};

const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

pub(crate) struct HttpCall<'a> {
    pub context: &'a SessionContext,
    pub route: HttpBinding,
    pub errors: Arc<[PluginErrorDeclaration]>,
    pub locale: String,
    pub closed: tokio::sync::watch::Receiver<()>,
}

impl BundleBridge {
    pub(super) async fn http(
        &self,
        host: &dyn BundleHost,
        context: &SessionContext,
        session_id: &str,
        params: PluginHttpParams,
        command_id: Option<String>,
    ) -> std::result::Result<PluginHttpResult, PluginHttpError> {
        let sessions = &self.plugin_host.bundles.sessions;
        let resolved = sessions
            .with(session_id, |session| {
                let locale = &session.hello().locale;
                let (operation, route) = session
                    .grant
                    .resolve_http(&params)
                    .map_err(|code| http_error(code, locale))?;
                let mut input = params
                    .input_for(route)
                    .map_err(|code| http_error(code, locale))?;
                if !params.method.is_query() {
                    let command_id = command_id
                        .ok_or_else(|| http_error(BridgeErrorCode::InvalidParams, locale))?;
                    if input.contains_key("commandId") || input.contains_key("idempotencyKey") {
                        return Err(http_error(BridgeErrorCode::InvalidParams, locale));
                    }
                    input.insert("commandId".into(), Value::String(command_id));
                    if let Some(key) = &params.idempotency_key {
                        input.insert("idempotencyKey".into(), Value::String(key.clone()));
                    }
                }
                if serde_json::to_vec(&input).map_or(true, |bytes| bytes.len() > route.body_limit())
                {
                    return Err(http_error(BridgeErrorCode::PayloadTooLarge, locale));
                }
                Ok((
                    operation.to_owned(),
                    route.clone(),
                    input,
                    session.errors.clone(),
                    locale.clone(),
                    session.closed(),
                ))
            })
            .ok_or_else(|| http_error(BridgeErrorCode::Revoked, ""))?;
        let (operation, route, input, errors, locale, closed) = resolved?;
        let call = HttpCall {
            context,
            route,
            errors,
            locale,
            closed,
        };
        let body = host.http(&call, &operation, Value::Object(input)).await?;
        let body = if params.method == HttpMethod::Head {
            Value::Null
        } else {
            body
        };
        if serde_json::to_vec(&body).map_or(true, |bytes| bytes.len() > MAX_RESPONSE_BYTES) {
            return Err(http_error(BridgeErrorCode::PayloadTooLarge, &call.locale));
        }
        Ok(PluginHttpResult { status: 200, body })
    }

    pub(super) async fn batch(
        &self,
        host: &dyn BundleHost,
        context: &SessionContext,
        session_id: &str,
        params: PluginBatchParams,
    ) -> PluginBatchResult {
        let results =
            futures::future::join_all(params.requests.into_iter().map(|request| async move {
                match self
                    .http(host, context, session_id, request.into(), None)
                    .await
                {
                    Ok(result) => PluginBatchItem::Success { result },
                    Err(error) => PluginBatchItem::Failure { error },
                }
            }))
            .await;
        PluginBatchResult { results }
    }
}

use crate::extension::capability::bundle::broker::http_error;
