use super::{uploaded_image, uploaded_media_to_audio_descriptor};
use crate::application::commands::message::attach_local_media_preview;
use crate::content::{ContentBuilder, MessageBuilder};
use crate::domain::UploadedMedia;
use crate::domain::content::Elem;
use crate::domain::content::model::message_elem::AudioInfoElem;
use crate::domain::media::MediaSource;
use crate::domain::media::port::MediaProbe;
use crate::domain::message::model::IMMessage;

struct PictureProbe;

impl MediaProbe for PictureProbe {
    fn file_size(&self, _path: &std::path::Path) -> i64 {
        0
    }

    fn duration_ms(&self, _path: &std::path::Path) -> Option<u64> {
        None
    }

    fn image_size(&self, _path: &std::path::Path) -> Option<(u32, u32)> {
        Some((640, 480))
    }
}

fn uploaded(mime_type: &str) -> UploadedMedia {
    UploadedMedia {
        file_id: "file-1".to_string(),
        file_name: "upload".to_string(),
        mime_type: mime_type.to_string(),
        size: 3,
        url: None,
        cdn_url: None,
    }
}

#[test]
fn a_picture_sent_by_path_keeps_its_pixel_size_through_the_upload() {
    let path = "/tmp/holiday.jpg";
    let mut message = IMMessage::try_from(
        MessageBuilder::new("conv-media", "hugo")
            .content(ContentBuilder::image(path).build())
            .build()
            .unwrap(),
    )
    .unwrap();
    message
        .local_state
        .pending_uploads
        .push(MediaSource::Path(path.into()));

    attach_local_media_preview(&PictureProbe, &mut message);

    let Some(Elem::Image(image)) = message.content.as_ref() else {
        panic!("expected an image");
    };
    let local = image.source.as_ref().expect("local source");
    assert_eq!((local.width, local.height), (640, 480));
    let sent = uploaded_image(&uploaded("image/jpeg"), Some(local)).expect("uploaded descriptor");
    assert_eq!((sent.width, sent.height), (640, 480));
    assert_eq!(sent.image_id, "file-1");
}

#[test]
fn an_upload_that_only_says_bytes_keeps_the_local_media_type() {
    let local = AudioInfoElem {
        uuid: "voice.wav".to_string(),
        url: "voice.wav".to_string(),
        mime_type: "audio/wav".to_string(),
        size: 3,
        duration_ms: 1_200,
    };
    let generic =
        uploaded_media_to_audio_descriptor(&uploaded("application/octet-stream"), Some(&local))
            .unwrap();
    assert_eq!(generic.mime_type, "audio/wav");
    assert_eq!(generic.duration_ms, 1_200);
    let named = uploaded_media_to_audio_descriptor(&uploaded("audio/mpeg"), Some(&local)).unwrap();
    assert_eq!(named.mime_type, "audio/mpeg");
}

fn data_url(mime: &str, bytes: &[u8]) -> String {
    use base64::Engine as _;
    format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

fn inline_image_message(locator: &str) -> IMMessage {
    let mut message = IMMessage::try_from(
        MessageBuilder::new("conv-media", "hugo")
            .content(ContentBuilder::image(locator).build())
            .build()
            .unwrap(),
    )
    .unwrap();
    message
        .local_state
        .pending_uploads
        .push(MediaSource::Blob(locator.to_string()));
    message
}

fn padded(mut bytes: Vec<u8>) -> Vec<u8> {
    bytes.resize(bytes.len().max(32), 0);
    bytes
}

fn sample_jpeg(width: u16, height: u16, orientation: Option<u16>) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xD8];
    if let Some(orientation) = orientation {
        let mut tiff = b"MM\0\x2a\0\0\0\x08".to_vec();
        tiff.extend(1u16.to_be_bytes());
        tiff.extend(0x0112u16.to_be_bytes());
        tiff.extend(3u16.to_be_bytes());
        tiff.extend(1u32.to_be_bytes());
        tiff.extend(orientation.to_be_bytes());
        tiff.extend([0, 0]);
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend(tiff);
        bytes.extend([0xFF, 0xE1]);
        bytes.extend(u16::try_from(app1.len() + 2).unwrap().to_be_bytes());
        bytes.extend(app1);
    }
    bytes.extend([0xFF, 0xDB, 0x00, 0x04, 0x00, 0x00]);
    bytes.extend([0xFF, 0xC0, 0x00, 0x11, 0x08]);
    bytes.extend(height.to_be_bytes());
    bytes.extend(width.to_be_bytes());
    bytes.extend([0u8; 10]);
    bytes
}

/// Bug 4: UploadInputKind::Bytes 草稿图片宽高探测覆盖 PNG、JPEG（含 EXIF 旋转）、WebP（VP8/VP8L/VP8X）、
/// GIF，以及损坏数据和截断数据（失败时维持 0x0，不报错）。
#[test]
fn inline_bytes_draft_images_probe_dimensions_and_ignore_corrupt_or_truncated_data() {
    struct NoPathProbe;
    impl MediaProbe for NoPathProbe {
        fn file_size(&self, _path: &std::path::Path) -> i64 {
            0
        }
        fn duration_ms(&self, _path: &std::path::Path) -> Option<u64> {
            None
        }
        fn image_size(&self, _path: &std::path::Path) -> Option<(u32, u32)> {
            panic!("inline bytes must not probe filesystem path");
        }
    }

    let probe_dims = |locator: &str| {
        let mut msg = inline_image_message(locator);
        attach_local_media_preview(&NoPathProbe, &mut msg);
        let Some(Elem::Image(image)) = msg.content.as_ref() else {
            panic!("expected image elem");
        };
        let src = image.source.as_ref().expect("source");
        let thumb = image.thumbnail.as_ref().expect("thumbnail");
        assert_eq!((src.width, src.height), (thumb.width, thumb.height));
        (src.width, src.height)
    };

    // PNG (9:19.5 tall screenshot)
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(1170u32.to_be_bytes());
    png.extend(2532u32.to_be_bytes());
    assert_eq!(probe_dims(&data_url("image/png", &png)), (1170, 2532));

    // JPEG upright & EXIF orientation 6 (90° rotated)
    assert_eq!(
        probe_dims(&data_url("image/jpeg", &sample_jpeg(4000, 3000, None))),
        (4000, 3000)
    );
    assert_eq!(
        probe_dims(&data_url("image/jpeg", &sample_jpeg(4000, 3000, Some(6)))),
        (3000, 4000)
    );

    // WebP VP8 / VP8L / VP8X
    let riff = |chunk: &[u8], body: &[u8]| {
        let mut bytes = b"RIFF\0\0\0\0WEBP".to_vec();
        bytes.extend(chunk);
        bytes.extend([0u8; 4]);
        bytes.extend(body);
        padded(bytes)
    };
    let mut vp8 = vec![0, 0, 0, 0x9D, 0x01, 0x2A];
    vp8.extend(800u16.to_le_bytes());
    vp8.extend(600u16.to_le_bytes());
    assert_eq!(
        probe_dims(&data_url("image/webp", &riff(b"VP8 ", &vp8))),
        (800, 600)
    );
    let packed: u32 = 99 | (49 << 14);
    let mut vp8l = vec![0x2F];
    vp8l.extend(packed.to_le_bytes());
    assert_eq!(
        probe_dims(&data_url("image/webp", &riff(b"VP8L", &vp8l))),
        (100, 50)
    );
    let vp8x = [0, 0, 0, 0, 0xFF, 0x0F, 0, 0x37, 0x04, 0];
    assert_eq!(
        probe_dims(&data_url("image/webp", &riff(b"VP8X", &vp8x))),
        (4096, 1080)
    );

    // GIF89a
    let mut gif = b"GIF89a".to_vec();
    gif.extend(320u16.to_le_bytes());
    gif.extend(200u16.to_le_bytes());
    assert_eq!(probe_dims(&data_url("image/gif", &padded(gif))), (320, 200));

    // Corrupted bytes, invalid base64, and truncated headers -> keep 0x0
    assert_eq!(
        probe_dims(&data_url("image/png", b"corrupted garbage bytes")),
        (0, 0)
    );
    assert_eq!(probe_dims("data:image/png;base64,%%%not-valid-base64%%%"), (0, 0));
    assert_eq!(
        probe_dims(&data_url("image/png", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")),
        (0, 0)
    );
    assert_eq!(
        probe_dims(&data_url("image/jpeg", &[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x01])),
        (0, 0)
    );
}
