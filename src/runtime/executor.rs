//! Detached background tasks — native Tokio runtime vs browser `spawn_local`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};

#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc;
#[cfg(not(target_arch = "wasm32"))]
use std::thread;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen_futures::spawn_local;

/// Abort handle for long-lived SDK background workers.
pub struct BackgroundTask {
    cancel: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    #[cfg(not(target_arch = "wasm32"))]
    abort: Option<tokio::task::AbortHandle>,
}

impl BackgroundTask {
    pub fn abort(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(abort) = &self.abort {
            abort.abort();
        }
    }

    /// Whether the worker has completed (ran to completion or was aborted).
    ///
    /// Finished handles can be dropped by holders to avoid unbounded growth.
    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Relaxed) || self.cancel.load(Ordering::Relaxed)
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct CancellableFuture {
    inner: Pin<Box<dyn Future<Output = ()> + Send>>,
    cancel: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Future for CancellableFuture {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.as_mut().get_mut();
        if this.cancel.load(Ordering::Relaxed) {
            this.finished.store(true, Ordering::Relaxed);
            return Poll::Ready(());
        }
        match this.inner.as_mut().poll(cx) {
            Poll::Ready(()) => {
                this.finished.store(true, Ordering::Relaxed);
                Poll::Ready(())
            }
            Poll::Pending => {
                if this.cancel.load(Ordering::Relaxed) {
                    this.finished.store(true, Ordering::Relaxed);
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn wrap_cancellable<F>(
    future: F,
    cancel: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
) -> CancellableFuture
where
    F: Future<Output = ()> + Send + 'static,
{
    CancellableFuture {
        inner: Box::pin(future),
        cancel,
        finished,
    }
}

#[cfg(target_arch = "wasm32")]
struct WasmCancellableFuture {
    inner: Pin<Box<dyn Future<Output = ()>>>,
    cancel: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
}

#[cfg(target_arch = "wasm32")]
impl Future for WasmCancellableFuture {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.as_mut().get_mut();
        if this.cancel.load(Ordering::Relaxed) {
            this.finished.store(true, Ordering::Relaxed);
            return Poll::Ready(());
        }
        match this.inner.as_mut().poll(cx) {
            Poll::Ready(()) => {
                this.finished.store(true, Ordering::Relaxed);
                Poll::Ready(())
            }
            Poll::Pending => {
                if this.cancel.load(Ordering::Relaxed) {
                    this.finished.store(true, Ordering::Relaxed);
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn wrap_cancellable<F>(
    future: F,
    cancel: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
) -> WasmCancellableFuture
where
    F: Future<Output = ()> + 'static,
{
    WasmCancellableFuture {
        inner: Box::pin(future),
        cancel,
        finished,
    }
}

/// 无环境 runtime 时共用的进程级后台 runtime。
///
/// 原生 FFI 宿主（iOS/Android 同步桥）从非 tokio 线程调入时，FTS backfill、waterline 补拉等
/// fire-and-forget 都走这条 fallback：**每次起一个 OS 线程 + current_thread runtime** 会在
/// 高频路径上把线程当一次性资源用。共享一个小型多线程 runtime 后，任务由其 worker 直接驱动。
///
/// 静态 `OnceLock` 持有，进程存续期不 drop（drop `Runtime` 会等待在跑的任务）。
#[cfg(not(target_arch = "wasm32"))]
fn fallback_runtime() -> Option<&'static tokio::runtime::Runtime> {
    use std::sync::OnceLock;
    static RUNTIME: OnceLock<Option<tokio::runtime::Runtime>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("flare-sdk-background")
                .enable_all()
                .build()
                .map_err(|error| {
                    tracing::warn!(error = %error, "build shared background runtime failed");
                })
                .ok()
        })
        .as_ref()
}

/// Use Core's blocking pool when called from a host that has no Core Tokio reactor.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) async fn run_blocking<T: Send + 'static>(
    operation: impl FnOnce() -> crate::error::Result<T> + Send + 'static,
) -> crate::error::Result<T> {
    use crate::error::{CoreSdkError, ErrorCode};

    let handle = tokio::runtime::Handle::try_current()
        .ok()
        .or_else(|| fallback_runtime().map(|runtime| runtime.handle().clone()))
        .ok_or_else(|| {
            CoreSdkError::localized(ErrorCode::InternalError, "blocking pool unavailable")
        })?;
    handle.spawn_blocking(operation).await.map_err(|error| {
        CoreSdkError::localized(
            ErrorCode::InternalError,
            format!("blocking task failed: {error}"),
        )
    })?
}

/// Spawn a fire-and-forget background task.
#[cfg(not(target_arch = "wasm32"))]
pub fn spawn_background<F>(future: F)
where
    F: Future<Output = ()> + Send + 'static,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        std::mem::drop(tokio::spawn(future));
        return;
    }
    let Some(runtime) = fallback_runtime() else {
        return;
    };
    std::mem::drop(runtime.spawn(future));
}

/// Spawn a fire-and-forget background task.
#[cfg(target_arch = "wasm32")]
pub fn spawn_background<F>(future: F)
where
    F: Future<Output = ()> + 'static,
{
    spawn_local(future);
}

/// Spawn an abortable background worker.
#[cfg(not(target_arch = "wasm32"))]
pub fn spawn_background_task<F>(future: F) -> BackgroundTask
where
    F: Future<Output = ()> + Send + 'static,
{
    let cancel = Arc::new(AtomicBool::new(false));
    let finished = Arc::new(AtomicBool::new(false));
    let wrapped = wrap_cancellable(future, cancel.clone(), finished.clone());
    let abort = if tokio::runtime::Handle::try_current().is_ok() {
        let join = tokio::spawn(wrapped);
        let abort = join.abort_handle();
        drop(join);
        Some(abort)
    } else if let Some(runtime) = fallback_runtime() {
        // 共享 runtime 直接给出 abort handle：不再每任务起线程，也省掉回传 handle 的
        // 通道 + 1s 超时（超时曾让 abort 静默失效）。
        let join = runtime.spawn(wrapped);
        let abort = join.abort_handle();
        drop(join);
        Some(abort)
    } else {
        None
    };
    BackgroundTask {
        cancel,
        finished,
        abort,
    }
}

/// Spawn an abortable background worker.
#[cfg(target_arch = "wasm32")]
pub fn spawn_background_task<F>(future: F) -> BackgroundTask
where
    F: Future<Output = ()> + 'static,
{
    let cancel = Arc::new(AtomicBool::new(false));
    let finished = Arc::new(AtomicBool::new(false));
    let wrapped = wrap_cancellable(future, cancel.clone(), finished.clone());
    spawn_local(wrapped);
    BackgroundTask { cancel, finished }
}

use crate::domain::session::port::{BoxFutureResult, TaskFuture, TaskHandle, TaskSpawner};

pub(crate) struct PlatformTasks;

impl TaskHandle for BackgroundTask {
    fn abort(&self) {
        Self::abort(self);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn try_spawn_native_task(task: TaskFuture) -> Option<tokio::task::JoinHandle<()>> {
    let handle = tokio::runtime::Handle::try_current()
        .ok()
        .or_else(|| fallback_runtime().map(|runtime| runtime.handle().clone()))?;
    Some(handle.spawn(task))
}

impl TaskSpawner for PlatformTasks {
    fn spawn(&self, name: &'static str, task: BoxFutureResult) {
        spawn_background(async move {
            if let Err(error) = task.await {
                tracing::warn!(%error, task = name, "background task failed");
            }
        });
    }

    fn detach(&self, task: TaskFuture) {
        spawn_background(task);
    }

    fn track(&self, task: TaskFuture) -> Box<dyn TaskHandle> {
        Box::new(spawn_background_task(task))
    }
}

use crate::domain::link::port::{Clock, TimeoutElapsed};
#[cfg(target_arch = "wasm32")]
use std::time::Duration;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;

#[derive(Clone, Debug)]
pub struct PlatformClock;

#[async_trait::async_trait]
impl Clock for PlatformClock {
    fn now_ms(&self) -> u64 {
        now_millis()
    }

    fn offset_ms(&self) -> i64 {
        0
    }

    fn watch(&self) -> futures::stream::BoxStream<'static, Option<i64>> {
        Box::pin(futures::stream::once(async { None }))
    }

    async fn sleep(&self, duration: Duration) {
        delay(duration).await;
    }
}

/// Async delay that works in browser WASM hosts (no Tokio timer reactor required).
#[cfg(target_arch = "wasm32")]
pub async fn delay(duration: Duration) {
    use std::cell::RefCell;
    use std::rc::Rc;

    use tokio::sync::oneshot;
    use wasm_bindgen::closure::Closure;

    let (tx, rx) = oneshot::channel::<()>();
    let millis = duration.as_millis().min(i32::MAX as u128) as i32;
    {
        let tx_slot = Rc::new(RefCell::new(Some(tx)));
        let tx_for_fallback = tx_slot.clone();
        let callback = Closure::once(Box::new(move || {
            if let Some(sender) = tx_slot.borrow_mut().take() {
                let _ = sender.send(());
            }
        }) as Box<dyn FnMut()>);
        // The global scope's own setTimeout: a Worker has no `window`, but has this.
        let global = js_sys::global();
        let scheduled = js_sys::Reflect::get(&global, &"setTimeout".into())
            .ok()
            .and_then(|set_timeout| set_timeout.dyn_into::<js_sys::Function>().ok())
            .and_then(|set_timeout| {
                set_timeout
                    .call2(&global, callback.as_ref(), &millis.into())
                    .ok()
            });
        if scheduled.is_none()
            && let Some(sender) = tx_for_fallback.borrow_mut().take()
        {
            let _ = sender.send(());
        }
        callback.forget();
    }
    let _ = rx.await;
}

#[cfg(not(target_arch = "wasm32"))]
pub async fn delay(duration: Duration) {
    tokio::time::sleep(duration).await;
}

/// I9 apply 分片让帧：大批量应用循环中定期让出执行权。
/// WASM 走 `setTimeout(0)` **宏任务**（微任务级 yield 不给浏览器渲染机会）；原生走 `yield_now`。
#[cfg(target_arch = "wasm32")]
pub async fn yield_for_frame() {
    delay(Duration::from_millis(0)).await;
}

#[cfg(not(target_arch = "wasm32"))]
pub async fn yield_for_frame() {
    tokio::task::yield_now().await;
}

#[cfg(target_arch = "wasm32")]
pub async fn timeout<F, T>(duration: Duration, future: F) -> Result<T, TimeoutElapsed>
where
    F: Future<Output = T>,
{
    use futures::future::{Either, select};

    futures::pin_mut!(future);
    let sleeper = delay(duration);
    futures::pin_mut!(sleeper);
    match select(future, sleeper).await {
        Either::Left((value, _)) => Ok(value),
        Either::Right((_, _)) => Err(TimeoutElapsed),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub async fn timeout<F, T>(duration: Duration, future: F) -> Result<T, TimeoutElapsed>
where
    F: Future<Output = T> + Send,
    T: Send,
{
    match tokio::time::timeout(duration, future).await {
        Ok(value) => Ok(value),
        Err(_) => Err(TimeoutElapsed),
    }
}

pub fn now_millis() -> u64 {
    flare_im_transport::wall_clock_ms()
}

pub fn deadline_after(duration: Duration) -> u64 {
    now_millis().saturating_add(duration.as_millis() as u64)
}

pub fn is_deadline_elapsed(deadline_ms: u64) -> bool {
    now_millis() >= deadline_ms
}

impl crate::domain::message::port::MessageIdentity for PlatformClock {
    fn now_ms() -> u64 {
        now_millis()
    }

    fn next_client_id() -> String {
        use rand::Rng;
        use std::sync::atomic::AtomicU64;
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let ts = now_millis();
        let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let random = rand::thread_rng().r#gen::<u128>();
        crate::domain::message::policy::id::client_msg_id(ts, seq, random)
    }
}
