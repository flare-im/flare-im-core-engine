use sha2::{Digest, Sha256};

/// Opaque partition for local data. Length prefixes separate identity segments.
pub fn local_storage_scope(namespace: &str, app_id: &str, user_id: &str) -> String {
    let app_id = super::model::defaults::normalize_app_id(app_id);
    format!(
        "v2-{}",
        hash_segments([namespace.trim(), app_id.as_str(), user_id.trim()])
    )
}

/// The initial, validated address group and fixed service routes identify a Web deployment.
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn web_storage_deployment(
    endpoints: &super::CoreEndpoints,
    fixed_services: &std::collections::BTreeMap<String, String>,
) -> String {
    let mut services = endpoints.service_base_urls.clone();
    services.extend(
        fixed_services
            .iter()
            .map(|(name, url)| (name.clone(), url.clone())),
    );
    hash_segments(
        [
            endpoints.base_url.as_str(),
            endpoints.websocket_url.as_str(),
            endpoints.quic_url.as_deref().unwrap_or_default(),
            endpoints.media_base_url.as_deref().unwrap_or_default(),
        ]
        .into_iter()
        .chain(
            services
                .iter()
                .flat_map(|(name, url)| [name.as_str(), url.as_str()]),
        ),
    )
}

fn hash_segments<'a>(segments: impl IntoIterator<Item = &'a str>) -> String {
    let mut digest = Sha256::new();
    for segment in segments {
        digest.update((segment.len() as u64).to_be_bytes());
        digest.update(segment.as_bytes());
    }
    hex::encode(digest.finalize())
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/config/policy/tests.rs"]
mod tests;
