use super::*;
use crate::domain::UploadPurpose;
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
