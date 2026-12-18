//! The live endpoint group of one initialized client: an in-flight request keeps the snapshot it started with.

use std::sync::{Arc, Mutex};

use crate::domain::config::{CoreEndpoints, EndpointUpdate};
use crate::domain::link::model::EndpointSnapshot;
use crate::error::{CoreSdkError, ErrorCode, Result};

pub(crate) struct EndpointStore {
    current: Mutex<Arc<EndpointSnapshot>>,
    #[cfg(any(target_arch = "wasm32", test))]
    pub(super) initial: Arc<EndpointSnapshot>,
    pub allow_cleartext: bool,
    // The original deployment identity scopes persistence across address changes.
    pub deployment: String,
}

impl EndpointStore {
    pub fn new(endpoints: CoreEndpoints, allow_cleartext: bool) -> Self {
        let initial = Arc::new(EndpointSnapshot {
            revision: 1,
            endpoints,
        });
        Self {
            deployment: initial.endpoints.base_url.clone(),
            #[cfg(any(target_arch = "wasm32", test))]
            initial: initial.clone(),
            current: Mutex::new(initial),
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
#[path = "../../../tests/unit/runtime/link/endpoint_store/tests.rs"]
mod tests;
