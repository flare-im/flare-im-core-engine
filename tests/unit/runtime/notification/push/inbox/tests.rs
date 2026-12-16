use super::*;
use crate::domain::Conversation;
use crate::domain::ConversationWriter;
use crate::infrastructure::persistence::memory_im::MemoryConversationStore;
use crate::runtime::notification::conversation_collapse_id;

fn payload(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

/// 一条普通的新消息推送：alice、应用 0、会话 c1、seq 5。
fn loud(seq: &str) -> BTreeMap<String, String> {
    payload(&[
        ("uid", "alice"),
        ("app_id", "0"),
        ("conversation_id", "c1"),
        ("message_id", "m5"),
        ("seq", seq),
        ("collapse_id", "c:0123456789abcdef0123456789abcdef"),
        ("thread_id", "c:0123456789abcdef0123456789abcdef"),
        ("disposition", "loud"),
        ("alert_class", "normal"),
        ("count", "2"),
        ("badge", "7"),
        ("title", "Bob"),
        ("body", "hello"),
        ("sound", "1"),
    ])
}

fn with(mut payload: BTreeMap<String, String>, key: &str, value: &str) -> BTreeMap<String, String> {
    payload.insert(key.to_owned(), value.to_owned());
    payload
}

#[test]
fn switches_preserve_vibration_without_sound_and_suppress_quiet_replacements() {
    let data = with(with(loud("5"), "sound", "0"), "vibrate", "1");
    for (mode, vibrate) in [("loud", true), ("quiet", false)] {
        let message = with(data.clone(), "disposition", mode);
        let result = decided(&message, &AlertLedger::new(), None, false);
        let shown = result.presentation.unwrap();
        assert!(!shown.sound);
        assert_eq!(shown.vibrate, vibrate);
    }
    assert!(RemotePayload::parse(&with(data, "vibrate", "bad")).is_none());
}

fn decided(
    payload: &BTreeMap<String, String>,
    alerts: &AlertLedger,
    read_seq: Option<u64>,
    foreground: bool,
) -> RemoteMessageOutcome {
    decide(
        &RemotePayload::parse(payload).expect("well-formed payload"),
        alerts,
        read_seq,
        foreground,
    )
}

/// 新消息：展示系统通知并响铃，字段原样带出；同一条再来一次不再响。
#[test]
fn a_loud_push_is_presented_once() {
    let alerts = AlertLedger::new();
    let first = decided(&loud("5"), &alerts, None, false);
    assert_eq!(first.action, "present");
    assert_eq!(first.badge, Some(7));
    assert!(first.clear_collapse_ids.is_empty());
    let shown = first.presentation.expect("a presentation");
    assert_eq!(shown.collapse_id, "c:0123456789abcdef0123456789abcdef");
    assert_eq!(shown.thread_id, shown.collapse_id);
    assert_eq!(shown.conversation_id, "c1");
    assert_eq!(shown.message_id, "m5");
    assert_eq!(shown.seq, 5);
    assert_eq!(
        (shown.title.as_str(), shown.body.as_str()),
        ("Bob", "hello")
    );
    assert_eq!(shown.count, 2);
    assert!(shown.sound);
    assert_eq!(shown.channel, "messages");
    assert_eq!(shown.surface, "system");

    let again = decided(&loud("5"), &alerts, None, false);
    assert_eq!(again.action, "ignore");
    assert_eq!(again.reason.as_deref(), Some("alreadyAlerted"));
    assert_eq!(again.badge, Some(7), "角标照样带出");
    assert_eq!(
        decided(&loud("4"), &alerts, None, false).reason.as_deref(),
        Some("alreadyAlerted"),
        "乱序到达的旧推送不再响"
    );
    assert_eq!(decided(&loud("6"), &alerts, None, true).action, "present");
}

/// 链路上本进程有意不响的那条（免打扰、正在看），推送再来也不响。
#[test]
fn an_alert_the_link_silenced_is_not_repeated() {
    let alerts = AlertLedger::new();
    alerts.scope("0");
    alerts.note_silenced(&[("c1".to_owned(), 5)]);
    let payload = with(
        loud("5"),
        "collapse_id",
        &conversation_collapse_id("0", "c1"),
    );
    let outcome = decided(&payload, &alerts, None, true);
    assert_eq!(outcome.action, "ignore");
    assert_eq!(outcome.reason.as_deref(), Some("alreadyAlerted"));
}

/// 处置到动作：loud / digest 展示，quiet / recall_replace 静默替换，clear 清除，badge_only 只改角标。
/// 静默替换不响；前台展示在应用内。
#[test]
fn dispositions_map_onto_actions() {
    for (disposition, action) in [
        ("loud", "present"),
        ("digest", "present"),
        ("quiet", "update"),
        ("recall_replace", "update"),
        ("clear", "clear"),
        ("badge_only", "badgeOnly"),
    ] {
        let alerts = AlertLedger::new();
        let outcome = decided(
            &with(loud("5"), "disposition", disposition),
            &alerts,
            None,
            true,
        );
        assert_eq!(outcome.action, action, "{disposition}");
        match action {
            "present" | "update" => {
                let shown = outcome.presentation.expect("a presentation");
                assert_eq!(shown.sound, action == "present", "{disposition}");
                assert_eq!(shown.surface, "inApp", "{disposition}");
            }
            "clear" => {
                assert!(outcome.presentation.is_none());
                assert_eq!(
                    outcome.clear_collapse_ids,
                    vec!["c:0123456789abcdef0123456789abcdef".to_owned()]
                );
            }
            _ => {
                assert!(outcome.presentation.is_none());
                assert!(outcome.clear_collapse_ids.is_empty());
                assert_eq!(outcome.badge, Some(7));
            }
        }
    }
}

/// 服务端的摘要：设备级合并键，不带会话与 seq。照样展示并响；再来一条同键的覆盖旧的，不被台账
/// 当成重复或过时；没有会话可去，点开只回到应用。
#[test]
fn a_server_digest_without_conversation_or_seq_is_presented() {
    let digest = payload(&[
        ("uid", "alice"),
        ("app_id", "0"),
        ("message_id", "m9"),
        ("collapse_id", "d:0123456789abcdef0123456789abcdef"),
        ("thread_id", "d:0123456789abcdef0123456789abcdef"),
        ("disposition", "digest"),
        ("alert_class", "normal"),
        ("count", "12"),
        ("badge", "30"),
        ("title", "Flare"),
        ("body", "3 conversations, 12 new messages"),
        ("sound", "1"),
    ]);
    let alerts = AlertLedger::new();
    let first = decided(&digest, &alerts, None, false);
    assert_eq!(first.action, "present");
    assert_eq!(first.badge, Some(30));
    let shown = first.presentation.expect("a presentation");
    assert_eq!(shown.conversation_id, "");
    assert_eq!(shown.seq, 0);
    assert_eq!(shown.count, 12);
    assert!(shown.sound);
    assert_eq!(shown.surface, "system");

    let next = decided(&with(digest.clone(), "count", "15"), &alerts, None, false);
    assert_eq!(
        next.action, "present",
        "a later digest replaces the shown one"
    );
    assert_eq!(next.presentation.expect("a presentation").count, 15);

    let tap = resolve_tap(Some(("alice", "0")), &digest);
    assert!(
        tap.conversation_id.is_none(),
        "a digest has no conversation to open"
    );
}

/// 只有摘要和只改角标的可以不带会话；其余处置缺会话仍按 malformed 忽略。
#[test]
fn only_conversation_spanning_dispositions_may_omit_the_conversation() {
    let mut without = loud("5");
    without.remove("conversation_id");
    assert!(RemotePayload::parse(&without).is_none());
    assert!(RemotePayload::parse(&with(without.clone(), "disposition", "badge_only")).is_some());
    let mut digest = with(without, "disposition", "digest");
    digest.remove("seq");
    assert!(RemotePayload::parse(&digest).is_some());
}

/// 渠道：@我与紧急各自的渠道优先；静默更新走安静渠道；其余是普通消息。
#[test]
fn alert_classes_map_onto_channels() {
    for (class, disposition, channel) in [
        ("mention", "loud", "mentions"),
        ("mention", "quiet", "mentions"),
        ("urgent", "loud", "urgent"),
        ("normal", "quiet", "quiet"),
        ("silent", "quiet", "quiet"),
        ("normal", "loud", "messages"),
        ("none", "digest", "messages"),
        ("normal", "recall_replace", "messages"),
    ] {
        let alerts = AlertLedger::new();
        let payload = with(
            with(loud("5"), "alert_class", class),
            "disposition",
            disposition,
        );
        let shown = decided(&payload, &alerts, None, false)
            .presentation
            .expect("a presentation");
        assert_eq!(shown.channel, channel, "{class} {disposition}");
    }
}

/// 本地已读覆盖了 seq：改为清除。展示着的已是已读之后的新消息时不清（过时）。
#[test]
fn local_read_state_turns_an_alert_into_a_clear() {
    let alerts = AlertLedger::new();
    let outcome = decided(&loud("5"), &alerts, Some(5), false);
    assert_eq!(outcome.action, "clear");
    assert_eq!(
        outcome.clear_collapse_ids,
        vec!["c:0123456789abcdef0123456789abcdef".to_owned()]
    );
    assert_eq!(
        decided(&loud("6"), &alerts, Some(5), false).action,
        "present"
    );

    let alerts = AlertLedger::new();
    decided(&loud("9"), &alerts, None, false);
    let outcome = decided(&loud("5"), &alerts, Some(6), false);
    assert_eq!(outcome.action, "ignore");
    assert_eq!(outcome.reason.as_deref(), Some("stale"));
}

/// 清除不撤更新的通知；撤回替换换的就是展示着的那条。
#[test]
fn clears_and_recalls_respect_newer_alerts() {
    let alerts = AlertLedger::new();
    decided(&loud("9"), &alerts, None, false);
    let clear = decided(
        &with(loud("8"), "disposition", "clear"),
        &alerts,
        None,
        false,
    );
    assert_eq!(clear.reason.as_deref(), Some("stale"));
    let recall = decided(
        &with(loud("9"), "disposition", "recall_replace"),
        &alerts,
        None,
        false,
    );
    assert_eq!(recall.action, "update");
    assert_eq!(
        decided(
            &with(loud("9"), "disposition", "clear"),
            &alerts,
            None,
            false
        )
        .action,
        "clear"
    );
    assert_eq!(
        decided(&loud("9"), &alerts, None, false).reason.as_deref(),
        Some("stale"),
        "清过的一段不再提示"
    );
}

/// 缺必需的键、值认不得的载荷按 malformed 忽略；只改角标的可以不带 seq；认不得的键不管。
#[test]
fn malformed_payloads_are_rejected() {
    for key in [
        "uid",
        "app_id",
        "conversation_id",
        "collapse_id",
        "disposition",
        "seq",
    ] {
        let mut broken = loud("5");
        broken.remove(key);
        assert!(RemotePayload::parse(&broken).is_none(), "without {key}");
    }
    for (key, value) in [
        ("seq", "x"),
        ("seq", "0"),
        ("disposition", "shout"),
        ("alert_class", "loudest"),
        ("count", "-1"),
        ("badge", "many"),
        ("sound", "yes"),
        ("collapse_id", "c: 1"),
    ] {
        assert!(
            RemotePayload::parse(&with(loud("5"), key, value)).is_none(),
            "{key}={value}"
        );
    }
    let mut badge_only = with(loud("5"), "disposition", "badge_only");
    badge_only.remove("seq");
    assert!(RemotePayload::parse(&badge_only).is_some());

    let extra = with(loud("5"), "aps", "{}");
    let parsed = RemotePayload::parse(&extra).expect("extra keys");
    assert_eq!(parsed.count, 2);
    let mut minimal = loud("5");
    for key in [
        "message_id",
        "thread_id",
        "alert_class",
        "count",
        "badge",
        "title",
        "body",
        "sound",
    ] {
        minimal.remove(key);
    }
    let parsed = RemotePayload::parse(&minimal).expect("optional keys");
    assert_eq!(parsed.count, 1);
    assert_eq!(parsed.thread_id, parsed.collapse_id);
    assert_eq!(parsed.alert_class, AlertClass::Normal);
    assert!(!parsed.sound);
    assert_eq!(parsed.badge, None);
    assert_eq!(
        RemotePayload::parse(&with(loud("5"), "count", "0"))
            .expect("count")
            .count,
        1,
        "条数至少 1"
    );
}

/// 账号：用户与应用都要对上；应用按同样的规则规整（空与 default 即 0）。
#[test]
fn payloads_are_matched_to_the_account() {
    let parsed = |payload: &BTreeMap<String, String>| {
        RemotePayload::parse(payload)
            .expect("well-formed")
            .owned_by("alice", "0")
    };
    assert!(parsed(&loud("5")));
    assert!(parsed(&with(loud("5"), "app_id", "default")));
    assert!(!parsed(&with(loud("5"), "uid", "bob")));
    assert!(!parsed(&with(loud("5"), "app_id", "t2")));
}

/// 点开通知：当前账号的给出会话、消息与 seq；别的账号、没有登录的什么都不给。
#[test]
fn a_tap_resolves_only_for_the_current_account() {
    let tapped = resolve_tap(Some(("alice", "0")), &loud("5"));
    assert_eq!(
        tapped,
        NotificationTapResult {
            conversation_id: Some("c1".into()),
            message_id: Some("m5".into()),
            seq: Some(5),
            route: None,
        }
    );
    let catch_up = resolve_tap(
        Some(("alice", "0")),
        &with(with(loud("5"), "message_id", ""), "seq", "0"),
    );
    assert_eq!(catch_up.conversation_id.as_deref(), Some("c1"));
    assert_eq!(catch_up.message_id, None);
    assert_eq!(catch_up.seq, None);
    assert_eq!(
        resolve_tap(Some(("bob", "0")), &loud("5")),
        NotificationTapResult::default()
    );
    assert_eq!(
        resolve_tap(None, &loud("5")),
        NotificationTapResult::default()
    );
    assert_eq!(
        serde_json::to_value(NotificationTapResult::default()).unwrap(),
        serde_json::json!({})
    );
}

/// 已读进度从本地会话库读；本地没有这个会话就当没有。
#[tokio::test]
async fn the_read_state_comes_from_the_local_store() {
    let store = MemoryConversationStore::new();
    let conversation = Conversation {
        conversation_id: "c1".into(),
        last_read_seq: 8,
        ..Conversation::default()
    };
    store.save_one(&conversation).await.unwrap();
    assert_eq!(local_read_seq(&store, "c1").await, Some(8));
    assert_eq!(local_read_seq(&store, "c2").await, None);
}

/// 没有登录、载荷认不得、通道不对：不碰台账，直接答复。
#[tokio::test]
async fn the_inbox_needs_a_session_and_a_known_provider() {
    let inbox = PushInbox::default();
    let request = |provider: &str, payload: BTreeMap<String, String>| HandleRemoteMessageRequest {
        provider: provider.into(),
        payload,
        budget_ms: Some(8_000),
    };
    let outcome = inbox
        .handle(request("fcm", loud("5")), false)
        .await
        .unwrap();
    assert_eq!(outcome, ignored("notLoggedIn", None));
    let mut broken = loud("5");
    broken.remove("uid");
    let outcome = inbox.handle(request("apns", broken), false).await.unwrap();
    assert_eq!(outcome, ignored("malformed", None));
    assert!(
        inbox
            .handle(request("webpush", loud("5")), false)
            .await
            .is_err()
    );
    assert_eq!(
        inbox
            .resolve_tap(&ResolveNotificationTapRequest { payload: loud("5") })
            .unwrap(),
        NotificationTapResult::default()
    );
}

/// 线上的形状：驼峰键，空的可选项不出现，clearCollapseIds 总在。
#[test]
fn outcomes_serialize_in_camel_case() {
    let value = serde_json::to_value(ignored("stale", Some(3))).unwrap();
    assert_eq!(
        value,
        serde_json::json!({"action": "ignore", "clearCollapseIds": [], "badge": 3, "reason": "stale"})
    );
    let alerts = AlertLedger::new();
    let value = serde_json::to_value(decided(&loud("5"), &alerts, None, false)).unwrap();
    let shown = &value["presentation"];
    for key in [
        "collapseId",
        "threadId",
        "conversationId",
        "messageId",
        "seq",
        "title",
        "body",
        "count",
        "sound",
        "channel",
        "surface",
    ] {
        assert!(shown.get(key).is_some(), "{key}");
    }
    let request: HandleRemoteMessageRequest = serde_json::from_value(serde_json::json!({
        "provider": "fcm", "payload": {"uid": "alice"}, "budgetMs": 8000
    }))
    .unwrap();
    assert_eq!(request.budget_ms, Some(8_000));
    assert!(
        serde_json::from_value::<HandleRemoteMessageRequest>(serde_json::json!({
            "provider": "fcm", "payload": {}, "budget": 1
        }))
        .is_err()
    );
}

/// 收件箱里的一条个人通知（业务申请之类）：没有 seq，合并键按消息，带 route。
fn notice(message_id: &str) -> BTreeMap<String, String> {
    let collapse = conversation_collapse_id("0", &format!("inbox:alice#{message_id}"));
    payload(&[
        ("uid", "alice"),
        ("app_id", "0"),
        ("conversation_id", "inbox:alice"),
        ("message_id", message_id),
        ("collapse_id", collapse.as_str()),
        ("thread_id", collapse.as_str()),
        ("disposition", "loud"),
        ("alert_class", "normal"),
        ("title", "新申请"),
        ("body", "有一条新的申请"),
        ("sound", "1"),
        ("route", "acme:requests"),
        ("kind", "notice"),
    ])
}

/// I5：收件箱通知没有 seq 也能展示；它不是会话（会话 id 为空），点开去哪由 route 说；同一条只响一次，
/// 另一条各有各的合并键，互不替换。
#[test]
fn an_inbox_notice_is_presented_once_with_its_route() {
    let alerts = AlertLedger::new();
    let first = decided(&notice("n1"), &alerts, None, false);
    assert_eq!(first.action, "present");
    let shown = first.presentation.expect("a presentation");
    assert_eq!(shown.conversation_id, "");
    assert_eq!(shown.message_id, "n1");
    assert_eq!(shown.seq, 0);
    assert_eq!(shown.route.as_deref(), Some("acme:requests"));
    assert_eq!(
        decided(&notice("n1"), &alerts, None, false)
            .reason
            .as_deref(),
        Some("alreadyAlerted")
    );
    let second = decided(&notice("n2"), &alerts, None, false);
    assert_eq!(second.action, "present");
    assert_ne!(second.presentation.unwrap().collapse_id, shown.collapse_id);
    // 本地已读进度与收件箱无关。
    assert_eq!(
        decided(&notice("n3"), &alerts, Some(99), false).action,
        "present"
    );
    // 普通会话的推送照旧要有 seq；收件箱的要有消息 ID。
    assert!(RemotePayload::parse(&with(loud("5"), "seq", "0")).is_none());
    assert!(RemotePayload::parse(&with(notice("n4"), "message_id", "")).is_none());
    // 普通会话的推送带 route 也原样给出，没有 route 时为空。
    let routed = decided(
        &with(loud("6"), "route", "plugin:acme/orders"),
        &AlertLedger::new(),
        None,
        false,
    );
    assert_eq!(
        routed.presentation.unwrap().route.as_deref(),
        Some("plugin:acme/orders")
    );
    let plain = decided(&loud("7"), &AlertLedger::new(), None, false);
    assert_eq!(plain.presentation.unwrap().route, None);
}

/// 点开收件箱通知：没有会话可开，只给消息与 route；别的账号照旧什么都不给。
#[test]
fn a_tapped_inbox_notice_yields_its_route_not_a_conversation() {
    assert_eq!(
        resolve_tap(Some(("alice", "0")), &notice("n1")),
        NotificationTapResult {
            conversation_id: None,
            message_id: Some("n1".into()),
            seq: None,
            route: Some("acme:requests".into()),
        }
    );
    assert_eq!(
        resolve_tap(Some(("bob", "0")), &notice("n1")),
        NotificationTapResult::default()
    );
    let routed = resolve_tap(
        Some(("alice", "0")),
        &with(loud("5"), "route", "acme:devices"),
    );
    assert_eq!(routed.conversation_id.as_deref(), Some("c1"));
    assert_eq!(routed.route.as_deref(), Some("acme:devices"));
}
