//! One upload session per displayed plugin page: the page's file inputs
//! ([`PluginFileInputs`]) and what each upload request names (the page, its
//! arguments and conversation, the displayed page's `_session` stamp). The
//! host maps the kit's file actions here, opens the system picker when told,
//! hands the picked file back and sends each `uploading` input; the upload
//! itself is `capability.plugin_file_upload`. Every session ends with its
//! page, or with the signed-in session.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::application::commands::extension::plugin_file_inputs::{
    PickedFile, PluginFileAction, PluginFileInputs, PluginFileOutcome, PluginFileState,
    PluginFileUpload,
};
use crate::error::{CoreSdkError, ErrorCode, Result};

/// Pages open at once; opening one more ends the oldest.
const MAX_FILE_SESSIONS: usize = 16;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PageRef {
    plugin_id: String,
    page: String,
}

/// `plugin_file_session_open`: the page as the host displays it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginFilePage {
    page: PageRef,
    platform: String,
    #[serde(default)]
    locale: String,
    #[serde(default)]
    arguments: Option<Map<String, Value>>,
    #[serde(default)]
    conversation_id: Option<String>,
    /// The page read's `data`; only its `_session` stamp is kept.
    #[serde(default)]
    data: Option<Map<String, Value>>,
}

struct Session {
    page: PluginFilePage,
    stamp: Value,
    inputs: PluginFileInputs,
}

fn stamp_of(data: Option<&Map<String, Value>>) -> Value {
    json!({ "_session": data.and_then(|d| d.get("_session")).cloned().unwrap_or(Value::Null) })
}

fn unknown_session() -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::InvalidParameter, "unknown plugin file session")
}

fn invalid() -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::InvalidParameter, "invalid plugin file request")
}

fn parse<T: serde::de::DeserializeOwned>(value: Value) -> Result<T> {
    crate::domain::content::policy::json::from_value(value).map_err(|_| invalid())
}

fn state_answer(state: Option<PluginFileState>) -> Value {
    json!({ "state": state })
}

#[derive(Default)]
pub(crate) struct PluginFileSessions {
    sessions: Mutex<BTreeMap<u64, Session>>,
    next: Mutex<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SessionRef {
    session_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ActionRequest {
    session_id: String,
    action: PluginFileAction,
    /// The page's `data` after a read since the session opened.
    #[serde(default)]
    data: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PickedRequest {
    session_id: String,
    input_id: String,
    #[serde(default)]
    file: Option<PickedFile>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InputRef {
    session_id: String,
    input_id: String,
}

fn session_key(id: &str) -> Result<u64> {
    id.strip_prefix("pf-")
        .and_then(|n| n.parse().ok())
        .ok_or_else(unknown_session)
}

impl PluginFileSessions {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<u64, Session>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn with<R>(&self, id: &str, f: impl FnOnce(&mut Session) -> R) -> Result<R> {
        let key = session_key(id)?;
        self.lock().get_mut(&key).map(f).ok_or_else(unknown_session)
    }

    /// `{page: {pluginId, page}, platform, locale?, arguments?,
    /// conversationId?, data?}` → `{sessionId}`.
    pub fn open(&self, request: Value) -> Result<Value> {
        let page: PluginFilePage = parse(request)?;
        let key = {
            let mut next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
            *next += 1;
            *next
        };
        let mut sessions = self.lock();
        while sessions.len() >= MAX_FILE_SESSIONS {
            sessions.pop_first();
        }
        let stamp = stamp_of(page.data.as_ref());
        sessions.insert(
            key,
            Session {
                page,
                stamp,
                inputs: PluginFileInputs::default(),
            },
        );
        Ok(json!({ "sessionId": format!("pf-{key}") }))
    }

    /// `{sessionId, action: PluginFileAction, data?}` → `{state?, pick?}`.
    pub fn action(&self, request: Value) -> Result<Value> {
        let request: ActionRequest = parse(request)?;
        let outcome: PluginFileOutcome = self.with(&request.session_id, |session| {
            if let Some(data) = &request.data {
                session.stamp = stamp_of(Some(data));
            }
            session.inputs.act(request.action)
        })?;
        serde_json::to_value(outcome).map_err(|e| CoreSdkError::serialization_error(e.to_string()))
    }

    /// `{sessionId, inputId, file?: {fileName, contentType, bytes}, error?}`
    /// → `{state}`: no file and no error is a cancelled picker.
    pub fn picked(&self, request: Value) -> Result<Value> {
        let request: PickedRequest = parse(request)?;
        let command_id = uuid::Uuid::new_v4().to_string();
        let state = self.with(&request.session_id, |session| {
            session
                .inputs
                .picked(&request.input_id, request.file, request.error, command_id)
        })?;
        Ok(state_answer(state))
    }

    /// The `capability.plugin_file_upload` request of an `uploading` input
    /// of `{sessionId, inputId}`, or its state when there is none to send.
    pub fn take_upload(
        &self,
        request: Value,
    ) -> Result<std::result::Result<(String, PluginFileUpload, Value), Value>> {
        let request: InputRef = parse(request)?;
        self.with(&request.session_id, |session| {
            let Some(upload) = session.inputs.take_upload(&request.input_id) else {
                return Err(state_answer(session.inputs.state(&request.input_id)));
            };
            let page = &session.page;
            let mut body = json!({
                "page": {"pluginId": page.page.plugin_id, "page": page.page.page},
                "inputId": upload.action.input_id,
                "platform": page.platform,
                "locale": page.locale,
                "arguments": page.arguments.clone().unwrap_or_default(),
                "formValues": upload.action.form_values,
                "fileName": upload.file.file_name,
                "contentType": upload.file.content_type,
                "bytes": upload.file.bytes,
                "commandId": upload.command_id,
                "data": session.stamp,
            });
            if let Some(conversation_id) = &page.conversation_id {
                body["conversationId"] = json!(conversation_id);
            }
            Ok((request.session_id.clone(), upload, body))
        })
    }

    /// The upload's answer (`{fileId}`) or failure, as `{state}`.
    pub fn settle(
        &self,
        session_id: &str,
        upload: &PluginFileUpload,
        answer: Result<Value>,
    ) -> Result<Value> {
        let outcome = match answer {
            Ok(value) => parse(value).map_err(|_| ErrorCode::InvalidParameter),
            Err(error) => Err(error.code().unwrap_or(ErrorCode::InternalError)),
        }
        .map_err(|code| code.as_str().to_owned());
        let state = self.with(session_id, |session| session.inputs.settle(upload, outcome))?;
        Ok(state_answer(state))
    }

    /// `{sessionId}` → `{closed}`.
    pub fn close(&self, request: Value) -> Result<Value> {
        let request: SessionRef = parse(request)?;
        let closed = session_key(&request.session_id)
            .ok()
            .is_some_and(|key| self.lock().remove(&key).is_some());
        Ok(json!({ "closed": closed }))
    }

    /// The signed-in session ended: every page's files go with it.
    pub fn end(&self) {
        self.lock().clear();
    }
}
