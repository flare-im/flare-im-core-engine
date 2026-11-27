//! Host-selected addresses for one Core deployment.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{CoreSdkError, ErrorCode, Result};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CoreEndpoints {
    /// Core API base URL, including any deployment path prefix.
    pub base_url: String,
    /// Fully qualified WebSocket gateway URL.
    pub websocket_url: String,
    /// Optional native QUIC gateway; WebSocket remains available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quic_url: Option<String>,
    /// Optional media API base. Defaults to the Core API base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_base_url: Option<String>,
    /// HTTP base per service namespace (route id). The namespace names a route only;
    /// its credential policy comes from the route registered for it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub service_base_urls: BTreeMap<String, String>,
}

impl CoreEndpoints {
    pub(crate) fn validate(mut self, allow_cleartext: bool) -> Result<Self> {
        let http: &[_] = if allow_cleartext {
            &["https", "http"]
        } else {
            &["https"]
        };
        let ws: &[_] = if allow_cleartext {
            &["wss", "ws"]
        } else {
            &["wss"]
        };
        self.base_url = endpoint("baseUrl", &self.base_url, http)?;
        self.websocket_url = endpoint("websocketUrl", &self.websocket_url, ws)?;
        self.quic_url = self
            .quic_url
            .map(|url| endpoint("quicUrl", &url, &["quic"]))
            .transpose()?;
        self.media_base_url = self
            .media_base_url
            .map(|url| endpoint("mediaBaseUrl", &url, http))
            .transpose()?;
        self.service_base_urls = std::mem::take(&mut self.service_base_urls)
            .into_iter()
            .map(|(namespace, url)| {
                if !is_route_id(&namespace) {
                    return Err(CoreSdkError::localized(
                        ErrorCode::ConfigurationError,
                        format!("endpoints.serviceBaseUrls has an invalid namespace: {namespace}"),
                    ));
                }
                let url = endpoint(&format!("serviceBaseUrls.{namespace}"), &url, http)?;
                Ok((namespace, url))
            })
            .collect::<Result<_>>()?;
        // An explicit media base equal to the default describes the same route.
        if self.media_base_url.as_ref() == Some(&self.base_url) {
            self.media_base_url = None;
        }
        Ok(self)
    }

    pub(crate) fn transport_changed(&self, next: &Self) -> bool {
        self.websocket_url != next.websocket_url || self.quic_url != next.quic_url
    }
}

/// A namespace / route id: dot-separated lowercase segments, each starting with a letter.
pub(crate) fn is_route_id(id: &str) -> bool {
    id.len() <= 64
        && id.split('.').all(|segment| {
            segment.starts_with(|c: char| c.is_ascii_lowercase())
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        })
}

pub(super) fn endpoint(field: &str, value: &str, schemes: &[&str]) -> Result<String> {
    let error = || {
        CoreSdkError::localized(
            ErrorCode::ConfigurationError,
            format!(
                "endpoints.{field} requires a {} URL without credentials, query or fragment",
                schemes.join(" or ")
            ),
        )
    };
    let parsed = flare_access_contract::ParsedUrl::parse(value.trim()).map_err(|_| error())?;
    if !schemes.contains(&parsed.scheme())
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || (parsed.scheme() == "quic" && !matches!(parsed.path(), "" | "/"))
    {
        return Err(error());
    }
    let canonical = parsed.to_string();
    Ok(if schemes.contains(&"https") {
        canonical.trim_end_matches('/').to_owned()
    } else {
        canonical
    })
}

/// Result of accepting a new set of addresses. Link readiness is reported
/// separately through normal connection status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EndpointUpdate {
    /// Accepted endpoint generation for this initialized client.
    pub revision: u32,
    pub changed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addresses() -> CoreEndpoints {
        CoreEndpoints {
            base_url: "https://IM.example.org:443/".into(),
            websocket_url: "wss://IM.example.org:443/gateway".into(),
            quic_url: Some("quic://IM.example.org:8443".into()),
            media_base_url: None,
            service_base_urls: BTreeMap::from([(
                "ext.example".into(),
                "https://Svc.example.org/api/".into(),
            )]),
        }
    }

    #[test]
    fn validates_complete_group_and_rejects_ambiguous_urls() {
        let valid = addresses().validate(false).unwrap();
        assert_eq!(valid.base_url, "https://im.example.org");
        assert_eq!(
            valid.service_base_urls["ext.example"],
            "https://svc.example.org/api"
        );
        for (namespace, url) in [("Bad", "https://svc.example.org"), ("ext.ok", "ftp://x")] {
            let mut invalid = addresses();
            invalid.service_base_urls = BTreeMap::from([(namespace.into(), url.into())]);
            assert!(invalid.validate(false).is_err(), "{namespace} {url}");
        }
        for invalid in [
            "http://im.example.org",
            "https://user@im.example.org",
            "https://im.example.org/#x",
        ] {
            assert!(
                CoreEndpoints {
                    base_url: invalid.into(),
                    ..addresses()
                }
                .validate(false)
                .is_err()
            );
        }
        assert!(
            CoreEndpoints {
                websocket_url: "".into(),
                ..addresses()
            }
            .validate(true)
            .is_err()
        );
    }
}
