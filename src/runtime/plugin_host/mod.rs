//! What the client keeps for plugins across sessions: the host's UI profile,
//! the host's capability part, and the files plugins uploaded.

mod capability_host;
mod catalog_flight;
mod profile;
mod uploads;

pub use capability_host::CapabilityHostRequests;
pub(crate) use capability_host::{
    CapabilityHostSlot, EventCapabilityHost, HeldPaymentKey, PageContinuationOrigin,
    PaymentContinuations, PaymentOrders, read_answer,
};
pub(crate) use catalog_flight::CatalogFlight;
pub(crate) use profile::{
    AppIdentity, PluginClient, PluginHostProfile, PluginHostSlot, parse_profile,
};
#[cfg(test)]
pub(crate) use uploads::MAX_PLUGIN_UPLOADS;
pub(crate) use uploads::PluginUploads;

pub(crate) mod capability;
pub(crate) mod page_command;
mod plugin_command;
