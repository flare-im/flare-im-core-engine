use super::*;
use crate::domain::UploadPurpose;
#[test]
fn private_image_upload_separates_scope_and_resume_identity() {
    let purpose = "image".parse::<UploadPurpose>().unwrap();
    let image = build_upload_metadata(
        "a.png".into(),
        "image/png".into(),
        10,
        1,
        "upload".into(),
        "u".into(),
        purpose,
    );
    assert_eq!(image.namespace, "profile");
    assert_eq!(image.business_tag, "image");
    assert_eq!(image.metadata["purpose"], "image");
    for other in [UploadPurpose::Avatar, UploadPurpose::General] {
        assert_ne!(
            bind_upload_purpose("file".into(), purpose),
            bind_upload_purpose("file".into(), other)
        );
    }
}
#[test]
fn avatar_scope_and_resume_identity_cannot_reuse_a_private_attachment() {
    let avatar = build_upload_metadata(
        "a.png".into(),
        "image/png".into(),
        10,
        1,
        "upload".into(),
        "u".into(),
        UploadPurpose::Avatar,
    );
    assert_eq!(avatar.namespace, "profile");
    assert_eq!(avatar.business_tag, "avatar");
    assert_eq!(avatar.metadata["purpose"], "avatar");
    assert_ne!(
        bind_upload_purpose("same-bytes".into(), UploadPurpose::Avatar),
        bind_upload_purpose("same-bytes".into(), UploadPurpose::General)
    );
    let private = build_upload_metadata(
        "a.png".into(),
        "image/png".into(),
        10,
        1,
        "upload".into(),
        "u".into(),
        UploadPurpose::General,
    );
    assert_eq!(private.namespace, "im.message");
    assert!(private.metadata.is_empty());
}
