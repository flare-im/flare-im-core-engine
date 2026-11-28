use super::*;

#[test]
fn local_storage_partition_separates_namespace_tenant_and_user() {
    let a = local_storage_scope("core", "app-a", "same-user");
    assert_ne!(a, local_storage_scope("core", "app-b", "same-user"));
    assert_ne!(a, local_storage_scope("example", "app-a", "same-user"));
    assert_ne!(a, local_storage_scope("core", "app-a", "other-user"));
    assert_ne!(
        local_storage_scope("a:b", "c", "u"),
        local_storage_scope("a", "b:c", "u")
    );
    assert_ne!(
        local_storage_scope("core", "a/b", "u"),
        local_storage_scope("core", "a_b", "u")
    );
    assert_eq!(a, local_storage_scope(" core ", "app-a", " same-user "));
    assert_eq!(
        local_storage_scope("core", "default", "u"),
        local_storage_scope("core", "0", "u")
    );
}

#[test]
fn parse_file_data_url_decodes_encoded_path() {
    let path = parse_data_url_to_path("file:///tmp/Application%20Support/flare_im_core_sdk")
        .expect("parse file url");

    assert_eq!(
        path,
        PathBuf::from("/tmp/Application Support/flare_im_core_sdk")
    );
}
