use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

use crate::domain::link::model::DeviceLinkState;
use crate::extension::storage::StoreProvider;
use crate::infrastructure::transport::socket::PacketSender;
use crate::runtime::executor::{now_millis, timeout};
use crate::runtime::link::DeviceReach;

/// 读角标（未读总数）的时限：读不出来就报 0，不为它拖住状态上报。
const BADGE_READ_CAP: Duration = Duration::from_millis(300);

/// 设备状态上报的唯一出口：一次送一个，送的时候还没送出的只留最新的那个。
///
/// 发送要等连接的锁（同步请求等回包时一直占着），所以不放在链路状态机的执行线上。又必须有先后：
/// 用户刚进后台又回来时，`PARKING` 若排到 `ACTIVE` 后面送出，服务端就会在用户看着屏幕时把提示交给
/// 推送，链路上不再有新消息。发送端随引擎销毁，循环随之结束。
pub(super) async fn run_state_reports(
    mut reports: watch::Receiver<Option<DeviceLinkState>>,
    sender: Arc<PacketSender>,
    stores: StoreProvider,
    reach: Arc<DeviceReach>,
) {
    while reports.changed().await.is_ok() {
        let latest = *reports.borrow_and_update();
        let Some(state) = latest else {
            continue;
        };
        // 已作废的托管（用户回来了、换了连接）不再送出；读角标期间作废的也一样。
        if state == DeviceLinkState::Parking && !reach.parking_pending() {
            continue;
        }
        let badge = unread_badge(&stores).await;
        if state == DeviceLinkState::Parking && !reach.parking_pending() {
            continue;
        }
        if let Err(error) = sender
            .send_device_state(
                state,
                badge,
                i64::try_from(now_millis()).unwrap_or(i64::MAX),
            )
            .await
        {
            // 没有连接时属正常：下一次建连会带上当时的状态。
            tracing::debug!(%error, ?state, "device state report was not sent");
        }
    }
}

/// 角标：未读总数，口径与首页一致。读不出来或太慢就报 0。
pub(super) async fn unread_badge(stores: &StoreProvider) -> u32 {
    match timeout(BADGE_READ_CAP, stores.conversations.list()).await {
        Ok(Ok(conversations)) => {
            u32::try_from(crate::domain::total_unread(&conversations)).unwrap_or(u32::MAX)
        }
        Ok(Err(error)) => {
            tracing::debug!(%error, "reading the unread total for the badge failed");
            0
        }
        Err(_) => 0,
    }
}
