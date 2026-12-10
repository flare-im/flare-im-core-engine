use std::sync::Arc;

use flare_im_plugin_sdk_protocol::bridge::{FlowResult, FlowStatus};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::{CoreSdkError, Result};
use crate::extension::capability::bundle::broker::SessionContext;
use crate::extension::records::{
    ExtensionRecord, PartitionState, RecordBackend, RecordScope, RecordWrite,
};

const SCHEMA: u32 = 1;

#[derive(Clone)]
pub(crate) struct FlowRecords {
    backend: Arc<dyn RecordBackend>,
    process: String,
}

pub(crate) fn recovery_key(
    context: &SessionContext,
    arguments: &serde_json::Map<String, Value>,
) -> String {
    // Only a digest survives process death. Journey inputs and page arguments stay in memory.
    let key = serde_json::json!([
        context.plugin_id,
        context.bundle_id,
        context.contribution_id,
        context.route,
        context.conversation_id,
        context.message_id,
        arguments
    ]);
    hex::encode(Sha256::digest(key.to_string()))
}

impl FlowRecords {
    pub fn new(backend: Arc<dyn RecordBackend>) -> Self {
        Self {
            backend,
            process: uuid::Uuid::new_v4().to_string(),
        }
    }

    fn scope(app: &str, user: &str) -> RecordScope {
        RecordScope {
            app: app.to_owned(),
            user: user.to_owned(),
            namespace: crate::extension::records::PLUGIN_CATALOG_NAMESPACE.into(),
            partition: "flows".into(),
        }
    }

    pub async fn save(&self, app: &str, user: &str, id: &str, caller: &str) -> Result<()> {
        let scope = Self::scope(app, user);
        if self.backend.installed(&scope).await?.is_none() {
            self.backend
                .install(
                    &scope,
                    None,
                    &PartitionState {
                        schema_version: SCHEMA,
                        migrating_after: None,
                    },
                )
                .await?;
        }
        let row = RecordWrite {
            scope,
            expected: 0,
            record: ExtensionRecord {
                id: id.to_owned(),
                revision: 1,
                schema_version: SCHEMA,
                fields: Some([("process".into(), Value::String(self.process.clone()))].into()),
            },
            indexes: [("caller".into(), caller.to_owned())].into(),
        };
        if !self.backend.commit(&[row], &[]).await? {
            return Err(CoreSdkError::system("plugin flow recovery record changed"));
        }
        Ok(())
    }

    pub async fn remove(&self, app: &str, user: &str, id: &str) -> Result<()> {
        let scope = Self::scope(app, user);
        self.claim(&scope, id).await?;
        Ok(())
    }

    pub async fn recover(&self, context: &SessionContext, caller: &str) -> Result<Vec<FlowResult>> {
        let scope = Self::scope(&context.app_id, &context.viewer);
        let ids = self.backend.find(&scope, "caller", caller, "", 64).await?;
        let mut results = Vec::new();
        for id in ids {
            let Some(row) = self.backend.get(&scope, &id).await? else {
                continue;
            };
            let restart = row
                .fields
                .as_ref()
                .and_then(|fields| fields.get("process"))
                .and_then(Value::as_str)
                .is_some_and(|process| process != self.process);
            if restart && self.claim(&scope, &id).await? {
                results.push(super::conclusion(FlowStatus::Cancelled));
            }
        }
        Ok(results)
    }

    async fn claim(&self, scope: &RecordScope, id: &str) -> Result<bool> {
        self.backend
            .commit(
                &[RecordWrite {
                    scope: scope.clone(),
                    expected: 1,
                    record: ExtensionRecord {
                        id: id.to_owned(),
                        revision: 2,
                        schema_version: SCHEMA,
                        fields: None,
                    },
                    indexes: Default::default(),
                }],
                &[],
            )
            .await
    }
}
