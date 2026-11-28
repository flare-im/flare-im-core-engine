//! Multipart encoding and transfer bookkeeping (contracts §6 H7).

use super::*;

#[test]
fn boundary_is_read_back_from_the_content_type() {
    let content_type = multipart_content_type();
    let boundary = boundary_of(&content_type).expect("boundary");
    assert!(boundary.starts_with("flare-"));
    assert_eq!(
        boundary_of("multipart/form-data; boundary=\"abc\""),
        Some("abc")
    );
    assert_eq!(boundary_of("multipart/form-data"), None);
}

#[test]
fn multipart_lays_out_fields_and_files_in_order() {
    let form = MultipartForm::new().text("title", "hi").bytes(
        "file",
        "a.txt",
        Some("text/plain".into()),
        b"abc".to_vec(),
    );
    let (body, content_type) = multipart_in_memory(&form).unwrap();
    let boundary = boundary_of(&content_type).unwrap().to_owned();
    let expected = format!(
        "--{b}\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nhi\r\n\
         --{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.txt\"\r\n\
         Content-Type: text/plain\r\n\r\nabc\r\n--{b}--\r\n",
        b = boundary
    );
    assert_eq!(String::from_utf8(body).unwrap(), expected);
}

#[test]
fn names_cannot_break_out_of_the_disposition_header() {
    let form = MultipartForm::new().bytes("a\"b", "x\r\ny.txt", None, Vec::new());
    let (body, _) = multipart_in_memory(&form).unwrap();
    let body = String::from_utf8(body).unwrap();
    assert!(body.contains("name=\"a%22b\"; filename=\"x%0D%0Ay.txt\""));
    let broken = MultipartForm::new().bytes("f", "f", Some("text/plain\r\nX: 1".into()), vec![]);
    assert!(multipart_in_memory(&broken).is_err());
}

#[test]
fn in_memory_multipart_refuses_file_parts() {
    let form = MultipartForm::new().file("f", "/tmp/none.bin", None, None);
    assert!(multipart_in_memory(&form).is_err());
}

#[test]
fn a_transfer_id_is_cancelled_once_and_only_on_its_own_handle() {
    let transfers = ActiveTransfers::default();
    let (handle, registration) = AbortHandle::new_pair();
    let active = transfers.admit(Some("ext.a"), "t1", handle).unwrap();
    let (second, _) = AbortHandle::new_pair();
    assert!(transfers.admit(Some("ext.a"), "t1", second).is_err());
    assert!(!transfers.cancel(Some("ext.b"), "t1"));
    assert!(transfers.cancel(Some("ext.a"), "t1"));
    let run = futures::future::Abortable::new(async {}, registration);
    assert!(
        futures::executor::block_on(run).is_err(),
        "the running transfer is aborted"
    );
    assert!(!transfers.cancel(Some("ext.a"), "t1"));
    drop(active);
    let (again, _) = AbortHandle::new_pair();
    assert!(transfers.admit(Some("ext.a"), "t1", again).is_ok());
    let (bad, _) = AbortHandle::new_pair();
    assert!(transfers.admit(None, " t", bad).is_err());
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn a_file_part_streams_from_disk() {
    let path = std::env::temp_dir().join(format!("flare-multipart-{}.bin", std::process::id()));
    tokio::fs::write(&path, b"from-disk").await.unwrap();
    let form = MultipartForm::new().file("upload", &path, None, None);
    let (body, _) = collect(&form).await.unwrap();
    let _ = tokio::fs::remove_file(&path).await; // best effort cleanup
    let body = String::from_utf8(body).unwrap();
    assert!(body.contains("filename=\"flare-multipart-"));
    assert!(body.contains("\r\n\r\nfrom-disk\r\n"));
}

#[cfg(not(target_arch = "wasm32"))]
/// The whole multipart body read into memory (for tests).
pub(crate) async fn collect(form: &MultipartForm) -> Result<(Vec<u8>, String)> {
    let content_type = multipart_content_type();
    let segments = multipart_segments(form, boundary_of(&content_type).unwrap())?;
    let mut out = Vec::new();
    for segment in segments {
        match segment {
            Segment::Bytes(bytes) => out.extend_from_slice(&bytes),
            Segment::File(path) => out.extend(tokio::fs::read(path).await.unwrap()),
        }
    }
    Ok((out, content_type))
}
