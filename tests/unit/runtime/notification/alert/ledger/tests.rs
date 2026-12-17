use super::*;

/// 与服务端 `conversation_collapse_key` 同一算法：应用与会话之间的 0 字节让 ("a","bc") 与
/// ("ab","c") 不撞。
#[test]
fn the_collapse_id_matches_the_servers() {
    assert_eq!(
        conversation_collapse_id("app-a", "conv-1"),
        "c:c15c54f6b796e4f7cf3e7f64458b7f13"
    );
    assert_eq!(
        conversation_collapse_id("0", "c1"),
        "c:e9b5527ed1b01e066e19de950a2f9dbe"
    );
    assert_ne!(
        conversation_collapse_id("a", "bc"),
        conversation_collapse_id("ab", "c")
    );
}

/// 摘要通知的合并键与服务端 `device_digest_collapse_key` 同一算法：一台设备一个，`d:` 开头，
/// 不会与任何会话的键相同（向量由 SHA-256(应用 \0 用户 \0 设备) 算出）。
#[test]
fn the_digest_collapse_id_matches_the_servers() {
    assert_eq!(
        device_digest_collapse_id("0", "u1", "phone"),
        "d:ebbda6cf8210255b912dd4e080f1accf"
    );
    assert_eq!(
        device_digest_collapse_id("app-a", "alice", "device-1"),
        "d:f6455111428d265a9de84c3f92e4c97f"
    );
    assert_ne!(
        device_digest_collapse_id("0", "a", "bc"),
        device_digest_collapse_id("0", "ab", "c")
    );
    let ledger = AlertLedger::new();
    assert_eq!(ledger.digest_collapse_id("u1", "phone"), None);
    ledger.scope("0");
    assert_eq!(
        ledger.digest_collapse_id("u1", "phone").as_deref(),
        Some("d:ebbda6cf8210255b912dd4e080f1accf")
    );
}

/// 收件箱的每条通知各占一个合并键；与服务端 `push_policy` 测试里的向量逐字节相同。
#[test]
fn each_inbox_notice_has_its_own_collapse_id() {
    assert_eq!(alert_scope("conv-1", "m1"), "conv-1");
    assert_eq!(alert_scope("inbox:u1", "m1"), "inbox:u1#m1");
    assert_eq!(alert_scope("inbox:u1", " "), "inbox:u1");
    assert_eq!(
        conversation_collapse_id("0", &alert_scope("inbox:u1", "m1")),
        "c:40f63b98a6d190f01d6136d93dceb762"
    );
}

/// 同一合并键只在更大的 seq 上再提示一次；重复、乱序到达的不再响。
#[test]
fn an_alert_is_claimed_once_per_seq() {
    let ledger = AlertLedger::new();
    assert_eq!(ledger.claim_alert("c:1", 5, false), Ok(()));
    assert_eq!(
        ledger.claim_alert("c:1", 5, false),
        Err(AlertSkip::AlreadyAlerted)
    );
    assert_eq!(
        ledger.claim_alert("c:1", 4, false),
        Err(AlertSkip::AlreadyAlerted)
    );
    assert_eq!(ledger.claim_alert("c:1", 6, false), Ok(()));
    assert_eq!(
        ledger.claim_alert("c:2", 1, false),
        Ok(()),
        "别的会话不受影响"
    );
}

/// 撤回替换换的就是展示着的那条：相同 seq 放行，更新的通知已展示时不换。
#[test]
fn a_recall_replaces_the_alert_it_names() {
    let ledger = AlertLedger::new();
    ledger.claim_alert("c:1", 7, false).unwrap();
    assert_eq!(ledger.claim_alert("c:1", 7, true), Ok(()));
    assert_eq!(ledger.claim_alert("c:1", 6, true), Err(AlertSkip::Stale));
}

/// 清除不能清掉更新的通知；清过的一段再来提示也不再响。
#[test]
fn a_clear_never_hides_a_newer_alert() {
    let ledger = AlertLedger::new();
    ledger.claim_alert("c:1", 9, false).unwrap();
    assert_eq!(ledger.claim_clear("c:1", 8), Err(AlertSkip::Stale));
    assert_eq!(ledger.claim_clear("c:1", 9), Ok(()));
    assert_eq!(ledger.claim_alert("c:2", 3, false), Ok(()));
    assert_eq!(ledger.claim_clear("c:2", 5), Ok(()));
    assert_eq!(ledger.claim_alert("c:2", 4, false), Err(AlertSkip::Stale));
    assert_eq!(ledger.claim_alert("c:2", 6, false), Ok(()));
}

/// 链路上有意不响的消息按会话算出合并键记账：之后同一条的推送也不响。没定应用时不记；换了应用清空。
#[test]
fn silenced_link_messages_count_as_alerts() {
    let ledger = AlertLedger::new();
    ledger.note_silenced(&[("conv-1".to_owned(), 4)]);
    let collapse = conversation_collapse_id("app-a", "conv-1");
    assert_eq!(
        ledger.claim_alert(&collapse, 4, false),
        Ok(()),
        "应用未定，没有记账"
    );

    let ledger = AlertLedger::new();
    ledger.scope("app-a");
    ledger.note_silenced(&[("conv-1".to_owned(), 4), ("".to_owned(), 9)]);
    assert_eq!(
        ledger.claim_alert(&collapse, 4, false),
        Err(AlertSkip::AlreadyAlerted)
    );
    assert_eq!(ledger.claim_alert(&collapse, 5, false), Ok(()));

    ledger.scope("app-a");
    assert_eq!(
        ledger.claim_alert(&collapse, 5, false),
        Err(AlertSkip::AlreadyAlerted),
        "同一应用重复定下不清空"
    );
    ledger.scope("app-b");
    assert_eq!(
        ledger.claim_alert(&collapse, 5, false),
        Ok(()),
        "换了应用清空"
    );
}

/// 还没清除的只剩提示过而清除没盖过的那些。
#[test]
fn uncleared_lists_alerts_not_yet_cleared() {
    let ledger = AlertLedger::new();
    ledger.claim_alert("c:1", 4, false).unwrap();
    ledger.claim_alert("c:2", 6, false).unwrap();
    ledger.claim_clear("c:2", 6).unwrap();
    assert_eq!(ledger.uncleared(), vec![("c:1".to_owned(), 4)]);
}

/// 合并键按定下的应用算；没定应用时算不出来。
#[test]
fn the_collapse_id_follows_the_scoped_app() {
    let ledger = AlertLedger::new();
    assert_eq!(ledger.collapse_id("conv-1"), None);
    ledger.scope("app-a");
    assert_eq!(
        ledger.collapse_id("conv-1").as_deref(),
        Some("c:c15c54f6b796e4f7cf3e7f64458b7f13")
    );
}

/// 有上限：满了淘汰最久没碰过的，最近碰过的留着。
#[test]
fn the_ledger_is_bounded() {
    let ledger = AlertLedger::new();
    for i in 0..ALERT_LEDGER_CAPACITY {
        ledger.claim_alert(&format!("c:{i}"), 1, false).unwrap();
    }
    // 碰一下最早的那个，它就不再是最久没用的。
    assert_eq!(
        ledger.claim_alert("c:0", 1, false),
        Err(AlertSkip::AlreadyAlerted)
    );
    ledger.claim_alert("c:new", 1, false).unwrap();
    assert_eq!(ledger.lock().marks.len(), ALERT_LEDGER_CAPACITY);
    assert_eq!(
        ledger.claim_alert("c:0", 1, false),
        Err(AlertSkip::AlreadyAlerted)
    );
    assert_eq!(ledger.claim_alert("c:1", 1, false), Ok(()), "c:1 已被淘汰");
}
