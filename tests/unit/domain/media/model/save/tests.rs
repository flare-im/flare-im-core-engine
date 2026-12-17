use super::*;
use crate::domain::content::model::message_elem::{FileElem, ImageGroupElem};

fn info(image_id: &str, uuid: &str, url: &str) -> ImageInfoElem {
    ImageInfoElem {
        uuid: uuid.into(),
        image_id: image_id.into(),
        url: url.into(),
        mime_type: String::new(),
        size: 0,
        width: 0,
        height: 0,
        format: flare_im_core_protocol::common::ImageFormat::Unspecified,
        animated: false,
        blurhash: String::new(),
        local_path: None,
        placeholder_data_url: None,
    }
}

#[test]
fn album_saves_each_picture_by_position_and_has_no_saved_key() {
    let album = Elem::ImageGroup(ImageGroupElem {
        thumbnails: Vec::new(),
        images: vec![
            info("a", "", ""),
            info("", "b", ""),
            info("", "", "javascript:alert(1)"),
        ],
        description: String::new(),
        metadata: Default::default(),
    });
    let all = media_save_targets(Some(&album), None, "20261127_101500");
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].file_name, "IMG_20261127_101500");
    assert_eq!(
        media_save_targets(Some(&album), Some(1), "x")[0]
            .file_id
            .as_deref(),
        Some("b")
    );
    assert_eq!(media_saved_key(Some(&album)), None);
}

#[test]
fn file_keeps_its_bare_name_and_falls_back_to_a_web_address() {
    let file = Elem::File(FileElem {
        file_id: String::new(),
        file_name: "../docs\\report.pdf".into(),
        mime_type: String::new(),
        file_size: 0,
        url: "https://cdn.example/r.pdf".into(),
        description: String::new(),
        local_path: None,
    });
    let only = &media_save_targets(Some(&file), None, "x")[0];
    assert_eq!(only.file_name, "report.pdf");
    assert_eq!(only.file_id, None);
    assert_eq!(
        media_saved_key(Some(&file)).as_deref(),
        Some("https://cdn.example/r.pdf")
    );
}
