//! 推送到达回执：这台设备收到了哪条推送，报给服务端，算到达率、补全「为什么没提示」的决策链。
//!
//! 回执有两个来源：
//!
//! - 应用进程处理了一条推送（`handleRemoteMessage`），路径 `app`；
//! - iOS 通知扩展收到了推送，往与主应用共用的目录里的 `receipts.log` 追加一行，路径 `extension`。
//!   会话开始、回到前台、后台刷新之后读进来：先改名成 `receipts.log.reading`，读完删掉，扩展照样往
//!   新的 `receipts.log` 里追加。每行带推送发给的账号（`u` 用户、`n` 租户）：不是当前会话这个账号的行
//!   （包括没写账号的）丢掉，不记到正好登录着的人头上。
//!
//! 按（合并键、seq、通道）去重后排进队列，队列存在数据根下的 `push-receipts.json`，最多 500 条，满了丢
//! 最旧的。会话装上后批量上报（`POST /api/v1/push/receipts`，每批最多 100 条）：4xx 整批丢弃，5xx 与网络
//! 错误留着下次再报；推送唤醒补完同步之后报一次，没有别的时机时最多 30 秒报一次。每批用会话当前的接入
//! 凭据（刷新、续期之后的那枚），和别的 Core 请求一样：答凭据过期时续期一次再发，续期也失败才留着下次再报。
//!
//! 回执只是尽力而为的度量，丢了不影响投递。里面只有会话、消息的标识、处置与时间，没有内容、令牌与
//! 凭据，日志里也不打。浏览器没有系统推送：wasm 构建里这里什么都不做。

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::{PushReceipts, ReceiptSender};
#[cfg(target_arch = "wasm32")]
pub(crate) use stub::{PushReceipts, ReceiptSender};

#[cfg(not(target_arch = "wasm32"))]
#[path = "receipts_native.rs"]
mod native;

#[cfg(target_arch = "wasm32")]
mod stub {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;

    use crate::infrastructure::transport::http::HttpClient;

    /// 浏览器里没有系统推送，也就没有回执。
    #[derive(Clone)]
    pub(crate) struct ReceiptSender {
        pub device_id: String,
        pub http: HttpClient,
        pub user_id: String,
        pub tenant_id: String,
        pub epoch: u64,
        pub generation: Arc<AtomicU64>,
    }

    /// 浏览器里的回执：什么都不做。
    #[derive(Default)]
    pub(crate) struct PushReceipts;

    impl PushReceipts {
        pub(crate) async fn set_root(&self, _root: PathBuf) {}
        pub(crate) fn set_owner(&self, _user_id: &str, _tenant_id: &str) {}
        pub(crate) fn attach(&self, _sender: ReceiptSender) {}
        pub(crate) fn detach(&self) {}
        pub(crate) fn set_app_version(&self, _app_version: Option<String>) {}
        pub(crate) fn record_app(
            self: &Arc<Self>,
            _provider: &str,
            _payload: &BTreeMap<String, String>,
        ) {
        }
        pub(crate) async fn ingest(&self, _directory: PathBuf) -> usize {
            0
        }
        pub(crate) async fn flush(&self) {}
    }
}
