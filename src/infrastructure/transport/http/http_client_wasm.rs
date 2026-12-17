//! Browser HTTP transport via `fetch` (wasm32).

use crate::domain::session::port::LocalTaskSpawner;
use std::cell::Cell;
use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;
use std::time::Duration;

use js_sys::Uint8Array;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortController, Headers, Request, RequestInit, RequestMode, Response};

use super::{HTTP_REQUEST_TIMEOUT, http_error_from_response_status, request_timed_out};
use crate::error::{CoreSdkError, Result};
use crate::infrastructure::platform::web_global::{GlobalScope, global_scope, is_offline};

/// An object PUT can take longer than a control request on a slow uplink.
pub(super) const OBJECT_UPLOAD_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const BROWSER_FILE_PART_TIMEOUT: Duration = Duration::from_secs(20 * 60);

/// 到点或取消时用 `AbortController` 中止请求和响应体读取。
///
/// 浏览器的 `fetch` 自己不超时：网络卡住（切网、弱网、半开的 TCP）时请求会一直挂着，等它的
/// 调用方以及串行执行的 invoke 链都跟着卡死。原生端由 reqwest 的总时限兜住，这里补齐同一个时限。
struct FetchDeadline {
    controller: AbortController,
    global: GlobalScope,
    handle: i32,
    fired: Rc<Cell<bool>>,
    finished: bool,
    _on_timeout: Closure<dyn FnMut()>,
}

impl FetchDeadline {
    fn arm(global: &GlobalScope, init: &RequestInit, after: Duration) -> Result<Self> {
        let controller = AbortController::new().map_err(|e| {
            CoreSdkError::system(format!("http abort controller init failed: {e:?}"))
        })?;
        init.set_signal(Some(&controller.signal()));
        let fired = Rc::new(Cell::new(false));
        let on_timeout = {
            let fired = fired.clone();
            let controller = controller.clone();
            Closure::<dyn FnMut()>::new(move || {
                fired.set(true);
                controller.abort();
            })
        };
        let millis = i32::try_from(after.as_millis()).unwrap_or(i32::MAX);
        let handle = global
            .set_timeout(on_timeout.as_ref().unchecked_ref(), millis)
            .map_err(|e| CoreSdkError::system(format!("http request timer failed: {e:?}")))?;
        Ok(Self {
            controller,
            global: global.clone(),
            handle,
            fired,
            finished: false,
            _on_timeout: on_timeout,
        })
    }

    fn fired(&self) -> bool {
        self.fired.get()
    }

    fn abort(&self) {
        self.controller.abort();
    }

    fn finish(&mut self) {
        self.finished = true;
    }
}

/// Private transfer path: no cookie/request context, redirect or response-body
/// diagnostics. A dropped Rust caller aborts the browser request as well.
pub async fn put_private_bytes(
    spawn: LocalTaskSpawner,
    url: String,
    body: Vec<u8>,
    content_type: String,
    explicit_headers: HashMap<String, String>,
) -> Result<()> {
    use futures::FutureExt;
    let (mut sender, receiver) = futures::channel::oneshot::channel();
    spawn(Box::pin(async move {
        let result = async {
            let global = global_scope();
            let headers = Headers::new()
                .map_err(|_| CoreSdkError::system("private upload headers unavailable"))?;
            headers
                .set("Content-Type", &content_type)
                .map_err(|_| CoreSdkError::system("private upload content type invalid"))?;
            for (key, value) in &explicit_headers {
                headers
                    .set(key, value)
                    .map_err(|_| CoreSdkError::system("private upload header invalid"))?;
            }
            let init = RequestInit::new();
            init.set_method("PUT");
            init.set_mode(RequestMode::Cors);
            init.set_headers(&headers);
            init.set_credentials(web_sys::RequestCredentials::Omit);
            init.set_redirect(web_sys::RequestRedirect::Error);
            init.set_cache(web_sys::RequestCache::NoStore);
            init.set_referrer_policy(web_sys::ReferrerPolicy::NoReferrer);
            init.set_body(Uint8Array::from(body.as_slice()).as_ref());
            let mut deadline = FetchDeadline::arm(&global, &init, HTTP_REQUEST_TIMEOUT)?;
            let request = Request::new_with_str_and_init(&url, &init)
                .map_err(|_| CoreSdkError::system("private upload request invalid"))?;
            let fetch = JsFuture::from(global.fetch_with_request(&request)).fuse();
            let canceled = sender.cancellation().fuse();
            futures::pin_mut!(fetch, canceled);
            let response = futures::select_biased! {
                _=canceled=>return Err(CoreSdkError::system("private upload canceled")),
                response=fetch=>response,
            };
            let response = response.map_err(|_| {
                CoreSdkError::localized(
                    if deadline.fired() {
                        crate::error::ErrorCode::OperationTimeout
                    } else {
                        crate::error::ErrorCode::ServiceUnavailable
                    },
                    "private upload transport failed",
                )
            })?;
            let response: Response = response
                .dyn_into()
                .map_err(|_| CoreSdkError::system("private upload response invalid"))?;
            if !response.ok() {
                return Err(CoreSdkError::localized(
                    crate::error::ErrorCode::ServiceUnavailable,
                    "private upload rejected",
                ));
            }
            deadline.finish();
            Ok(())
        }
        .await;
        let _ = sender.send(result);
    }));
    receiver
        .await
        .map_err(|_| CoreSdkError::system("private upload task unavailable"))?
}

struct PrivateStreamReader {
    spawn: LocalTaskSpawner,
    reader: web_sys::ReadableStreamDefaultReader,
    released: bool,
}

impl PrivateStreamReader {
    fn release(&mut self) {
        self.reader.release_lock();
        self.released = true;
    }
}

impl Drop for PrivateStreamReader {
    fn drop(&mut self) {
        if !self.released {
            let reader = self.reader.clone();
            (self.spawn)(Box::pin(async move {
                // Consume a rejected cancellation promise too; neither a URL nor
                // any private bytes enter a browser diagnostic from this path.
                let _ = JsFuture::from(reader.cancel()).await;
                reader.release_lock();
            }));
        }
    }
}

pub async fn get_private_bytes(
    spawn: LocalTaskSpawner,
    url: String,
    explicit_headers: HashMap<String, String>,
    max_bytes: usize,
) -> Result<(Vec<u8>, String)> {
    use super::private_download as private;
    use futures::FutureExt;
    private::validate(&url, &explicit_headers, max_bytes)?;
    let (mut sender, receiver) = futures::channel::oneshot::channel();
    spawn(Box::pin(async move {
        let result = async {
            let global = global_scope();
            let headers = Headers::new().map_err(|_| private::configuration())?;
            for (key, value) in explicit_headers {
                headers.set(&key, &value).map_err(|_| private::invalid())?;
            }
            headers
                .set("Cache-Control", "no-store")
                .map_err(|_| private::configuration())?;
            headers
                .set("Pragma", "no-cache")
                .map_err(|_| private::configuration())?;
            let init = RequestInit::new();
            init.set_method("GET");
            init.set_mode(RequestMode::Cors);
            init.set_headers(&headers);
            init.set_credentials(web_sys::RequestCredentials::Omit);
            init.set_redirect(web_sys::RequestRedirect::Error);
            init.set_cache(web_sys::RequestCache::NoStore);
            init.set_referrer_policy(web_sys::ReferrerPolicy::NoReferrer);
            let mut deadline = FetchDeadline::arm(&global, &init, HTTP_REQUEST_TIMEOUT)
                .map_err(|_| private::configuration())?;
            let read = read_private_response(spawn, &global, &init, &url, max_bytes).fuse();
            let canceled = sender.cancellation().fuse();
            futures::pin_mut!(read, canceled);
            let outcome = futures::select_biased! {
                _ = canceled => Err(private::transport(false)),
                outcome = read => outcome,
            };
            if outcome.is_ok() {
                deadline.finish();
            }
            match outcome {
                Err(_) if deadline.fired() => Err(private::transport(true)),
                outcome => outcome,
            }
        }
        .await;
        let _ = sender.send(result);
    }));
    receiver.await.map_err(|_| private::transport(false))?
}

async fn read_private_response(
    spawn: LocalTaskSpawner,
    global: &GlobalScope,
    init: &RequestInit,
    url: &str,
    max_bytes: usize,
) -> Result<(Vec<u8>, String)> {
    use super::private_download as private;
    let request = Request::new_with_str_and_init(url, init).map_err(|_| private::invalid())?;
    let response: Response = JsFuture::from(global.fetch_with_request(&request))
        .await
        .map_err(|_| private::transport(false))?
        .dyn_into()
        .map_err(|_| private::response())?;
    if !response.ok() {
        return Err(private::rejected(response.status()));
    }
    let headers = response.headers();
    if headers
        .get("content-length")
        .ok()
        .flatten()
        .and_then(|value| value.parse::<u64>().ok())
        .is_some_and(|size| size > max_bytes as u64)
    {
        return Err(private::too_large());
    }
    let content_type = private::content_type(
        &headers
            .get("content-type")
            .map_err(|_| private::response())?
            .ok_or_else(private::response)?,
    )?;
    let stream = response.body().ok_or_else(private::response)?;
    let mut reader = PrivateStreamReader {
        spawn,
        reader: stream
            .get_reader()
            .dyn_into()
            .map_err(|_| private::response())?,
        released: false,
    };
    let mut bytes = Vec::new();
    loop {
        let item = JsFuture::from(reader.reader.read())
            .await
            .map_err(|_| private::transport(false))?;
        let done = js_sys::Reflect::get(&item, &"done".into())
            .map_err(|_| private::response())?
            .as_bool()
            .ok_or_else(private::response)?;
        if done {
            break;
        }
        let chunk: Uint8Array = js_sys::Reflect::get(&item, &"value".into())
            .map_err(|_| private::response())?
            .dyn_into()
            .map_err(|_| private::response())?;
        let length = chunk.length() as usize;
        let size = bytes
            .len()
            .checked_add(length)
            .ok_or_else(private::too_large)?;
        if size > max_bytes {
            return Err(private::too_large());
        }
        bytes
            .try_reserve(length)
            .map_err(|_| private::too_large())?;
        let start = bytes.len();
        bytes.resize(size, 0);
        chunk.copy_to(&mut bytes[start..]);
    }
    reader.release();
    Ok((bytes, content_type))
}

impl Drop for FetchDeadline {
    fn drop(&mut self) {
        self.global.clear_timeout(self.handle);
        if !self.finished {
            self.abort();
        }
    }
}

pub fn build_url(base_url: &str, path: &str) -> String {
    if path.starts_with("http://") || path.starts_with("https://") {
        return path.to_string();
    }
    format!(
        "{}/{}",
        base_url.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

fn append_query(url: String, query: Option<&HashMap<String, String>>) -> String {
    let Some(query) = query else {
        return url;
    };
    if query.is_empty() {
        return url;
    }
    let mut parts = Vec::with_capacity(query.len());
    for (key, value) in query {
        parts.push(format!(
            "{}={}",
            js_sys::encode_uri_component(key),
            js_sys::encode_uri_component(value)
        ));
    }
    let separator = if url.contains('?') { '&' } else { '?' };
    format!("{url}{separator}{}", parts.join("&"))
}

fn apply_headers(
    headers: &Headers,
    context_headers: &HashMap<String, String>,
    extra_headers: Option<&HashMap<String, String>>,
) -> Result<()> {
    for (key, value) in context_headers {
        headers
            .set(key, value)
            .map_err(|e| CoreSdkError::system(format!("http set header failed: {e:?}")))?;
    }
    if let Some(extra) = extra_headers {
        for (key, value) in extra {
            headers
                .set(key, value)
                .map_err(|e| CoreSdkError::system(format!("http set header failed: {e:?}")))?;
        }
    }
    Ok(())
}

pub(crate) struct FetchRequest<'a> {
    pub(crate) method: &'a str,
    pub(crate) url: String,
    pub(crate) query: Option<&'a HashMap<String, String>>,
    pub(crate) body: Option<Vec<u8>>,
    pub(crate) content_type: Option<&'a str>,
    pub(crate) context_headers: HashMap<String, String>,
    pub(crate) extra_headers: Option<&'a HashMap<String, String>>,
}

pub(crate) async fn fetch_bytes(
    spawn: LocalTaskSpawner,
    request: FetchRequest<'_>,
) -> Result<Vec<u8>> {
    let (bytes, _) = fetch_bytes_with_headers(spawn, request, HTTP_REQUEST_TIMEOUT).await?;
    Ok(bytes)
}

pub async fn put_object_bytes(
    spawn: LocalTaskSpawner,
    url: String,
    body: Vec<u8>,
    extra_headers: &HashMap<String, String>,
    browser_file_part: bool,
) -> Result<HashMap<String, String>> {
    let timeout = if browser_file_part {
        BROWSER_FILE_PART_TIMEOUT
    } else {
        OBJECT_UPLOAD_TIMEOUT
    };
    let (_, headers) = fetch_bytes_with_headers(
        spawn,
        FetchRequest {
            method: "PUT",
            url,
            query: None,
            body: Some(body),
            content_type: None,
            context_headers: HashMap::new(),
            extra_headers: Some(extra_headers),
        },
        timeout,
    )
    .await?;
    Ok(headers)
}

async fn fetch_bytes_with_headers(
    spawn: LocalTaskSpawner,
    request: FetchRequest<'_>,
    timeout: Duration,
) -> Result<(Vec<u8>, HashMap<String, String>)> {
    // 浏览器 `fetch` 全程持有 `JsFuture`/`web_sys` 句柄，其 future 本质 `!Send`。
    // 若让它直接冒泡到 SyncTask::execute，会连带把 IMClient（`Arc<RwLock<Inner>>`，
    // 内含 `Vec<Arc<dyn SyncTask>>`）去 Send/Sync 化，波及全栈。这里把 `!Send` 工作
    // 搬进 `spawn_local`，对外只等待 oneshot 接收端（`Result<_, CoreSdkError>` 是 Send），
    // 从而返回一个 Send future —— transport 边界一处收口，上层维持 Send + Sync。
    let method = request.method.to_owned();
    let url = append_query(request.url, request.query);
    let content_type = request.content_type.map(str::to_owned);
    let extra_headers = request.extra_headers.cloned();

    spawn_browser_request(spawn, async move {
        fetch_bytes_with_headers_local(
            &method,
            url,
            request.body.as_deref().map(|body| (body, false)),
            content_type.as_deref(),
            request.context_headers,
            extra_headers.as_ref(),
            timeout,
        )
        .await
    })
    .await
}

pub(super) async fn post_sensitive_json(
    spawn: LocalTaskSpawner,
    url: String,
    body: zeroize::Zeroizing<Vec<u8>>,
    headers: HashMap<String, String>,
) -> Result<Vec<u8>> {
    spawn_browser_request(spawn, async move {
        let (bytes, _) = fetch_bytes_with_headers_local(
            "POST",
            url,
            Some((&body, true)),
            Some("application/json"),
            headers,
            None,
            HTTP_REQUEST_TIMEOUT,
        )
        .await?;
        Ok(bytes)
    })
    .await
}

pub(super) fn spawn_browser_request<T: Send + 'static>(
    spawn: LocalTaskSpawner,
    request: impl Future<Output = Result<T>> + 'static,
) -> impl Future<Output = Result<T>> + Send {
    use futures::FutureExt;

    let (mut tx, rx) = futures::channel::oneshot::channel();
    spawn(Box::pin(async move {
        let request = request.fuse();
        let canceled = tx.cancellation().fuse();
        futures::pin_mut!(request, canceled);
        let result = futures::select_biased! {
            _ = canceled => return,
            result = request => result,
        };
        let _ = tx.send(result);
    }));
    async move {
        rx.await
            .map_err(|_| CoreSdkError::system("browser HTTP task dropped before completion"))?
    }
}

/// `!Send` 内部实现：在 [`spawn_browser_request`] 内执行浏览器 `fetch`。
/// URL 的 query 已在外层拼接。
async fn fetch_bytes_with_headers_local(
    method: &str,
    url: String,
    body: Option<(&[u8], bool)>,
    content_type: Option<&str>,
    context_headers: HashMap<String, String>,
    extra_headers: Option<&HashMap<String, String>>,
    timeout: Duration,
) -> Result<(Vec<u8>, HashMap<String, String>)> {
    let global = global_scope();
    let headers = Headers::new()
        .map_err(|e| CoreSdkError::system(format!("http headers init failed: {e:?}")))?;
    apply_headers(&headers, &context_headers, extra_headers)?;
    if let Some(content_type) = content_type {
        headers
            .set("Content-Type", content_type)
            .map_err(|e| CoreSdkError::system(format!("http set content-type failed: {e:?}")))?;
    }

    let init = RequestInit::new();
    init.set_method(method);
    init.set_mode(RequestMode::Cors);
    init.set_redirect(web_sys::RequestRedirect::Error);
    init.set_headers(&headers);
    let mut deadline = FetchDeadline::arm(&global, &init, timeout)?;
    let array = body.map(|(bytes, _)| Uint8Array::from(bytes));
    if let Some(array) = &array {
        init.set_body(array.as_ref());
    }

    let request = Request::new_with_str_and_init(&url, &init);
    let sensitive = body.is_some_and(|(_, sensitive)| sensitive);
    if sensitive && let Some(array) = array {
        array.fill(0, 0, array.length());
    }
    let request =
        request.map_err(|e| CoreSdkError::system(format!("http request init failed: {e:?}")))?;
    let outcome = fetch_and_read(&global, &request, method, &url, sensitive).await;
    if outcome.is_ok() {
        deadline.finish();
    }
    match outcome {
        // 到点被中止的请求，fetch / 读响应体报的是 AbortError；按超时上报，与原生超时同类。
        Err(_) if deadline.fired() => Err(request_timed_out(method, &url, timeout)),
        outcome => outcome,
    }
}

/// 发出请求并读完响应体；总时限由调用方的 [`FetchDeadline`] 负责。
async fn fetch_and_read(
    global: &GlobalScope,
    request: &Request,
    method: &str,
    url: &str,
    sensitive: bool,
) -> Result<(Vec<u8>, HashMap<String, String>)> {
    // Only an explicit return before fetch proves this request was not sent.
    if is_offline() {
        return Err(CoreSdkError::localized(
            crate::error::ErrorCode::NetworkUnreachable,
            format!("http fetch not dispatched while offline: {method} {url}"),
        ));
    }
    let resp_value = JsFuture::from(global.fetch_with_request(request))
        .await
        .map_err(|e| {
            // A rejected fetch (including redirects and a later offline event)
            // cannot tell us whether the server already consumed the request.
            CoreSdkError::system(format!("http fetch failed: {method} {url}: {e:?}"))
        })?;
    let resp: Response = resp_value
        .dyn_into()
        .map_err(|e| CoreSdkError::system(format!("http response cast failed: {e:?}")))?;
    let status = resp.status();
    if sensitive && !(200..300).contains(&status) {
        return Err(CoreSdkError::system(
            "sensitive HTTP request outcome unknown",
        ));
    }
    // 浏览器里 Rust 侧的 HTTP 结果原本完全不可见（fetch 在 devtools 网络面板能看到状态，
    // 但看不出核心把它当成了什么）。非 2xx 记 warn 带响应体 —— 网关的错误体只有
    // code/reason/message，不含凭据；2xx 记 debug，方便对账「请求发了、也成功了」。
    if !(200..300).contains(&status) {
        let body =
            JsFuture::from(resp.text().map_err(|e| {
                CoreSdkError::system(format!("http read error body failed: {e:?}"))
            })?)
            .await
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default();
        tracing::warn!(
            method = %method,
            url = %url,
            status,
            body = %body,
            "http request failed"
        );
        let mut error = http_error_from_response_status(status, &body);
        // 过载时的等待（秒）：路由层据此原地等或把等待时间交给调用方。跨域时要 Edge 在
        // Access-Control-Expose-Headers 里放出 Retry-After，否则读不到，按没给处理。
        if let Some(retry_after) = resp.headers().get("retry-after").ok().flatten()
            && let CoreSdkError::Localized {
                params: Some(params),
                ..
            } = &mut error
        {
            params.insert("retryAfter".to_owned(), retry_after);
        }
        return Err(error);
    }
    if !sensitive {
        tracing::debug!(method = %method, url = %url, status, "http request ok");
    }
    let response_headers = collect_response_headers(resp.headers())?;
    let buffer = JsFuture::from(
        resp.array_buffer()
            .map_err(|e| CoreSdkError::system(format!("http read body failed: {e:?}")))?,
    )
    .await
    .map_err(|e| CoreSdkError::system(format!("http read body failed: {e:?}")))?;
    let array = Uint8Array::new(&buffer);
    Ok((array.to_vec(), response_headers))
}

fn collect_response_headers(headers: Headers) -> Result<HashMap<String, String>> {
    let mut out = HashMap::new();
    let iterator = js_sys::try_iter(headers.as_ref())
        .map_err(|e| CoreSdkError::system(format!("http response headers iter failed: {e:?}")))?
        .ok_or_else(|| CoreSdkError::system("http response headers are not iterable"))?;
    for item in iterator {
        let entry = item.map_err(|e| {
            CoreSdkError::system(format!("http response header item failed: {e:?}"))
        })?;
        let pair = js_sys::Array::from(&entry);
        if pair.length() < 2 {
            continue;
        }
        let key = pair.get(0).as_string().unwrap_or_default();
        if key.is_empty() {
            continue;
        }
        let value = pair.get(1).as_string().unwrap_or_default();
        out.insert(key, value);
    }
    Ok(out)
}

pub async fn fetch_json<T>(
    spawn: LocalTaskSpawner,
    method: &str,
    url: String,
    query: Option<&HashMap<String, String>>,
    body: Option<&str>,
    context_headers: HashMap<String, String>,
    extra_headers: Option<&HashMap<String, String>>,
) -> Result<T>
where
    T: serde::de::DeserializeOwned,
{
    let bytes = fetch_bytes(
        spawn,
        FetchRequest {
            method,
            url,
            query,
            body: body.map(|s| s.as_bytes().to_vec()),
            content_type: body.map(|_| "application/json"),
            context_headers,
            extra_headers,
        },
    )
    .await?;
    crate::domain::content::policy::json::from_slice(&bytes)
        .map_err(|e| CoreSdkError::system(format!("parse http json failed: {e}")))
}

/// A raw exchange for namespace service routes: any status comes back with its headers and body.
/// Redirects fail the request (`RequestRedirect::Error`): fetch hides the target origin.
pub(crate) async fn fetch_raw(
    spawn: LocalTaskSpawner,
    method: &str,
    url: String,
    headers: HashMap<String, String>,
    body: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<(u16, HashMap<String, String>, Vec<u8>)> {
    let method = method.to_string();
    spawn_browser_request(spawn, async move {
        fetch_raw_local(&method, url, headers, body, timeout).await
    })
    .await
}

async fn fetch_raw_local(
    method: &str,
    url: String,
    headers: HashMap<String, String>,
    body: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<(u16, HashMap<String, String>, Vec<u8>)> {
    let global = global_scope();
    let request_headers = Headers::new()
        .map_err(|e| CoreSdkError::system(format!("http headers init failed: {e:?}")))?;
    apply_headers(&request_headers, &headers, None)?;
    let init = RequestInit::new();
    init.set_method(method);
    init.set_mode(RequestMode::Cors);
    init.set_redirect(web_sys::RequestRedirect::Error);
    init.set_headers(&request_headers);
    if let Some(body) = body {
        init.set_body(Uint8Array::from(body.as_slice()).as_ref());
    }
    let mut deadline = FetchDeadline::arm(&global, &init, timeout)?;
    let unavailable = |e: wasm_bindgen::JsValue| {
        CoreSdkError::localized(
            crate::error::ErrorCode::ServiceUnavailable,
            format!("http fetch failed: {method} {url}: {e:?}"),
        )
    };
    let outcome = async {
        let request = Request::new_with_str_and_init(&url, &init)
            .map_err(|e| CoreSdkError::system(format!("http request init failed: {e:?}")))?;
        let response: Response = JsFuture::from(global.fetch_with_request(&request))
            .await
            .map_err(unavailable)?
            .dyn_into()
            .map_err(|e| CoreSdkError::system(format!("http response cast failed: {e:?}")))?;
        let status = response.status();
        let response_headers = collect_response_headers(response.headers())?;
        let buffer = JsFuture::from(
            response
                .array_buffer()
                .map_err(|e| CoreSdkError::system(format!("http read body failed: {e:?}")))?,
        )
        .await
        .map_err(|e| CoreSdkError::system(format!("http read body failed: {e:?}")))?;
        Ok((status, response_headers, Uint8Array::new(&buffer).to_vec()))
    }
    .await;
    if outcome.is_ok() {
        deadline.finish();
    }
    match outcome {
        Err(_) if deadline.fired() => Err(request_timed_out(method, &url, timeout)),
        outcome => outcome,
    }
}
