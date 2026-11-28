use super::*;
use serde_json::json;

fn action(kind: &str, generation: u32) -> PluginFileAction {
    serde_json::from_value(json!({
        "action": kind, "inputId": "photo", "scope": "s", "generation": generation,
        "file": {"accept": ["image/png"], "maxBytes": 10}
    }))
    .unwrap()
}

fn png() -> PickedFile {
    PickedFile {
        file_name: "a/b.png".into(),
        content_type: "image/png".into(),
        bytes: vec![1, 2],
    }
}

#[test]
fn a_choice_uploads_once_and_a_cancelled_picker_keeps_the_upload() {
    let mut inputs = PluginFileInputs::default();
    let pick = inputs.act(action("choose", 1));
    assert_eq!(pick.state.unwrap().phase, PluginFilePhase::Selected);
    assert!(pick.pick.is_some());
    let state = inputs
        .picked("photo", Some(png()), None, "c1".into())
        .unwrap();
    assert_eq!(
        (state.phase, state.file_name.as_deref()),
        (PluginFilePhase::Uploading, Some("b.png"))
    );
    let upload = inputs.take_upload("photo").unwrap();
    assert!(inputs.take_upload("photo").is_none(), "sent once");
    let done = inputs
        .settle(
            &upload,
            Ok(UiFileReference {
                file_id: "f1".into(),
            }),
        )
        .unwrap();
    assert_eq!(done.phase, PluginFilePhase::Uploaded);
    assert!(done.preview);

    inputs.act(action("replace", 2));
    let kept = inputs.picked("photo", None, None, "c2".into()).unwrap();
    assert_eq!(
        (kept.phase, kept.generation),
        (PluginFilePhase::Uploaded, 2)
    );
    assert_eq!(kept.value.unwrap().file_id, "f1");
}

#[test]
fn stale_generations_and_refused_files_change_nothing_or_fail() {
    let mut inputs = PluginFileInputs::default();
    inputs.act(action("choose", 3));
    assert!(
        inputs.act(action("choose", 4)).pick.is_none(),
        "one picker at a time"
    );
    let refused = inputs
        .picked(
            "photo",
            Some(PickedFile {
                file_name: "a.txt".into(),
                content_type: "text/plain".into(),
                bytes: vec![1],
            }),
            None,
            "c".into(),
        )
        .unwrap();
    assert_eq!(refused.phase, PluginFilePhase::Failed);
    assert_eq!(
        inputs.act(action("remove", 3)).state.unwrap().phase,
        PluginFilePhase::Failed
    );
    assert_eq!(
        inputs.act(action("remove", 4)).state.unwrap().phase,
        PluginFilePhase::Empty
    );
}
