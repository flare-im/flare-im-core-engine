//! Streaming bodies, multipart, progress and cancellation for [`super::ServiceHttp`] (contracts §6 H7).
//!
//! Uploads reuse the media transport's chunked bodies and sent-bytes reports
//! ([`super::SentBytesCallback`]); downloads report like media saves
//! ([`FileDownloadProgressCallback`]) and land through a hidden temporary sibling that is
//! renamed only on success. A transfer with an id can be cancelled with
//! [`super::ServiceHttp::cancel_transfer`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use futures::future::AbortHandle;

use super::SentBytesCallback;
use crate::domain::FileDownloadProgressCallback;
use crate::error::{CoreSdkError, ErrorCode, Result};

/// A request body that is not a plain byte buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceBody {
    /// The file at `path`, streamed (native only).
    File {
        path: PathBuf,
        content_type: Option<String>,
    },
    /// `multipart/form-data`.
    Multipart(MultipartForm),
}

/// Where a multipart part's bytes come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MultipartData {
    Bytes(Vec<u8>),
    /// Streamed from disk (native only).
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultipartPart {
    pub name: String,
    pub filename: Option<String>,
    pub content_type: Option<String>,
    pub data: MultipartData,
}

/// A `multipart/form-data` body: text fields and file parts, in order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MultipartForm {
    pub parts: Vec<MultipartPart>,
}

impl MultipartForm {
    pub fn new() -> Self {
        Self::default()
    }

    /// A text field.
    pub fn text(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.parts.push(MultipartPart {
            name: name.into(),
            filename: None,
            content_type: None,
            data: MultipartData::Bytes(value.into().into_bytes()),
        });
        self
    }

    /// A file part from memory.
    pub fn bytes(
        mut self,
        name: impl Into<String>,
        filename: impl Into<String>,
        content_type: Option<String>,
        data: Vec<u8>,
    ) -> Self {
        self.parts.push(MultipartPart {
            name: name.into(),
            filename: Some(filename.into()),
            content_type,
            data: MultipartData::Bytes(data),
        });
        self
    }

    /// A file part streamed from `path`; the file name defaults to the path's last component.
    pub fn file(
        mut self,
        name: impl Into<String>,
        path: impl Into<PathBuf>,
        filename: Option<String>,
        content_type: Option<String>,
    ) -> Self {
        let path = path.into();
        let filename = filename.or_else(|| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        });
        self.parts.push(MultipartPart {
            name: name.into(),
            filename,
            content_type,
            data: MultipartData::File(path),
        });
        self
    }
}

/// What a request adds beyond [`super::ServiceRequest`]: a streamed body, progress,
/// a download target and a cancel id.
#[derive(Clone, Default)]
pub struct ServiceTransfer {
    /// Replaces `ServiceRequest::body`; setting both is an error.
    pub body: Option<ServiceBody>,
    /// Bytes handed to the connection so far; the total once the server answered.
    pub on_upload: Option<SentBytesCallback>,
    /// Streams the response body into this file instead of memory (native only); the
    /// response then carries an empty body.
    pub download_to: Option<PathBuf>,
    pub on_download: Option<FileDownloadProgressCallback>,
    /// Lets [`super::ServiceHttp::cancel_transfer`] stop this request.
    pub transfer_id: Option<String>,
}

/// Abort handles of running transfers, keyed by the handle's namespace and the transfer id.
#[derive(Default)]
pub(crate) struct ActiveTransfers(Mutex<HashMap<String, AbortHandle>>);

impl ActiveTransfers {
    fn key(namespace: Option<&str>, id: &str) -> String {
        format!("{}\u{0}{id}", namespace.unwrap_or(""))
    }

    pub(crate) fn admit(
        &self,
        namespace: Option<&str>,
        id: &str,
        handle: AbortHandle,
    ) -> Result<ActiveTransfer<'_>> {
        if id.trim() != id || id.is_empty() || id.len() > 128 {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "invalid transfer id",
            ));
        }
        let key = Self::key(namespace, id);
        let mut map = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if map.contains_key(&key) {
            return Err(CoreSdkError::localized(
                ErrorCode::InvalidParameter,
                "transfer already active",
            ));
        }
        map.insert(key.clone(), handle);
        Ok(ActiveTransfer {
            transfers: self,
            key,
        })
    }

    pub(crate) fn cancel(&self, namespace: Option<&str>, id: &str) -> bool {
        let handle = self
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&Self::key(namespace, id));
        handle.map(|handle| handle.abort()).is_some()
    }
}

/// Removes its entry when the transfer ends, however it ends.
pub(crate) struct ActiveTransfer<'a> {
    transfers: &'a ActiveTransfers,
    key: String,
}

impl Drop for ActiveTransfer<'_> {
    fn drop(&mut self) {
        self.transfers
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.key);
    }
}

pub(crate) fn cancelled() -> CoreSdkError {
    CoreSdkError::localized(ErrorCode::OperationFailed, "request cancelled")
}

/// Header values in `Content-Disposition` per the WHATWG form encoding: quotes and line
/// breaks percent-encoded so a name cannot end the header.
fn disposition_value(value: &str) -> String {
    value
        .replace('"', "%22")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn part_head(boundary: &str, part: &MultipartPart) -> Result<Vec<u8>> {
    if part
        .content_type
        .as_deref()
        .is_some_and(|ct| ct.contains(['\r', '\n']))
    {
        return Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "multipart content type must not contain line breaks",
        ));
    }
    let mut head = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"",
        disposition_value(&part.name)
    );
    if let Some(filename) = &part.filename {
        head.push_str(&format!("; filename=\"{}\"", disposition_value(filename)));
    }
    head.push_str("\r\n");
    if let Some(content_type) = &part.content_type {
        head.push_str(&format!("Content-Type: {content_type}\r\n"));
    }
    head.push_str("\r\n");
    Ok(head.into_bytes())
}

/// One piece of an encoded multipart body.
pub(crate) enum Segment {
    Bytes(Vec<u8>),
    File(PathBuf),
}

/// A fresh `multipart/form-data` content type; its boundary is what the body is cut with.
pub(crate) fn multipart_content_type() -> String {
    format!(
        "multipart/form-data; boundary=flare-{}",
        uuid::Uuid::new_v4().simple()
    )
}

/// The boundary of a `multipart/form-data` content type.
pub(crate) fn boundary_of(content_type: &str) -> Option<&str> {
    content_type
        .split(';')
        .find_map(|param| param.trim().strip_prefix("boundary="))
        .map(|boundary| boundary.trim_matches('"'))
        .filter(|boundary| !boundary.is_empty())
}

/// The multipart body as ordered segments.
pub(crate) fn multipart_segments(form: &MultipartForm, boundary: &str) -> Result<Vec<Segment>> {
    let mut segments = Vec::with_capacity(form.parts.len() * 3 + 1);
    for part in &form.parts {
        segments.push(Segment::Bytes(part_head(boundary, part)?));
        segments.push(match &part.data {
            MultipartData::Bytes(data) => Segment::Bytes(data.clone()),
            MultipartData::File(path) => Segment::File(path.clone()),
        });
        segments.push(Segment::Bytes(b"\r\n".to_vec()));
    }
    segments.push(Segment::Bytes(format!("--{boundary}--\r\n").into_bytes()));
    Ok(segments)
}

/// The multipart body in memory; fails on file parts (the browser bundle has no file system).
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn multipart_in_memory(form: &MultipartForm) -> Result<(Vec<u8>, String)> {
    let content_type = multipart_content_type();
    let boundary = boundary_of(&content_type).unwrap_or_default();
    let segments = multipart_segments(form, boundary)?;
    let mut body = Vec::new();
    for segment in segments {
        match segment {
            Segment::Bytes(bytes) => body.extend_from_slice(&bytes),
            Segment::File(_) => return Err(native_only("multipart file parts")),
        }
    }
    Ok((body, content_type))
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn native_only(what: &str) -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::InvalidParameter,
        format!("{what} are not supported in the browser"),
    )
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod native {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use futures_util::{StreamExt as _, TryStreamExt as _};

    use super::{MultipartForm, Segment, ServiceBody, multipart_segments};
    #[cfg(test)]
    use super::{boundary_of, multipart_content_type};
    use crate::error::{CoreSdkError, ErrorCode, Result};
    use crate::infrastructure::transport::http::SentBytesCallback;

    const CHUNK: usize = 64 * 1024;

    async fn file_len(path: &std::path::Path) -> Result<u64> {
        tokio::fs::metadata(path)
            .await
            .map(|meta| meta.len())
            .map_err(|e| {
                CoreSdkError::localized(
                    ErrorCode::InvalidParameter,
                    format!("cannot read upload file: {e}"),
                )
            })
    }

    /// A streamed request body: `(body, content length, content type)`. Rebuilt for every
    /// hop so a 307/308 redirect can send it again.
    /// `boundary` is the one in the request's `Content-Type`, required for multipart.
    pub(crate) async fn body(
        body: &ServiceBody,
        boundary: Option<&str>,
        on_sent: Option<SentBytesCallback>,
    ) -> Result<(reqwest::Body, u64)> {
        let segments = match body {
            ServiceBody::File { path, .. } => vec![Segment::File(path.clone())],
            ServiceBody::Multipart(form) => {
                let boundary = boundary.ok_or_else(|| {
                    CoreSdkError::localized(
                        ErrorCode::InvalidParameter,
                        "a multipart request needs its multipart/form-data content type",
                    )
                })?;
                multipart_segments(form, boundary)?
            }
        };
        let mut total = 0u64;
        for segment in &segments {
            total += match segment {
                Segment::Bytes(bytes) => bytes.len() as u64,
                Segment::File(path) => file_len(path).await?,
            };
        }
        let sent = Arc::new(AtomicU64::new(0));
        let stream = futures_util::stream::iter(segments)
            .then(|segment| async move {
                Ok::<_, std::io::Error>(match segment {
                    Segment::Bytes(bytes) => futures_util::stream::iter([Ok::<_, std::io::Error>(
                        bytes::Bytes::from(bytes),
                    )])
                    .boxed(),
                    Segment::File(path) => {
                        let file = tokio::fs::File::open(&path).await?;
                        tokio_util::io::ReaderStream::with_capacity(file, CHUNK).boxed()
                    }
                })
            })
            .try_flatten()
            .map(move |chunk| {
                if let (Ok(bytes), Some(on_sent)) = (&chunk, &on_sent) {
                    // Like the media bodies: report where this chunk starts, the total only
                    // once the server answered.
                    on_sent(sent.fetch_add(bytes.len() as u64, Ordering::Relaxed));
                }
                chunk
            });
        Ok((reqwest::Body::wrap_stream(stream), total))
    }

    /// The whole multipart body read into memory (for tests).
    #[cfg(test)]
    pub(crate) async fn collect(form: &MultipartForm) -> Result<(Vec<u8>, String)> {
        let content_type = multipart_content_type();
        let segments = multipart_segments(form, boundary_of(&content_type).unwrap())?;
        let mut out = Vec::new();
        for segment in segments {
            match segment {
                Segment::Bytes(bytes) => out.extend_from_slice(&bytes),
                Segment::File(path) => out.extend(tokio::fs::read(path).await.unwrap()),
            }
        }
        Ok((out, content_type))
    }
}

#[cfg(test)]
#[path = "service_transfer_tests.rs"]
mod tests;
