//! Compose the stable standalone event handle with the runtime dispatcher.

use std::sync::Arc;

use crate::events::EventBus;
use crate::extension::metrics::MetricsRecorder;
use crate::extension::middleware::MiddlewareChain;
use crate::runtime::event_bus::DispatchBus;

const BUS_CAPACITY: usize = 2048;

impl EventBus {
    pub fn new() -> Self {
        Self::with_capacity(BUS_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self::with_middleware_and_capacity(Arc::new(MiddlewareChain::new()), capacity)
    }

    pub fn with_middleware(middleware: Arc<MiddlewareChain>) -> Self {
        Self::with_middleware_and_capacity(middleware, BUS_CAPACITY)
    }

    pub fn with_middleware_and_capacity(middleware: Arc<MiddlewareChain>, capacity: usize) -> Self {
        Self::with_middleware_capacity_and_metrics(
            middleware,
            capacity,
            MetricsRecorder::disabled(),
        )
    }

    pub(crate) fn with_middleware_capacity_and_metrics(
        middleware: Arc<MiddlewareChain>,
        capacity: usize,
        metrics: MetricsRecorder,
    ) -> Self {
        Self::from_backend(Arc::new(DispatchBus::new(middleware, capacity, metrics)))
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}
