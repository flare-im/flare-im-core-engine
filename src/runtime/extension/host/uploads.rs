//! Private files plugins uploaded through this engine.

/// Private files the engine uploaded for a plugin on this device, kept at
/// most this many at once (the oldest go first).
pub(crate) const MAX_PLUGIN_UPLOADS: usize = 256;

/// The private files each plugin uploaded for each viewer through this
/// engine (its page forms' declared uploads), the only files a web bundle of
/// that plugin may read back (`media.read`): never a chat file or another
/// plugin's upload, whose id the bundle may still learn. In memory: a file
/// uploaded before this engine started is not read back.
#[derive(Default)]
pub(crate) struct PluginUploads {
    owned: std::sync::Mutex<std::collections::VecDeque<String>>,
}

impl std::fmt::Debug for PluginUploads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PluginUploads")
    }
}

impl PluginUploads {
    fn key(tenant: &str, user: &str, plugin_id: &str, file_id: &str) -> String {
        [tenant, user, plugin_id, file_id].join("\n")
    }
    pub fn record(&self, tenant: &str, user: &str, plugin_id: &str, file_id: &str) {
        let key = Self::key(tenant, user, plugin_id, file_id);
        let mut owned = self
            .owned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if owned.contains(&key) {
            return;
        }
        if owned.len() >= MAX_PLUGIN_UPLOADS {
            owned.pop_front();
        }
        owned.push_back(key);
    }
    /// Whether `plugin_id` uploaded `file_id` for `user` of `tenant`.
    pub fn owns(&self, tenant: &str, user: &str, plugin_id: &str, file_id: &str) -> bool {
        self.owned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(&Self::key(tenant, user, plugin_id, file_id))
    }
}
