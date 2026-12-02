//! Browser object PUT with progress events from XMLHttpRequest.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use js_sys::Uint8Array;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{ProgressEvent, XmlHttpRequest, XmlHttpRequestUpload};

use super::http_client_wasm::{OBJECT_UPLOAD_TIMEOUT, spawn_browser_request};
use super::{SentBytesCallback, http_error_from_response_status};
use crate::domain::session::port::LocalTaskSpawner;
use crate::error::{CoreSdkError, ErrorCode, Result};

pub(super) async fn put_bytes_with_progress(
    spawn: LocalTaskSpawner,
    url: String,
    body: Vec<u8>,
    extra_headers: HashMap<String, String>,
    on_sent: SentBytesCallback,
) -> Result<HashMap<String, String>> {
    spawn_browser_request(
        spawn,
        put_bytes_with_progress_local(url, body, extra_headers, on_sent),
    )
    .await
}

struct XhrUploadGuard<'a> {
    xhr: &'a XmlHttpRequest,
    upload: &'a XmlHttpRequestUpload,
    pending: bool,
}

impl Drop for XhrUploadGuard<'_> {
    fn drop(&mut self) {
        self.xhr.set_onload(None);
        self.xhr.set_onerror(None);
        self.xhr.set_onabort(None);
        self.xhr.set_ontimeout(None);
        self.upload.set_onprogress(None);
        if self.pending {
            let _ = self.xhr.abort();
        }
    }
}

async fn put_bytes_with_progress_local(
    url: String,
    body: Vec<u8>,
    extra_headers: HashMap<String, String>,
    on_sent: SentBytesCallback,
) -> Result<HashMap<String, String>> {
    let total = body.len() as u64;
    let xhr = XmlHttpRequest::new()
        .map_err(|e| CoreSdkError::system(format!("xhr init failed: {e:?}")))?;
    xhr.open_with_async("PUT", &url, true)
        .map_err(|e| CoreSdkError::system(format!("xhr open failed: {e:?}")))?;
    xhr.set_timeout(OBJECT_UPLOAD_TIMEOUT.as_millis() as u32);
    for (key, value) in &extra_headers {
        // 浏览器自己算 Content-Length，手动设会被拒（unsafe header）。
        if key.eq_ignore_ascii_case("content-length") {
            continue;
        }
        xhr.set_request_header(key, value)
            .map_err(|e| CoreSdkError::system(format!("xhr set header failed: {e:?}")))?;
    }

    // 只接收第一个结束事件。
    let (done_tx, done_rx) =
        futures::channel::oneshot::channel::<std::result::Result<(), String>>();
    let done_tx = Rc::new(RefCell::new(Some(done_tx)));
    let finish = {
        let done_tx = done_tx.clone();
        move |outcome: std::result::Result<(), String>| {
            if let Some(tx) = done_tx.borrow_mut().take() {
                let _ = tx.send(outcome);
            }
        }
    };
    let on_load = {
        let finish = finish.clone();
        Closure::<dyn FnMut()>::new(move || finish(Ok(())))
    };
    let on_error = {
        let finish = finish.clone();
        Closure::<dyn FnMut()>::new(move || finish(Err("network error".to_string())))
    };
    let on_abort = {
        let finish = finish.clone();
        Closure::<dyn FnMut()>::new(move || finish(Err("aborted".to_string())))
    };
    let on_progress = {
        let on_sent = on_sent.clone();
        Closure::<dyn FnMut(ProgressEvent)>::new(move |event: ProgressEvent| {
            on_sent((event.loaded() as u64).min(total));
        })
    };
    let upload = xhr
        .upload()
        .map_err(|e| CoreSdkError::system(format!("xhr upload handle failed: {e:?}")))?;

    if web_sys::window().is_some_and(|window| !window.navigator().on_line()) {
        return Err(CoreSdkError::localized(
            ErrorCode::NetworkUnreachable,
            format!("http upload not dispatched while offline: PUT {url}"),
        ));
    }
    let mut request = XhrUploadGuard {
        xhr: &xhr,
        upload: &upload,
        pending: true,
    };
    xhr.set_onload(Some(on_load.as_ref().unchecked_ref()));
    xhr.set_onerror(Some(on_error.as_ref().unchecked_ref()));
    xhr.set_onabort(Some(on_abort.as_ref().unchecked_ref()));
    xhr.set_ontimeout(Some(on_error.as_ref().unchecked_ref()));
    upload.set_onprogress(Some(on_progress.as_ref().unchecked_ref()));

    let array = Uint8Array::from(body.as_slice());
    xhr.send_with_opt_buffer_source(Some(array.as_ref()))
        .map_err(|e| CoreSdkError::system(format!("xhr send failed: {e:?}")))?;
    let outcome = done_rx
        .await
        .unwrap_or_else(|_| Err("upload callback dropped".to_string()));
    request.pending = false;
    drop(request);

    if let Err(reason) = outcome {
        return Err(CoreSdkError::system(format!(
            "http upload failed: PUT {url}: {reason}"
        )));
    }
    let status = xhr
        .status()
        .map_err(|e| CoreSdkError::system(format!("xhr status failed: {e:?}")))?;
    if !(200..300).contains(&status) {
        let body = xhr.response_text().ok().flatten().unwrap_or_default();
        tracing::warn!(url = %url, status, body = %body, "http upload failed");
        return Err(http_error_from_response_status(status, &body));
    }
    tracing::debug!(url = %url, status, "http upload ok");
    let mut headers = HashMap::new();
    let raw = xhr.get_all_response_headers().unwrap_or_default();
    for line in raw.split("\r\n") {
        if let Some((key, value)) = line.split_once(':') {
            let key = key.trim().to_ascii_lowercase();
            if !key.is_empty() {
                headers.insert(key, value.trim().to_string());
            }
        }
    }
    on_sent(total);
    Ok(headers)
}
