//! Request a development access token from the configured Core API Gateway.

use std::{env, path::Path, time::Duration};

use flare_im_core_engine::{CoreSdkError, ErrorCode, Result};
use serde::Deserialize;

const CREDENTIALS_ENV: &str = "FLARE_CORE_APPLICATION_TOKEN_EXCHANGE_CREDENTIALS";

#[derive(Deserialize)]
struct TokenResponse {
    code: i32,
    data: Option<TokenData>,
}

#[derive(Deserialize)]
struct TokenData {
    token: String,
}

pub async fn exchange(app_id: &str, user_id: &str, device_id: Option<&str>) -> Result<String> {
    let base = env::var("FLARE_SMOKE_HTTP_URL")
        .or_else(|_| env::var("LIVE_SMOKE_CORE_API"))
        .unwrap_or_else(|_| "http://127.0.0.1:50050".into());
    let url = url::Url::parse(&format!(
        "{}/api/v1/auth/tokens",
        base.trim_end_matches('/')
    ))
    .map_err(|_| configuration_error("invalid Core API URL"))?;
    let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if (!matches!(url.scheme(), "https") && !(url.scheme() == "http" && loopback))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(configuration_error("use an HTTPS or loopback Core API URL"));
    }

    let secret = exchange_secret(app_id)?;
    let response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| configuration_error("cannot initialize Core token exchange client"))?
        .post(url)
        .json(&serde_json::json!({
            "app_id": app_id,
            "user_id": user_id,
            "device_id": device_id.unwrap_or_default(),
            "app_secret": secret,
        }))
        .send()
        .await
        .map_err(|_| configuration_error("Core token exchange request failed"))?;
    if !response.status().is_success() {
        return Err(configuration_error(format!(
            "Core token exchange returned HTTP {}",
            response.status()
        )));
    }
    let body = response
        .json::<TokenResponse>()
        .await
        .map_err(|_| configuration_error("invalid Core token exchange response"))?;
    body.data
        .filter(|data| body.code == 0 && !data.token.is_empty())
        .map(|data| data.token)
        .ok_or_else(|| configuration_error("Core token exchange returned no access token"))
}

fn exchange_secret(app_id: &str) -> Result<String> {
    let secret = match env::var(CREDENTIALS_ENV) {
        Ok(credentials) => credentials
            .split(',')
            .filter_map(|entry| entry.trim().split_once(':'))
            .find_map(|(app, secret)| (app.trim() == app_id).then(|| secret.trim().to_owned())),
        // The isolated live stack (`scripts/live_stack.py env`) keeps its fixture application's
        // exchange credential in its run directory.
        Err(env::VarError::NotPresent)
            if env::var("LIVE_SMOKE_APP").is_ok_and(|app| app == app_id) =>
        {
            env::var("LIVE_SMOKE_DIR").ok().and_then(|dir| {
                std::fs::read_to_string(Path::new(&dir).join("secrets/core-token-exchange"))
                    .ok()
                    .map(|s| s.trim().to_owned())
            })
        }
        Err(env::VarError::NotPresent) if app_id == "0" => {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../flare-im-core-server/logs/.dev-application-tokens/exchange");
            std::fs::read_to_string(path)
                .ok()
                .map(|s| s.trim().to_owned())
        }
        Err(_) => None,
    };
    secret.filter(|secret| !secret.is_empty()).ok_or_else(|| configuration_error(format!(
        "missing Core application exchange credential for {app_id}; set {CREDENTIALS_ENV}, eval \"$(python3 scripts/live_stack.py env)\", or start the local Core stack for app 0"
    )))
}

fn configuration_error(message: impl Into<String>) -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::ConfigurationError, message)
}
