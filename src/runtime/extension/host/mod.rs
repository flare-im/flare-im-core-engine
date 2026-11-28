//! What the client keeps for plugins across sessions: the host's UI profile,
//! the host's capability part, and the files plugins uploaded.

mod capability_host;
mod catalog_flight;
mod profile;
mod uploads;

pub use crate::runtime::extension::host::capability_host::CapabilityHostRequests;
pub(crate) use crate::runtime::extension::host::capability_host::{
    CapabilityHostSlot, EventCapabilityHost, HeldPaymentKey, PageContinuationOrigin,
    PaymentContinuations, PaymentOrders, read_answer,
};
pub(crate) use crate::runtime::extension::host::catalog_flight::CatalogFlight;
pub(crate) use crate::runtime::extension::host::profile::{
    AppIdentity, PluginClient, PluginHostProfile, PluginHostSlot, parse_profile,
};
#[cfg(test)]
pub(crate) use crate::runtime::extension::host::uploads::MAX_PLUGIN_UPLOADS;
pub(crate) use crate::runtime::extension::host::uploads::PluginUploads;

pub(crate) mod capability;
pub(crate) mod page_command;
mod plugin_command;
