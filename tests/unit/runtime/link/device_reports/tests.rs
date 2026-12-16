use super::*;

fn unread(count: u32) -> Conversation {
    Conversation {
        conversation_id: format!("c{count}"),
        unread_count: count,
        ..Default::default()
    }
}

/// R7：角标是服务端的基线。读得太慢时沿用上次报的值，不报 0；读成了就用新值并记下。
#[tokio::test(start_paused = true)]
async fn a_slow_badge_read_reuses_the_last_reported_value() {
    let mut last = None;
    assert_eq!(
        unread_badge(async { Ok(vec![unread(3), unread(4)]) }, &mut last).await,
        7
    );
    assert_eq!(last, Some(7));

    let slow = std::future::pending::<crate::error::Result<Vec<Conversation>>>();
    assert_eq!(unread_badge(slow, &mut last).await, 7, "超时沿用上次的值");

    assert_eq!(
        unread_badge(async { Ok(vec![unread(2)]) }, &mut last).await,
        2
    );
    assert_eq!(last, Some(2));
}

/// 读失败时同样沿用上次的值；还没报过时不设时限，等这次读完再报。
#[tokio::test(start_paused = true)]
async fn the_first_badge_waits_for_the_read_and_a_failure_keeps_the_last_value() {
    let mut last = None;
    let late = async {
        tokio::time::sleep(BADGE_READ_CAP * 4).await;
        Ok(vec![unread(5)])
    };
    assert_eq!(
        unread_badge(late, &mut last).await,
        5,
        "第一次没有可沿用的值"
    );

    let failed = async {
        Err(crate::error::CoreSdkError::localized(
            crate::error::ErrorCode::DatabaseError,
            "locked",
        ))
    };
    assert_eq!(unread_badge(failed, &mut last).await, 5);
}

fn desktop() -> DeviceReach {
    DeviceReach::new(crate::runtime::link::ReachProfile::for_platform("pc"))
}

async fn returns_soon(future: impl Future<Output = ()> + Send) -> bool {
    timeout(Duration::from_millis(50), future).await.is_ok()
}

/// X5：送出的 ACTIVE 带的注意力过时了才重报。没送出过 ACTIVE 时不重报；报了在用而用户已经空闲、或报了
/// 空闲而用户又操作了，都重报。
#[tokio::test]
async fn an_active_report_is_repeated_when_the_attention_it_carried_goes_stale() {
    let reach = desktop();
    assert!(!returns_soon(attention_changed(&reach, None)).await);

    // 最近一次操作在很久以前：此刻空闲。
    reach.note_activity(0);
    assert!(reach.idle(now_millis()));
    assert!(
        returns_soon(attention_changed(&reach, Some(false))).await,
        "报的是在用"
    );

    // 报的是空闲：等到用户再操作。
    let reach = Arc::new(reach);
    let waiting = {
        let reach = reach.clone();
        tokio::spawn(async move { attention_changed(&reach, Some(true)).await })
    };
    tokio::task::yield_now().await;
    assert!(!waiting.is_finished());
    reach.note_activity(now_millis());
    timeout(Duration::from_secs(1), waiting)
        .await
        .expect("the activity ends the idle report")
        .unwrap();

    // 手机前台总是在用：报了在用就一直不重报。
    let phone = DeviceReach::new(crate::runtime::link::ReachProfile::for_platform("ios"));
    phone.note_activity(0);
    assert!(!returns_soon(attention_changed(&phone, Some(false))).await);
}
