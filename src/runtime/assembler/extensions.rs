//! Registered contributions copied into each prepared account.

use std::sync::Arc;

use crate::application::commands::sync::engine::domain::SyncDomain;
use crate::domain::notification::port::{NotificationHandler, NotificationPreviewProvider};
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::extension::capability::SdkCapabilityPlugin;
use crate::extension::middleware::{EventInterceptor, MessageInterceptor};
use crate::extension::realtime::RealtimeRoute;
use crate::extension::sync::SyncTask;
use crate::extension::{
    ContentCodec, ConversationProjectionSource, ExtensionDescriptor, ExtensionLifecycle,
    ExtensionMigration, ExtensionRegistry, ProfileProvider, SdkExtension,
};

#[derive(Clone, Default)]
pub(crate) struct ExtensionComponents {
    pub(crate) media_adapter: Option<super::platform::MediaAdapter>,
    pub(crate) extension_descriptors: Vec<ExtensionDescriptor>,
    pub(crate) sync_tasks: Vec<Arc<dyn SyncTask>>,
    pub(crate) sync_domains: Vec<Arc<dyn SyncDomain>>,
    pub(crate) message_interceptors: Vec<Arc<dyn MessageInterceptor>>,
    pub(crate) event_interceptors: Vec<Arc<dyn EventInterceptor>>,
    pub(crate) capability_plugins: Vec<Arc<dyn SdkCapabilityPlugin>>,
    pub(crate) notification_handlers: Vec<Arc<dyn NotificationHandler>>,
    pub(crate) extension_lifecycles: Vec<Arc<dyn ExtensionLifecycle>>,
    pub(crate) profile_providers: Vec<Arc<dyn ProfileProvider>>,
    pub(crate) conversation_projection_sources: Vec<Arc<dyn ConversationProjectionSource>>,
    pub(crate) content_codecs: Vec<Arc<dyn ContentCodec>>,
    pub(crate) extension_migrations: Vec<Arc<dyn ExtensionMigration>>,
    pub(crate) notification_previews: Vec<Arc<dyn NotificationPreviewProvider>>,
    pub(crate) realtime_handlers: Vec<RealtimeRoute>,
}

impl ExtensionComponents {
    pub(crate) fn with_extension(&self, extension: impl SdkExtension + 'static) -> Result<Self> {
        let mut next = self.clone();
        next.install(&extension)?;
        Ok(next)
    }

    pub(crate) fn install(&mut self, extension: &impl SdkExtension) -> Result<()> {
        let mut registry = ExtensionRegistry::default();
        let installation = ExtensionDescriptor::from_extension(extension).and_then(|descriptor| {
            use crate::domain::config::model::defaults::is_under_namespace;
            let overlaps =
                |a: &str, b: &str| a == b || is_under_namespace(a, b) || is_under_namespace(b, a);
            if self
                .extension_descriptors
                .iter()
                .any(|installed| overlaps(&installed.namespace, &descriptor.namespace))
            {
                return Err(CoreSdkError::localized(
                    ErrorCode::InvalidParameter,
                    format!("overlapping extension namespace: {}", descriptor.namespace),
                ));
            }
            extension.install(&mut registry)?;
            // An extension may only register contributions under its own namespace.
            let owned = |name: &str| {
                name == descriptor.namespace || is_under_namespace(name, &descriptor.namespace)
            };
            let foreign = registry
                .content_codecs
                .iter()
                .map(|c| c.namespace())
                .chain(registry.migrations.iter().map(|m| m.namespace()))
                .chain(registry.lifecycles.iter().map(|l| l.namespace()))
                .chain(registry.notification_previews.iter().map(|p| p.namespace()))
                .chain(registry.realtime_handlers.iter().map(|(ns, _)| ns.as_str()))
                .find(|name| !owned(name));
            if let Some(name) = foreign {
                return Err(CoreSdkError::localized(
                    ErrorCode::InvalidParameter,
                    format!(
                        "extension {} registered outside its namespace: {name}",
                        descriptor.namespace
                    ),
                ));
            }
            // Partitions are owned by construction: Core opens them under this namespace.
            let mut names = std::collections::BTreeSet::new();
            if let Some(bad) = registry.partitions.iter().find(|p| {
                !crate::extension::records::valid_partition(&p.name, &p.schema)
                    || !names.insert(p.name.as_str())
            }) {
                return Err(CoreSdkError::localized(
                    ErrorCode::InvalidParameter,
                    format!(
                        "extension {} declared an invalid or duplicate partition: {}",
                        descriptor.namespace, bad.name
                    ),
                ));
            }
            let mut descriptor = descriptor;
            descriptor.partitions = std::mem::take(&mut registry.partitions);
            Ok(descriptor)
        });
        let descriptor = installation.inspect_err(|error| {
            tracing::error!(
                namespace = extension.namespace(),
                %error,
                "SDK extension installation failed"
            );
        })?;
        let routes = registry
            .realtime_handlers
            .into_iter()
            .map(|(namespace, handler)| RealtimeRoute {
                namespace,
                owner: descriptor.namespace.clone(),
                handler,
            });
        self.realtime_handlers.extend(routes);
        self.extension_descriptors.push(descriptor);
        self.sync_tasks.extend(registry.sync_tasks);
        self.message_interceptors
            .extend(registry.message_interceptors);
        self.event_interceptors.extend(registry.event_interceptors);
        self.capability_plugins.extend(registry.capability_plugins);
        self.notification_handlers
            .extend(registry.notification_handlers);
        self.extension_lifecycles.extend(registry.lifecycles);
        self.profile_providers.extend(registry.profile_providers);
        self.conversation_projection_sources
            .extend(registry.conversation_projection_sources);
        self.content_codecs.extend(registry.content_codecs);
        self.extension_migrations.extend(registry.migrations);
        self.notification_previews
            .extend(registry.notification_previews);
        Ok(())
    }
}
