//! Private files plugins uploaded through this engine.

/// Private files the engine uploaded for a plugin on this device, kept at
/// most this many at once (the oldest go first).
pub(crate) const MAX_PLUGIN_UPLOADS: usize = 256;
use crate::extension::capability::bundle::broker::SessionContext;

struct Upload {
    app: String,
    user: String,
    plugin_id: String,
    file_id: String,
    protected: bool,
    scope: Option<SlotScope>,
}

#[derive(PartialEq, Eq)]
struct SlotScope {
    bundle: String,
    digest: String,
    page: String,
    slot: String,
}

impl SlotScope {
    fn matches(&self, context: &SessionContext) -> bool {
        self.bundle == context.bundle_id
            && self.digest == context.sha256
            && self.page == context.contribution_id
    }
}

impl Upload {
    fn matches(&self, app: &str, user: &str, plugin_id: &str, file_id: &str) -> bool {
        self.app == app
            && self.user == user
            && self.plugin_id == plugin_id
            && self.file_id == file_id
    }
}

/// The private files each plugin uploaded for each viewer through this
/// engine (its page forms' declared uploads), the only files a web bundle of
/// that plugin may read back (`media.read`): never a chat file or another
/// plugin's upload, whose id the bundle may still learn. In memory: a file
/// uploaded before this engine started is not read back.
#[derive(Default)]
pub(crate) struct PluginUploads {
    owned: std::sync::Mutex<std::collections::VecDeque<Upload>>,
}

impl std::fmt::Debug for PluginUploads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PluginUploads")
    }
}

impl PluginUploads {
    pub fn record(&self, app: &str, user: &str, plugin_id: &str, file_id: &str, protected: bool) {
        let mut owned = self
            .owned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = owned
            .iter_mut()
            .find(|entry| entry.matches(app, user, plugin_id, file_id))
        {
            entry.protected |= protected;
            return;
        }
        if owned.len() >= MAX_PLUGIN_UPLOADS {
            owned.pop_front();
        }
        owned.push_back(Upload {
            app: app.into(),
            user: user.into(),
            plugin_id: plugin_id.into(),
            file_id: file_id.into(),
            protected,
            scope: None,
        });
    }
    pub fn record_slot(
        &self,
        context: &SessionContext,
        slot: &str,
        file_id: &str,
        protected: bool,
    ) -> bool {
        let mut owned = self
            .owned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let scope = SlotScope {
            bundle: context.bundle_id.clone(),
            digest: context.sha256.clone(),
            page: context.contribution_id.clone(),
            slot: slot.to_owned(),
        };
        if let Some(entry) = owned.iter_mut().find(|entry| {
            entry.matches(
                &context.app_id,
                &context.viewer,
                &context.plugin_id,
                file_id,
            )
        }) {
            entry.protected |= protected;
            return entry.scope.as_ref() == Some(&scope) && !entry.protected;
        }
        if owned.len() >= MAX_PLUGIN_UPLOADS {
            owned.pop_front();
        }
        owned.push_back(Upload {
            app: context.app_id.clone(),
            user: context.viewer.clone(),
            plugin_id: context.plugin_id.clone(),
            file_id: file_id.to_owned(),
            protected,
            scope: Some(scope),
        });
        true
    }

    pub fn readable_slot(&self, context: &SessionContext, file_id: &str) -> Option<String> {
        self.owned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .find(|entry| {
                !entry.protected
                    && entry.matches(
                        &context.app_id,
                        &context.viewer,
                        &context.plugin_id,
                        file_id,
                    )
            })
            .and_then(|entry| entry.scope.as_ref())
            .filter(|scope| scope.matches(context))
            .map(|scope| scope.slot.clone())
    }

    pub fn owns_readable(&self, context: &SessionContext, file_id: &str) -> bool {
        self.owned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|entry| {
                !entry.protected
                    && entry
                        .scope
                        .as_ref()
                        .is_none_or(|scope| scope.matches(context))
                    && entry.matches(
                        &context.app_id,
                        &context.viewer,
                        &context.plugin_id,
                        file_id,
                    )
            })
    }

    pub fn remove_user(&self, app: &str, user: &str) {
        self.owned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|entry| entry.app != app || entry.user != user);
    }
}
