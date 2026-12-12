use super::{MAX_AVATAR_BYTES, avatar_data_url};

#[test]
fn small_images_become_data_addresses_and_the_rest_are_left_out() {
    let png = b"\x89PNG\r\n\x1a\n\0\0";
    assert_eq!(
        avatar_data_url(png).as_deref(),
        Some("data:image/png;base64,iVBORw0KGgoAAA==")
    );
    assert_eq!(
        avatar_data_url(b"<svg xmlns='http://www.w3.org/2000/svg'/>"),
        None
    );
    let mut large = png.to_vec();
    large.resize(MAX_AVATAR_BYTES + 1, 0);
    assert_eq!(avatar_data_url(&large), None);
}
