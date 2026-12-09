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
