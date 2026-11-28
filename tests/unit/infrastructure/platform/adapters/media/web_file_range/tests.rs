use super::*;

#[test]
fn validates_a_range_beyond_wasm32_address_space() {
    let file_size = MAX_WEB_FILE_SIZE;
    let range = WebFileRange::new(file_size - 7, 7, file_size).unwrap();
    assert_eq!(range.request_header(), "bytes=10737418233-10737418239");

    let content_range = Some("bytes 10737418233-10737418239/10737418240");
    assert!(range.matches_response(206, content_range, Some("7")));
    assert!(!range.matches_response(200, content_range, Some("7")));
    assert!(!range.matches_response(206, content_range, Some("8")));
    assert!(!range.matches_response(206, content_range, None));
    assert!(!range.matches_response(
        206,
        Some("bytes 10737418233-10737418239/10737418241"),
        Some("7")
    ));
}

#[test]
fn rejects_empty_overflowing_overlong_and_out_of_bounds_ranges() {
    assert!(WebFileRange::new(0, 0, 1).is_none());
    assert!(WebFileRange::new(u64::MAX, 1, MAX_WEB_FILE_SIZE).is_none());
    assert!(WebFileRange::new(0, 1, MAX_WEB_FILE_SIZE + 1).is_none());
    assert!(WebFileRange::new(0, WEB_FILE_PART_SIZE + 1, MAX_WEB_FILE_SIZE).is_none());
    assert!(WebFileRange::new(MAX_WEB_FILE_SIZE - 7, 8, MAX_WEB_FILE_SIZE).is_none());
}
