use super::{ReliableSendQueue, ReliableSendQueueConfig};
use crate::domain::IMMessage;
use crate::events::EventBus;
use crate::extension::metrics::MetricsRecorder;
use crate::infrastructure::persistence::in_memory_im_provider;
use crate::infrastructure::transport::socket::PacketSender;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock};

fn counter(metrics: &MetricsRecorder, key: &str) -> u64 {
    metrics.snapshot().counters.get(key).copied().unwrap_or(0)
}

async fn wait_for_counter(metrics: &MetricsRecorder, key: &str, value: u64) {
    let started = Instant::now();
    while counter(metrics, key) < value {
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{key} did not reach {value}: {:?}",
            metrics.snapshot().counters
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// 长连接断开时发送直接失败（传输层不再自己重连）：消息留在发送中，不立刻重试、也不计重试次数
/// （写失败是连接的问题）；连接恢复、恢复当前账号的队列时立即重发，不等到超时（SdkConfig 默认
/// 10 s，队列兜底 120 s，这里配 60 s）。
#[tokio::test]
async fn unsent_attempts_are_resent_as_soon_as_the_connection_is_back() {
    let stores = in_memory_im_provider();
    let (pending_reader, pending_writer) = stores.pending_sends().expect("pending sends");
    let metrics = MetricsRecorder::enabled(None);
    let queue = ReliableSendQueue::new(ReliableSendQueueConfig {
        outgoing: stores.outgoing.clone().unwrap(),
        pending_reader,
        pending_writer,
        // 没有长连接客户端：每次发送尝试都立即以「未连接」失败
        sender: Arc::new(PacketSender::new(Arc::new(Mutex::new(None)))),
        message_store: stores.messages.clone(),
        current_user_id: Arc::new(RwLock::new("u1".to_string())),
        bus: EventBus::new(),
        timeout_secs: Some(60),
        max_retries: Some(3),
        max_in_flight: Some(32),
        metrics: metrics.clone(),
        start_paused: false,
    });
    let message = IMMessage {
        client_msg_id: "client-offline-1".to_string(),
        conversation_id: "conv-offline".to_string(),
        sender_id: "u1".to_string(),
        ..Default::default()
    };
    queue.enqueue(message).await.expect("enqueue");

    // 第一次尝试没发出去
    let attempt = "reliable_queue.send_attempt_total{retry=0}";
    wait_for_counter(&metrics, attempt, 1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        counter(&metrics, attempt),
        1,
        "no busy retry while the connection is down"
    );
    assert_eq!(counter(&metrics, "reliable_queue.send_retry_total"), 0);
    assert_eq!(
        counter(&metrics, "reliable_queue.send_attempt_total{retry=1}"),
        0
    );

    // 连接恢复：引擎建连后恢复当前账号的队列；重发仍是第 0 次重试
    queue.resume(true).await.expect("resume after reconnect");
    wait_for_counter(&metrics, attempt, 2).await;
}
