use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

use crate::domain::Conversation;
use crate::domain::link::model::DeviceLinkState;
use crate::events::{EventBus, EventFilter, EventReceiver, MessageEventType, SdkEventType};
use crate::extension::storage::StoreProvider;
use crate::infrastructure::transport::socket::PacketSender;
use crate::runtime::executor::{delay, now_millis, spawn_background, timeout};
use crate::runtime::link::DeviceReach;
use crate::runtime::notification::NotifyCenter;

/// 读角标（未读总数）的时限：读得太慢就沿用上次报的值，不为它拖住状态上报。
const BADGE_READ_CAP: Duration = Duration::from_millis(300);

/// 设备状态上报的唯一出口：一次送一个，送的时候还没送出的只留最新的那个。
///
/// 发送要等连接的锁（同步请求等回包时一直占着），所以不放在链路状态机的执行线上。又必须有先后：
/// 用户刚进后台又回来时，`PARKING` 若排到 `ACTIVE` 后面送出，服务端就会在用户看着屏幕时把提示交给
/// 推送，链路上不再有新消息。发送端随引擎销毁，循环随之结束。
///
/// 送出过的 `ACTIVE` 带着注意力：桌面与 Web 空闲够久、或空闲之后用户又有操作时，原样重报一次 `ACTIVE`，
/// 换上新的注意力（`IDLE` / `ATTENTIVE`）。本设备发出的消息被服务端收下也算一次操作。
pub(super) async fn run_state_reports(
    mut reports: watch::Receiver<Option<(DeviceLinkState, Option<Duration>)>>,
    sender: Arc<PacketSender>,
    stores: StoreProvider,
    reach: Arc<DeviceReach>,
    bus: EventBus,
    notify: Arc<NotifyCenter>,
) {
    spawn_background(note_sends_as_activity(
        bus.subscribe_filter(EventFilter::Type(SdkEventType::Message(
            MessageEventType::SendAck,
        ))),
        reach.clone(),
    ));
    let mut last_badge = None;
    // 最近一次送出的是 `ACTIVE` 时，它报的是不是空闲。
    let mut sent_idle = None;
    loop {
        tokio::select! {
            biased;
            changed = reports.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            () = attention_changed(&reach, sent_idle) => {}
        }
        let latest = *reports.borrow_and_update();
        let Some((state, heartbeat_interval)) = latest else {
            continue;
        };
        // 已作废的托管（用户回来了、换了连接）不再送出；读角标期间作废的也一样。
        if state == DeviceLinkState::Parking && !reach.parking_pending() {
            continue;
        }
        let badge =
            notify.badge_total(unread_badge(stores.conversations.list(), &mut last_badge).await);
        if state == DeviceLinkState::Parking && !reach.parking_pending() {
            continue;
        }
        let idle = state == DeviceLinkState::Active && reach.idle(now_millis());
        match sender
            .send_device_state(
                state,
                idle,
                badge,
                heartbeat_interval,
                i64::try_from(now_millis()).unwrap_or(i64::MAX),
            )
            .await
        {
            Ok(()) => sent_idle = (state == DeviceLinkState::Active).then_some(idle),
            Err(error) => {
                // 没有连接时属正常：下一次建连会带上当时的状态与注意力。
                sent_idle = None;
                tracing::debug!(%error, ?state, "device state report was not sent");
            }
        }
    }
}

/// 送出的 `ACTIVE` 带的注意力过时了才返回：用户空闲够久，或空闲之后又有操作。最近送出的不是
/// `ACTIVE`（`sent_idle` 为 `None`）时一直不返回。
async fn attention_changed(reach: &DeviceReach, sent_idle: Option<bool>) {
    let Some(sent_idle) = sent_idle else {
        return std::future::pending().await;
    };
    loop {
        let now = now_millis();
        if reach.idle(now) != sent_idle {
            return;
        }
        match reach.idle_in(now) {
            Some(wait) if !wait.is_zero() => delay(wait).await,
            // 已经空闲，或此刻不判空闲（手机、刚进后台）：等用户操作；状态变了由上报那一路处理。
            _ => reach.activity().await,
        }
    }
}

/// 本设备发出的消息被服务端收下（`SendAck`）算一次用户操作。会话结束、事件流关闭时返回。
async fn note_sends_as_activity(mut sends: EventReceiver, reach: Arc<DeviceReach>) {
    while sends.recv().await.is_ok() {
        reach.note_activity(now_millis());
    }
}

/// 角标的会话部分：未读总数，口径与首页一致（业务登记的待处理数由 `NotifyCenter::badge_total`
/// 加上）。服务端拿它当角标基线，报 0 会让之后的推送角标一直偏小，所以
/// 读得太慢或读失败时沿用 `last`（上次报的值）；还没有可沿用的值时等这次读完。
async fn unread_badge(
    read: impl Future<Output = crate::error::Result<Vec<Conversation>>> + Send,
    last: &mut Option<u32>,
) -> u32 {
    let read = match *last {
        Some(previous) => match timeout(BADGE_READ_CAP, read).await {
            Ok(read) => read,
            Err(_) => return previous,
        },
        None => read.await,
    };
    match read {
        Ok(conversations) => {
            let badge =
                u32::try_from(crate::domain::total_unread(&conversations)).unwrap_or(u32::MAX);
            *last = Some(badge);
            badge
        }
        Err(error) => {
            tracing::debug!(%error, "reading the unread total for the badge failed");
            // 读失败又从没读成过：没有别的值可报。
            last.unwrap_or_default()
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/link/device_reports/tests.rs"]
mod tests;
