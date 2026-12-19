use super::*;

fn badges(events: &mut EventReceiver) -> Vec<u32> {
    let mut counts = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let SdkEvent::Notification(NotificationEvent::Badge { count }) = event {
            counts.push(count);
        }
    }
    counts
}

/// 业务登记的待处理数（K4 `set_badge_contribution`）：加到未读总数上一起报角标；同值不重报、0 去掉
/// key；key 要合法、数量有上限；会话结束时清掉，之后再登记报未连接。
#[tokio::test(start_paused = true)]
async fn badge_contributions_join_the_unread_total_until_the_session_ends() {
    let mut h = harness_foreground();
    h.stores
        .conversations
        .save_one(&Conversation {
            conversation_id: "c1".to_owned(),
            unread_count: 2,
            max_seq: 2,
            ..Default::default()
        })
        .await
        .unwrap();
    let settle = || tokio::time::sleep(Duration::from_secs(1));

    h.center.set_badge_contribution("ext.pending", 3).unwrap();
    settle().await;
    assert_eq!(badges(&mut h.events), vec![5]);
    h.center.set_badge_contribution(" ext.pending ", 3).unwrap();
    settle().await;
    assert!(badges(&mut h.events).is_empty(), "同一个数不重报");
    h.center.set_badge_contribution("ext.other", 1).unwrap();
    h.center.set_badge_contribution("ext.pending", 0).unwrap();
    settle().await;
    assert_eq!(badges(&mut h.events), vec![3]);
    assert_eq!(h.center.badge_total(u32::MAX), u32::MAX, "加满不回绕");

    let refused = |result: Result<()>| result.unwrap_err().code();
    assert_eq!(
        refused(h.center.set_badge_contribution("  ", 1)),
        Some(ErrorCode::InvalidParameter)
    );
    assert_eq!(
        refused(h.center.set_badge_contribution(&"k".repeat(129), 1)),
        Some(ErrorCode::InvalidParameter)
    );
    for index in 1..MAX_BADGE_CONTRIBUTIONS {
        h.center
            .set_badge_contribution(&format!("ext.k{index}"), 1)
            .unwrap();
    }
    assert_eq!(
        refused(h.center.set_badge_contribution("ext.one-too-many", 1)),
        Some(ErrorCode::ResourceExhausted)
    );
    h.center.set_badge_contribution("ext.other", 2).unwrap();

    h.center.end_session();
    assert_eq!(h.center.badge_total(0), 0, "会话结束清掉");
    assert_eq!(
        refused(h.center.set_badge_contribution("ext.other", 1)),
        Some(ErrorCode::NotConnected)
    );
}

/// 撤回：会话的未读已由撤回减掉，提醒中心随之重报角标（X7）。
#[tokio::test(start_paused = true)]
async fn a_recall_reports_the_badge_again() {
    let mut h = harness_foreground();
    h.stores
        .conversations
        .save_one(&Conversation {
            conversation_id: "c1".to_owned(),
            unread_count: 1,
            max_seq: 1,
            ..Default::default()
        })
        .await
        .unwrap();
    h.center.publish_badge(2, false);
    while h.events.try_recv().is_ok() {}

    h.center.bus.emit(SdkEvent::Message(MessageEvent::Recalled {
        conversation_id: "c1".to_owned(),
        event: flare_im_core_protocol::common::MessageRecallEvent {
            server_msg_id: "m2".to_owned(),
            ..Default::default()
        },
    }));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(badges(&mut h.events), vec![1]);
}

/// 仅角标类型的扩展活动更新：前后台均只发布 `notification.badge`，不产出系统通知也不发声。
#[tokio::test(start_paused = true)]
async fn activity_badge_contribution_emits_only_badge_without_system_notification() {
    for foreground in [true, false] {
        let mut h = harness(true);
        h.reach.set_foreground(foreground);
        h.center.set_badge_contribution("ext.activity", 4).unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
        let mut badge_counts = Vec::new();
        let mut presented = Vec::new();
        while let Ok(event) = h.events.try_recv() {
            match event {
                SdkEvent::Notification(NotificationEvent::Badge { count }) => {
                    badge_counts.push(count);
                }
                SdkEvent::Notification(NotificationEvent::Present(presentation)) => {
                    presented.push(*presentation);
                }
                _ => {}
            }
        }
        assert_eq!(badge_counts, vec![4], "foreground={foreground}");
        assert!(
            presented.is_empty(),
            "badge-only activity must emit no system notification (foreground={foreground})"
        );
    }
}
