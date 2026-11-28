//! A named HTTP service route: where a namespace's requests go and which credential they carry.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{CoreSdkError, ErrorCode, Result};

/// The credential a route attaches to its requests.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum RouteCredential {
    /// The session bearer installed for this namespace; only sent to trusted origins.
    Session,
    /// An audience-bound short-lived token from the route's token provider.
    Delegated,
    /// A token the host's token provider supplies.
    Host,
    /// No SDK credential or identity header.
    #[default]
    None,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServiceRoute {
    /// Base URL. Absent: the namespace's address in `endpoints.serviceBaseUrls`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default)]
    pub credential: RouteCredential,
    /// Required for `session`: the host explicitly trusts this route's origin with the session bearer.
    #[serde(default)]
    pub trust_session: bool,
    /// SPKI SHA-256 pins, in the form endpoint pins use, checked on top of the trust roots.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<String>,
    /// Default request headers; caller headers override them except injected credentials.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Lets full URLs and redirects reach loopback / private / link-local hosts through this route.
    #[serde(default)]
    pub allow_private_network: bool,
}

impl ServiceRoute {
    pub(crate) fn validate(mut self, namespace: &str, allow_cleartext: bool) -> Result<Self> {
        if !crate::domain::config::is_route_id(namespace) {
            return Err(config_error(format!("invalid route id: {namespace}")));
        }
        if self.credential == RouteCredential::Session && !self.trust_session {
            return Err(config_error(format!(
                "route {namespace}: the session credential needs trustSession"
            )));
        }
        if self.trust_session && self.credential != RouteCredential::Session {
            return Err(config_error(format!(
                "route {namespace}: trustSession only applies to the session credential"
            )));
        }
        if let Some(base) = self.base_url.take() {
            let schemes: &[_] = if allow_cleartext {
                &["https", "http"]
            } else {
                &["https"]
            };
            self.base_url = Some(crate::domain::config::model::endpoints::endpoint(
                &format!("routes.{namespace}.baseUrl"),
                &base,
                schemes,
            )?);
        }
        self.pins = self
            .pins
            .into_iter()
            .map(|pin| pin.trim().to_owned())
            .filter(|pin| !pin.is_empty())
            .collect();
        Ok(self)
    }
}

fn config_error(reason: String) -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::ConfigurationError, reason)
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/config/service_route/tests.rs"]
mod tests;
