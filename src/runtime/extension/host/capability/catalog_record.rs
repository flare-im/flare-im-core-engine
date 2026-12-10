//! The Core-owned catalog row in the account's record backend.

use std::sync::Arc;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::{CoreSdkError, Result};
use crate::extension::records::{
    ExtensionRecord, PartitionState, RecordBackend, RecordScope, RecordWrite,
};

const ROW: &str = "ui";
const SCHEMA_VERSION: u32 = 1;

pub(super) struct CatalogRecord {
    pub raw: Value,
    pub read_at_ms: u64,
    pub digest: String,
}

impl CatalogRecord {
    pub(super) fn new(mut raw: Value, read_at_ms: u64) -> Self {
        // The JSON object is serialized in key order. The lease fields roll on every
        // renewal (a financial route renews every ten seconds with a new version), so
        // they are excluded from the digest and kept intact in the stored raw response.
        let lease: Vec<_> = ["version", "validUntilMs"]
            .into_iter()
            .filter_map(|key| Some((key, raw.as_object_mut()?.remove(key)?)))
            .collect();
        let digest = format!("{:x}", Sha256::digest(raw.to_string()));
        for (key, value) in lease {
            raw[key] = value;
        }
        Self {
            raw,
            read_at_ms,
            digest,
        }
    }

    fn from_row(row: ExtensionRecord) -> Option<Self> {
        if row.schema_version != SCHEMA_VERSION {
            return None;
        }
        let fields = row.fields?;
        let raw = serde_json::from_str(fields.get("raw")?.as_str()?).ok()?;
        let record = Self::new(raw, fields.get("read_at_ms")?.as_u64()?);
        (fields.get("digest")?.as_str()? == record.digest).then_some(record)
    }
}

#[derive(Clone)]
pub(super) struct CatalogRecords {
    backend: Arc<dyn RecordBackend>,
    app: String,
}

impl CatalogRecords {
    pub(super) fn new(backend: Arc<dyn RecordBackend>, app: String) -> Self {
        Self { backend, app }
    }

    fn scope(&self, user: &str) -> RecordScope {
        RecordScope {
            app: self.app.clone(),
            user: user.to_owned(),
            namespace: crate::extension::records::PLUGIN_CATALOG_NAMESPACE.into(),
            partition: "catalog".into(),
        }
    }

    pub(super) async fn load(&self, user: &str) -> Result<Option<CatalogRecord>> {
        Ok(self
            .backend
            .get(&self.scope(user), ROW)
            .await?
            .and_then(CatalogRecord::from_row))
    }

    pub(super) async fn save(&self, user: &str, record: &CatalogRecord) -> Result<()> {
        let scope = self.scope(user);
        if self.backend.installed(&scope).await?.is_none() {
            let state = PartitionState {
                schema_version: SCHEMA_VERSION,
                migrating_after: None,
            };
            // A competing installer can win; commit still validates the schema.
            self.backend.install(&scope, None, &state).await?;
        }
        let previous = self.backend.get(&scope, ROW).await?;
        let expected = previous.as_ref().map_or(0, |row| row.revision);
        if let Some(previous) = previous.and_then(CatalogRecord::from_row)
            && (previous.digest == record.digest || previous.read_at_ms > record.read_at_ms)
        {
            return Ok(());
        }
        let revision = expected
            .checked_add(1)
            .ok_or_else(|| CoreSdkError::system("plugin catalog record revision exhausted"))?;
        let row = RecordWrite {
            scope,
            expected,
            record: ExtensionRecord {
                id: ROW.into(),
                revision,
                schema_version: SCHEMA_VERSION,
                fields: Some(
                    [
                        ("raw".into(), Value::String(record.raw.to_string())),
                        ("read_at_ms".into(), Value::from(record.read_at_ms)),
                        ("digest".into(), Value::String(record.digest.clone())),
                    ]
                    .into(),
                ),
            },
            indexes: Default::default(),
        };
        if !self.backend.commit(&[row], &[]).await? {
            return Err(CoreSdkError::system(
                "plugin catalog record changed while saving",
            ));
        }
        Ok(())
    }
}
