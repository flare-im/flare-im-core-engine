use sha2::{Digest, Sha256};

/// Opaque partition for local data. Length prefixes separate identity segments.
pub fn local_storage_scope(namespace: &str, tenant_id: &str, user_id: &str) -> String {
    let mut digest = Sha256::new();
    let tenant_id = super::model::defaults::normalize_tenant_id(tenant_id);
    for segment in [namespace.trim(), tenant_id.as_str(), user_id.trim()] {
        digest.update((segment.len() as u64).to_be_bytes());
        digest.update(segment.as_bytes());
    }
    format!("v2-{}", hex::encode(digest.finalize()))
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/config/policy/tests.rs"]
mod tests;
