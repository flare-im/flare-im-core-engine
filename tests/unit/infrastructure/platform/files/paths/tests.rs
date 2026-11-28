use super::*;

#[test]
fn parse_file_data_url_decodes_encoded_path() {
    let path = parse_data_url_to_path("file:///tmp/Application%20Support/flare_im_core_sdk")
        .expect("parse file url");

    assert_eq!(
        path,
        PathBuf::from("/tmp/Application Support/flare_im_core_sdk")
    );
}
