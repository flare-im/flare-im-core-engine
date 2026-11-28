use super::*;

use super::super::native_download::check_budget;

#[test]
fn rejects_content_length_over_user_download_budget() {
    let err = check_budget(
        Some(MAX_USER_DOWNLOAD_BYTES + 1),
        0,
        0,
        MAX_USER_DOWNLOAD_BYTES,
    )
    .expect_err("content length beyond budget must fail");

    assert_eq!(err.code(), Some(ErrorCode::ResourceExhausted));
}

#[test]
fn rejects_chunked_download_when_accumulated_bytes_exceed_budget() {
    let err = check_budget(None, MAX_USER_DOWNLOAD_BYTES, 1, MAX_USER_DOWNLOAD_BYTES)
        .expect_err("chunked response beyond budget must fail");

    assert_eq!(err.code(), Some(ErrorCode::ResourceExhausted));
}

#[test]
fn sanitizes_user_download_file_name_to_safe_basename() {
    assert_eq!(
        sanitize_user_download_file_name("../../etc/passwd"),
        "passwd"
    );
    assert_eq!(
        sanitize_user_download_file_name(r"C:\tmp\payload?.txt"),
        "payload_.txt"
    );
    assert_eq!(sanitize_user_download_file_name(".."), "download");
    assert_eq!(sanitize_user_download_file_name(".hidden."), "hidden");
    assert_eq!(sanitize_user_download_file_name("CON.txt"), "CON.txt_");
    assert_eq!(
        sanitize_user_download_file_name("bad\u{0000}\u{001f}name.txt"),
        "bad__name.txt"
    );
}

#[test]
fn rejects_download_destination_outside_user_download_dir() {
    let dir = Path::new("/tmp/flare-downloads");

    assert!(
        ensure_user_download_destination_in_dir(dir, dir.join("safe.txt")).is_ok(),
        "direct child path should be accepted"
    );
    assert!(
        ensure_user_download_destination_in_dir(dir, PathBuf::from("/tmp/evil.txt")).is_err(),
        "sibling path must be rejected"
    );
    assert!(
        ensure_user_download_destination_in_dir(dir, dir.join("nested").join("evil.txt")).is_err(),
        "nested path must be rejected because downloads are saved as basenames"
    );
}
