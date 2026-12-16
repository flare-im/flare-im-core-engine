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
