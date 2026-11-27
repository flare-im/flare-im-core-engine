//! The live endpoint group of one initialized client: an in-flight request keeps the snapshot it started with.

use std::sync::{Arc, Mutex};

use crate::domain::config::{CoreEndpoints, EndpointUpdate};
use crate::error::{CoreSdkError, ErrorCode, Result};

#[derive(Debug, Clone)]
pub(crate) struct EndpointSnapshot {
    pub revision: u32,
    pub endpoints: CoreEndpoints,
}

pub(crate) struct EndpointStore {
    current: Mutex<Arc<EndpointSnapshot>>,
    pub allow_cleartext: bool,
    // The original deployment identity scopes persistence across address changes.
    pub deployment: String,
}

impl EndpointStore {
    pub fn new(endpoints: CoreEndpoints, allow_cleartext: bool) -> Self {
        Self {
            deployment: endpoints.base_url.clone(),
            current: Mutex::new(Arc::new(EndpointSnapshot {
                revision: 1,
                endpoints,
            })),
            allow_cleartext,
        }
    }

    pub fn snapshot(&self) -> Arc<EndpointSnapshot> {
        self.current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn replace(&self, endpoints: CoreEndpoints) -> Result<EndpointUpdate> {
        let mut current = self
            .current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let changed = current.endpoints != endpoints;
        if changed {
            *current = Arc::new(EndpointSnapshot {
                revision: current.revision.checked_add(1).ok_or_else(|| {
                    CoreSdkError::localized(
                        ErrorCode::ConfigurationError,
                        "the Core endpoint revision is exhausted",
                    )
                })?,
                endpoints,
            });
        }
        Ok(EndpointUpdate {
            revision: current.revision,
            changed,
        })
    }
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
            service_base_urls: Default::default(),
        }
    }

    #[test]
    fn replaces_an_immutable_group_as_one_revision() {
        let endpoints = addresses().validate(false).unwrap();
        let store = EndpointStore::new(endpoints.clone(), false);
        let in_flight = store.snapshot();
        assert_eq!(
            store.replace(endpoints.clone()).unwrap(),
            EndpointUpdate {
                revision: 1,
                changed: false
            }
        );
        let next = CoreEndpoints {
            quic_url: None,
            ..endpoints
        };
        assert_eq!(
            store.replace(next).unwrap(),
            EndpointUpdate {
                revision: 2,
                changed: true
            }
        );
        assert!(store.snapshot().endpoints.quic_url.is_none());
        assert!(in_flight.endpoints.quic_url.is_some());
    }
}
