//! A plugin page's file inputs: how the kit's file actions (`PluginFileAction`)
//! move each input's state (`PluginFileState`). Pure rules; the session that
//! holds them and runs the upload is
//! [`crate::application::commands::PluginFileSessions`].
//!
//! An input's state carries the form `scope` and `generation` the kit last
//! acted with. A choose or replace needs a newer generation, a cancel, remove
//! or invalidate a strictly newer one, a retry the current one; anything else
//! leaves the state as it is. The picked bytes stay here (never in the state)
//! until the input is cleared or the session closes.

use flare_im_plugin_protocol::ui::{UI_FILE_MAX_BYTES, UiFileReference};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PluginFilePhase {
    Empty,
    Selected,
    Uploading,
    Uploaded,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PluginFileActionKind {
    Choose,
    Retry,
    Cancel,
    Replace,
    Remove,
    Preview,
    Invalidate,
}

/// The input's file policy, as the page declares it (`input.file`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginFilePolicy {
    pub accept: Vec<String>,
    pub max_bytes: u64,
}

impl PluginFilePolicy {
    fn usable(&self) -> bool {
        !self.accept.is_empty() && (1..=UI_FILE_MAX_BYTES).contains(&self.max_bytes)
    }
}

/// The kit's file action on one input.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginFileAction {
    pub action: PluginFileActionKind,
    pub input_id: String,
    pub scope: String,
    pub generation: u32,
    #[serde(default)]
    pub form_values: Map<String, Value>,
    /// The input's policy; required for a choose or replace.
    #[serde(default)]
    pub file: Option<PluginFilePolicy>,
}

/// One input's state, the kit's `PluginFileState`. `error` is the SDK error
/// code of the failure (`INVALID_PARAMETER`, `NETWORK_ERROR`, ..., or
/// `CANCELLED` for a backed-out picker); the host words it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginFileState {
    pub scope: String,
    pub generation: u32,
    pub phase: PluginFilePhase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<UiFileReference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub preview: bool,
}

/// What the system picker handed back.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PickedFile {
    pub file_name: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

impl Drop for PickedFile {
    fn drop(&mut self) {
        self.bytes.fill(0);
    }
}

/// The error code a picked file that breaks the input's policy fails with.
pub const PICKED_FILE_REFUSED: &str = "INVALID_PARAMETER";
/// The error code a backed-out picker restores a failed input with.
pub const PICKER_CANCELLED: &str = "CANCELLED";

/// What the host does after an action: draw `state`, and open the system
/// picker with `pick` when present. A state in `uploading` is sent next.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PluginFileOutcome {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<PluginFileState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pick: Option<PluginFilePolicy>,
}

/// The upload one `uploading` input waits for.
pub struct PluginFileUpload {
    pub action: PluginFileAction,
    pub file: PickedFile,
    pub command_id: String,
}

struct Selection {
    action: PluginFileAction,
    file: PickedFile,
    command_id: String,
}

#[derive(Default)]
struct Entry {
    state: Option<PluginFileState>,
    selection: Option<Selection>,
    /// What a choose replaced, back if the viewer backs out of the picker.
    previous: Option<(PluginFileState, Selection)>,
    sending: bool,
}

/// The file inputs of one displayed page.
#[derive(Default)]
pub struct PluginFileInputs {
    inputs: HashMap<String, Entry>,
    picking: Option<PluginFileAction>,
}

/// The file name an upload carries: no path, no control characters, at most
/// 255 characters, `attachment` when nothing is left.
pub fn plugin_upload_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = base
        .chars()
        .map(|c| if c.is_control() { '_' } else { c })
        .take(255)
        .collect();
    if cleaned.trim().is_empty() { "attachment".to_owned() } else { cleaned }
}

fn state_of(action: &PluginFileAction, phase: PluginFilePhase) -> PluginFileState {
    PluginFileState {
        scope: action.scope.clone(),
        generation: action.generation,
        phase,
        value: None,
        file_name: None,
        error: None,
        preview: false,
    }
}

impl PluginFileInputs {
    pub fn state(&self, input_id: &str) -> Option<PluginFileState> {
        self.inputs.get(input_id)?.state.clone()
    }

    fn current(&self, action: &PluginFileAction) -> bool {
        self.state(&action.input_id)
            .is_some_and(|s| s.scope == action.scope && s.generation == action.generation)
    }

    fn unchanged(&self, input_id: &str) -> PluginFileOutcome {
        PluginFileOutcome { state: self.state(input_id), pick: None }
    }

    pub fn act(&mut self, action: PluginFileAction) -> PluginFileOutcome {
        let id = action.input_id.clone();
        let entry = self.inputs.entry(id.clone()).or_default();
        let same_scope = entry.state.as_ref().is_some_and(|s| s.scope == action.scope);
        let generation = entry.state.as_ref().map_or(0, |s| s.generation);
        match action.action {
            PluginFileActionKind::Choose | PluginFileActionKind::Replace => {
                let Some(policy) = action.file.clone().filter(PluginFilePolicy::usable) else {
                    return self.unchanged(&id);
                };
                if self.picking.is_some() || (same_scope && action.generation <= generation) {
                    return self.unchanged(&id);
                }
                entry.sending = false;
                let old = entry.selection.take();
                entry.previous = match (entry.state.clone(), old) {
                    (Some(state), Some(old))
                        if state.scope == action.scope
                            && old.action.scope == action.scope
                            && old.action.generation == state.generation =>
                    {
                        Some((state, old))
                    }
                    _ => None,
                };
                entry.state = Some(state_of(&action, PluginFilePhase::Selected));
                self.picking = Some(action);
                PluginFileOutcome { state: self.state(&id), pick: Some(policy) }
            }
            PluginFileActionKind::Retry => {
                let retries = entry.selection.as_ref().is_some_and(|s| {
                    s.action.scope == action.scope && s.action.generation == action.generation
                }) && entry.state.as_ref().is_some_and(|s| {
                    s.scope == action.scope
                        && s.generation == action.generation
                        && s.phase == PluginFilePhase::Failed
                });
                if retries {
                    let file_name = entry.selection.as_ref().map(|s| s.file.file_name.clone());
                    entry.state = Some(PluginFileState {
                        file_name,
                        ..state_of(&action, PluginFilePhase::Uploading)
                    });
                }
                self.unchanged(&id)
            }
            PluginFileActionKind::Cancel
            | PluginFileActionKind::Remove
            | PluginFileActionKind::Invalidate => {
                if same_scope && action.generation > generation {
                    *entry = Entry {
                        state: Some(state_of(&action, PluginFilePhase::Empty)),
                        ..Entry::default()
                    };
                    if self.picking.as_ref().is_some_and(|p| p.input_id == id) {
                        self.picking = None;
                    }
                }
                self.unchanged(&id)
            }
            PluginFileActionKind::Preview => self.unchanged(&id),
        }
    }

    /// The picker of `input_id` closed: with `file`, the input uploads it
    /// (`uploading`); without, a cancelled picker brings back what the input
    /// held; with `error`, the input failed to read the file.
    pub fn picked(
        &mut self,
        input_id: &str,
        file: Option<PickedFile>,
        error: Option<String>,
        command_id: String,
    ) -> Option<PluginFileState> {
        let action = self.picking.take_if(|p| p.input_id == input_id)?;
        let current = self.current(&action);
        let entry = self.inputs.get_mut(input_id)?;
        let previous = entry.previous.take();
        if !current {
            return entry.state.clone();
        }
        entry.state = Some(match (file, error) {
            (_, Some(error)) => PluginFileState {
                error: Some(error),
                ..state_of(&action, PluginFilePhase::Failed)
            },
            (Some(file), None) => {
                let content_type = file
                    .content_type
                    .split(';')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                let policy = action.file.clone().unwrap_or(PluginFilePolicy { accept: vec![], max_bytes: 0 });
                let size = file.bytes.len() as u64;
                let file_name = plugin_upload_file_name(&file.file_name);
                if !policy.accept.contains(&content_type) || size == 0 || size > policy.max_bytes {
                    PluginFileState {
                        error: Some(PICKED_FILE_REFUSED.to_owned()),
                        ..state_of(&action, PluginFilePhase::Failed)
                    }
                } else {
                    let file = PickedFile { file_name: file_name.clone(), content_type, bytes: file.bytes.clone() };
                    entry.selection = Some(Selection { action: action.clone(), file, command_id });
                    PluginFileState {
                        file_name: Some(file_name),
                        ..state_of(&action, PluginFilePhase::Uploading)
                    }
                }
            }
            (None, None) => match previous {
                Some((state, mut old)) if state.scope == action.scope => {
                    old.action.generation = action.generation;
                    let restored = match (state.phase, state.value) {
                        (PluginFilePhase::Uploaded, Some(value)) => PluginFileState {
                            value: Some(value),
                            file_name: state.file_name,
                            preview: state.preview,
                            ..state_of(&action, PluginFilePhase::Uploaded)
                        },
                        _ => PluginFileState {
                            file_name: state.file_name,
                            error: Some(state.error.unwrap_or_else(|| PICKER_CANCELLED.to_owned())),
                            ..state_of(&action, PluginFilePhase::Failed)
                        },
                    };
                    entry.selection = Some(old);
                    restored
                }
                _ => state_of(&action, PluginFilePhase::Empty),
            },
        });
        entry.state.clone()
    }

    /// The upload `input_id` waits for, once: `None` unless it is `uploading`
    /// and not already being sent.
    pub fn take_upload(&mut self, input_id: &str) -> Option<PluginFileUpload> {
        let entry = self.inputs.get_mut(input_id)?;
        let uploading = entry.state.as_ref()?.phase == PluginFilePhase::Uploading;
        let selection = entry.selection.as_ref()?;
        if !uploading || entry.sending {
            return None;
        }
        entry.sending = true;
        Some(PluginFileUpload {
            action: selection.action.clone(),
            file: selection.file.clone(),
            command_id: selection.command_id.clone(),
        })
    }

    /// The upload's outcome, kept only while the input still waits for that
    /// very upload; the input's state either way.
    pub fn settle(
        &mut self,
        upload: &PluginFileUpload,
        outcome: Result<UiFileReference, String>,
    ) -> Option<PluginFileState> {
        let current = self.current(&upload.action);
        let entry = self.inputs.get_mut(&upload.action.input_id)?;
        let waits = current
            && entry.sending
            && entry.selection.as_ref().is_some_and(|s| s.command_id == upload.command_id);
        if waits {
            entry.sending = false;
            let file_name = Some(upload.file.file_name.clone());
            entry.state = Some(match outcome {
                Ok(value) => PluginFileState {
                    value: Some(value),
                    file_name,
                    preview: upload.file.content_type.starts_with("image/"),
                    ..state_of(&upload.action, PluginFilePhase::Uploaded)
                },
                Err(error) => PluginFileState {
                    file_name,
                    error: Some(error),
                    ..state_of(&upload.action, PluginFilePhase::Failed)
                },
            });
        }
        entry.state.clone()
    }
}

#[cfg(test)]
mod tests {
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
        PickedFile { file_name: "a/b.png".into(), content_type: "image/png".into(), bytes: vec![1, 2] }
    }

    #[test]
    fn a_choice_uploads_once_and_a_cancelled_picker_keeps_the_upload() {
        let mut inputs = PluginFileInputs::default();
        let pick = inputs.act(action("choose", 1));
        assert_eq!(pick.state.unwrap().phase, PluginFilePhase::Selected);
        assert!(pick.pick.is_some());
        let state = inputs.picked("photo", Some(png()), None, "c1".into()).unwrap();
        assert_eq!((state.phase, state.file_name.as_deref()), (PluginFilePhase::Uploading, Some("b.png")));
        let upload = inputs.take_upload("photo").unwrap();
        assert!(inputs.take_upload("photo").is_none(), "sent once");
        let done = inputs.settle(&upload, Ok(UiFileReference { file_id: "f1".into() })).unwrap();
        assert_eq!(done.phase, PluginFilePhase::Uploaded);
        assert!(done.preview);

        inputs.act(action("replace", 2));
        let kept = inputs.picked("photo", None, None, "c2".into()).unwrap();
        assert_eq!((kept.phase, kept.generation), (PluginFilePhase::Uploaded, 2));
        assert_eq!(kept.value.unwrap().file_id, "f1");
    }

    #[test]
    fn stale_generations_and_refused_files_change_nothing_or_fail() {
        let mut inputs = PluginFileInputs::default();
        inputs.act(action("choose", 3));
        assert!(inputs.act(action("choose", 4)).pick.is_none(), "one picker at a time");
        let refused = inputs
            .picked(
                "photo",
                Some(PickedFile { file_name: "a.txt".into(), content_type: "text/plain".into(), bytes: vec![1] }),
                None,
                "c".into(),
            )
            .unwrap();
        assert_eq!(refused.phase, PluginFilePhase::Failed);
        assert_eq!(inputs.act(action("remove", 3)).state.unwrap().phase, PluginFilePhase::Failed);
        assert_eq!(inputs.act(action("remove", 4)).state.unwrap().phase, PluginFilePhase::Empty);
    }
}
