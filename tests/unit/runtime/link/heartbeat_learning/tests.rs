use super::*;

const POLICY: u32 = 120;

fn net(hint: &str) -> NetPrint {
    NetPrint::from_parts(Some("cellular"), Some(hint))
}

fn policy_heartbeat() -> LinkHeartbeat {
    LinkHeartbeat::default()
}

/// 上限取 540 秒与服务端在 CONNECT_ACK 里声明的心跳上限中较小的那个；没声明（旧服务端）时 240 秒。
#[test]
fn the_upper_bound_follows_the_server_cap_and_defaults_to_240() {
    assert_eq!(upper_bound_sec(None), 240);
    assert_eq!(upper_bound_sec(Some(600)), 540);
    assert_eq!(upper_bound_sec(Some(300)), 300);
}

/// 连续 3 次成功拉长 30 秒，一直到上限；没学过的网从策略的后台间隔起步。
#[test]
fn three_answered_beats_extend_the_interval_up_to_the_bound() {
    let learning = HeartbeatLearning::default();
    let mut trial = HeartbeatTrial::default();
    let heartbeat = learned_heartbeat(&learning, policy_heartbeat(), net("460-01"), 0);
    assert_eq!(heartbeat.background_interval, Duration::from_secs(120));
    trial.begin(
        1,
        net("460-01"),
        heartbeat,
        Duration::from_secs(5),
        POLICY,
        Some(HARD_CAP_SEC),
        0,
    );
    assert_eq!(trial.on_beat(&learning, 1, 1), Some(BeatOutcome::Counted));
    assert_eq!(trial.on_beat(&learning, 1, 2), Some(BeatOutcome::Counted));
    let Some(BeatOutcome::Retune(retuned)) = trial.on_beat(&learning, 1, 3) else {
        panic!("the third beat extends the interval");
    };
    assert_eq!(retuned.background_interval, Duration::from_secs(150));
    assert_eq!(retuned.interval, heartbeat.interval, "前台间隔不动");
    assert_eq!(retuned.timeout, heartbeat.timeout, "判死超时不动");
    assert!(retuned.timeout >= retuned.interval * 2);
    assert!(retuned.background_interval >= retuned.interval);
    for beat in 0..200 {
        trial.on_beat(&learning, 1, 10 + beat);
    }
    assert_eq!(trial.interval_sec(), Some(540));
    assert_eq!(
        learning.interval_for(net("460-01"), POLICY, HARD_CAP_SEC, 1_000),
        540
    );
    assert_eq!(
        trial.on_beat(&learning, 2, 2_000),
        None,
        "别的连接的心跳不算"
    );
}

/// 建连时按 540 秒取学到的值；收到 CONNECT_ACK 后退到这条连接的上限（旧服务端 240 秒），之后在这条
/// 连接上不再超过它，也不改这张网在别的服务端上学到的值。
#[test]
fn a_link_is_held_to_its_server_cap() {
    let learning = HeartbeatLearning::default();
    let wifi = net("cap");
    learning.extend(wifi, POLICY, 360, HARD_CAP_SEC, 0);
    let heartbeat = learned_heartbeat(&learning, policy_heartbeat(), wifi, 1);
    assert_eq!(heartbeat.background_interval, Duration::from_secs(390));

    let mut trial = HeartbeatTrial::default();
    let probe = Duration::from_secs(5);
    let capped = trial
        .begin(
            1,
            wifi,
            heartbeat,
            probe,
            POLICY,
            Some(upper_bound_sec(None)),
            2,
        )
        .expect("an old server caps the link at 240 s");
    assert_eq!(capped.background_interval, Duration::from_secs(240));
    assert_eq!(capped.interval, heartbeat.interval, "前台间隔不动");
    for beat in 0..9 {
        assert_eq!(
            trial.on_beat(&learning, 1, 3 + beat),
            Some(BeatOutcome::Counted)
        );
    }
    assert_eq!(trial.interval_sec(), Some(240));
    assert_eq!(learning.interval_for(wifi, POLICY, HARD_CAP_SEC, 20), 390);

    let upper = Some(upper_bound_sec(Some(600)));
    assert_eq!(
        trial.begin(2, wifi, heartbeat, probe, POLICY, upper, 30),
        None
    );
    assert_eq!(trial.interval_sec(), Some(390));
}

/// QUIC 链路不学：后台用策略的后台间隔，心跳、断连、换网都不动学习表。
#[test]
fn a_link_that_does_not_learn_keeps_the_policy_interval() {
    let learning = HeartbeatLearning::default();
    let wifi = net("quic");
    learning.extend(wifi, POLICY, 360, HARD_CAP_SEC, 0);
    let heartbeat = learned_heartbeat(&learning, policy_heartbeat(), wifi, 1);
    let mut trial = HeartbeatTrial::default();
    let policy = trial
        .begin(1, wifi, heartbeat, Duration::from_secs(5), POLICY, None, 2)
        .expect("back to the policy interval");
    assert_eq!(
        policy.background_interval,
        Duration::from_secs(u64::from(POLICY))
    );
    for beat in 0..6 {
        assert_eq!(trial.on_beat(&learning, 1, 3 + beat), None);
    }
    assert_eq!(trial.on_idle_death(&learning, 1, 240_000, 240_000), None);
    assert_eq!(trial.on_network(&learning, net("other"), 10), None);
    assert_eq!(learning.interval_for(wifi, POLICY, HARD_CAP_SEC, 20), 390);
    assert_eq!(trial.heartbeat(), Some(policy));
}

/// 空闲时在 I 上死了：上限 I − 30 秒，退到它，之后不再超过；不低于策略的后台间隔。
#[test]
fn an_idle_death_sets_a_ceiling_one_step_below() {
    let learning = HeartbeatLearning::default();
    let wifi = net("192.168.1");
    let mut trial = HeartbeatTrial::default();
    let mut heartbeat = policy_heartbeat();
    heartbeat.background_interval = Duration::from_secs(240);
    trial.begin(
        7,
        wifi,
        heartbeat,
        Duration::from_secs(5),
        POLICY,
        Some(HARD_CAP_SEC),
        0,
    );
    let interval_ms = 240_000;
    assert_eq!(
        trial.on_idle_death(&learning, 7, interval_ms, interval_ms * 2),
        Some(210)
    );
    assert_eq!(learning.interval_for(wifi, POLICY, HARD_CAP_SEC, 1), 210);
    assert_eq!(
        extended_sec(210, POLICY, HARD_CAP_SEC, Some(210)),
        None,
        "不再超过死过的上限"
    );
    assert_eq!(
        ceiling_after_death(120, POLICY, None),
        POLICY,
        "不低于策略的后台间隔"
    );
    assert_eq!(
        ceiling_after_death(300, POLICY, Some(180)),
        180,
        "不高于以前的上限"
    );
}

const DAY_MS: i64 = 24 * 60 * 60 * 1_000;

/// 死过的上限只管 7 天：到期作废，这张网退回策略的后台间隔，从那里重新探，能越过以前的上限。
#[test]
fn a_ceiling_expires_after_seven_days() {
    let learning = HeartbeatLearning::default();
    let wifi = net("wifi-1");
    let learned_at = 1_000;
    assert_eq!(learning.died_at(wifi, POLICY, 240, learned_at), 210);
    assert_eq!(
        learning.interval_for(wifi, POLICY, HARD_CAP_SEC, learned_at + 7 * DAY_MS - 1),
        210
    );
    assert_eq!(
        learning.extend(wifi, POLICY, 210, HARD_CAP_SEC, learned_at + 7 * DAY_MS - 1),
        None,
        "7 天之内照样不越过上限"
    );
    assert_eq!(
        learning.interval_for(wifi, POLICY, HARD_CAP_SEC, learned_at + 7 * DAY_MS),
        POLICY,
        "到期作废，从策略的后台间隔重新探"
    );
    let mut current = POLICY;
    let mut now = learned_at + 7 * DAY_MS;
    while let Some(next) = learning.extend(wifi, POLICY, current, HARD_CAP_SEC, now) {
        current = next;
        now += 1;
    }
    assert_eq!(current, HARD_CAP_SEC, "作废之后能越过以前的上限");
}

/// 时钟往回拨了 7 天以上，上限同样作废，不会被卡住。
#[test]
fn a_ceiling_from_the_far_future_expires_too() {
    let learning = HeartbeatLearning::default();
    let wifi = net("wifi-2");
    learning.died_at(wifi, POLICY, 300, 30 * DAY_MS);
    assert_eq!(
        learning.interval_for(wifi, POLICY, HARD_CAP_SEC, 30 * DAY_MS - DAY_MS),
        270
    );
    assert_eq!(
        learning.interval_for(wifi, POLICY, HARD_CAP_SEC, 30 * DAY_MS - 8 * DAY_MS),
        POLICY
    );
}

/// 连接还在而上限到期：下一次拉长时这条连接也退回策略的后台间隔，从头再探。
#[test]
fn a_live_link_restarts_from_the_policy_interval_when_its_ceiling_expires() {
    let learning = HeartbeatLearning::default();
    let wifi = net("wifi-3");
    learning.died_at(wifi, POLICY, 240, 0);
    let mut trial = HeartbeatTrial::default();
    let heartbeat = learned_heartbeat(&learning, policy_heartbeat(), wifi, 1);
    assert_eq!(heartbeat.background_interval, Duration::from_secs(210));
    trial.begin(
        1,
        wifi,
        heartbeat,
        Duration::from_secs(5),
        POLICY,
        Some(HARD_CAP_SEC),
        1,
    );
    let later = 7 * DAY_MS;
    trial.on_beat(&learning, 1, later);
    trial.on_beat(&learning, 1, later + 1);
    let Some(BeatOutcome::Retune(retuned)) = trial.on_beat(&learning, 1, later + 2) else {
        panic!("the expired ceiling sends the link back to the policy interval");
    };
    assert_eq!(
        retuned.background_interval,
        Duration::from_secs(u64::from(POLICY))
    );
    assert_eq!(
        learning.interval_for(wifi, POLICY, HARD_CAP_SEC, later + 3),
        POLICY
    );
}

/// 新的一次死亡重新记时刻：上限从那次起再管 7 天。
#[test]
fn a_new_death_restarts_the_seven_days() {
    let learning = HeartbeatLearning::default();
    let wifi = net("wifi-4");
    learning.died_at(wifi, POLICY, 300, 0);
    assert_eq!(learning.died_at(wifi, POLICY, 270, 6 * DAY_MS), 240);
    assert_eq!(
        learning.interval_for(wifi, POLICY, HARD_CAP_SEC, 12 * DAY_MS),
        240
    );
    assert_eq!(
        learning.interval_for(wifi, POLICY, HARD_CAP_SEC, 13 * DAY_MS),
        POLICY
    );
}

/// 冻结过（沉默远超两个间隔加超时）或丢之前还有业务数据：说明不了间隔，不记。
#[test]
fn deaths_that_say_nothing_about_the_interval_are_ignored() {
    let learning = HeartbeatLearning::default();
    let mut trial = HeartbeatTrial::default();
    trial.begin(
        1,
        net("a"),
        policy_heartbeat(),
        Duration::from_secs(5),
        POLICY,
        Some(HARD_CAP_SEC),
        0,
    );
    assert_eq!(
        trial.on_idle_death(&learning, 1, 3_600_000, 3_600_000),
        None
    );
    assert_eq!(trial.on_idle_death(&learning, 1, 1_000, 200_000), None);
    assert_eq!(trial.on_idle_death(&learning, 2, 200_000, 200_000), None);
    assert_eq!(
        learning.interval_for(net("a"), POLICY, HARD_CAP_SEC, 1),
        POLICY
    );
}

/// 指纹未知时不学：所有网络共用这个桶。
#[test]
fn an_unknown_network_is_not_learned() {
    let learning = HeartbeatLearning::default();
    assert_eq!(
        learning.extend(NetPrint::UNKNOWN, POLICY, POLICY, HARD_CAP_SEC, 0),
        None
    );
    assert_eq!(learning.died_at(NetPrint::UNKNOWN, POLICY, 300, 0), POLICY);
    assert_eq!(
        learning.interval_for(NetPrint::UNKNOWN, POLICY, HARD_CAP_SEC, 0),
        POLICY
    );
}

/// 表最多 64 张网，满了淘汰最久没用的。
#[test]
fn the_table_keeps_the_64_most_recently_used_networks() {
    let learning = HeartbeatLearning::default();
    for index in 0..70 {
        learning.extend(
            net(&format!("net-{index}")),
            POLICY,
            POLICY,
            HARD_CAP_SEC,
            index,
        );
    }
    assert_eq!(learning.table().len(), MAX_NETWORKS);
    assert_eq!(
        learning.interval_for(net("net-0"), POLICY, HARD_CAP_SEC, 100),
        POLICY,
        "最早的被淘汰"
    );
    assert_eq!(
        learning.interval_for(net("net-69"), POLICY, HARD_CAP_SEC, 100),
        150
    );
}

/// 网络变了而连接还在：换上新网络学到的间隔，计数从头来。
#[test]
fn a_network_change_retunes_the_live_link() {
    let learning = HeartbeatLearning::default();
    learning.extend(net("b"), POLICY, 270, HARD_CAP_SEC, 0);
    let mut trial = HeartbeatTrial::default();
    trial.begin(
        1,
        net("a"),
        policy_heartbeat(),
        Duration::from_secs(5),
        POLICY,
        Some(HARD_CAP_SEC),
        0,
    );
    let retuned = trial.on_network(&learning, net("b"), 10).expect("retuned");
    assert_eq!(retuned.background_interval, Duration::from_secs(300));
    assert_eq!(trial.on_network(&learning, net("b"), 20), None);
}

/// 落盘再读回来：学到的间隔、上限与学到上限的时刻都在。
#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
async fn the_table_survives_a_restart() {
    let root = std::env::temp_dir().join(format!("flare-hb-{}", uuid::Uuid::new_v4()));
    let learning = HeartbeatLearning::default();
    learning.persist_under(&root);
    learning.extend(net("c"), POLICY, 180, HARD_CAP_SEC, 1);
    learning.died_at(net("d"), POLICY, 300, 2);
    learning.persist_pending().await;
    let reloaded = HeartbeatLearning::default();
    reloaded.persist_under(&root);
    assert_eq!(
        reloaded.interval_for(net("c"), POLICY, HARD_CAP_SEC, 3),
        210
    );
    assert_eq!(
        reloaded.interval_for(net("d"), POLICY, HARD_CAP_SEC, 3),
        270
    );
    assert_eq!(
        reloaded
            .table()
            .get(&net("d"))
            .and_then(|learned| learned.ceiling),
        Some(Ceiling {
            sec: 270,
            learned_ms: 2
        })
    );
    assert_eq!(
        reloaded.interval_for(net("d"), POLICY, HARD_CAP_SEC, 2 + 7 * DAY_MS),
        POLICY,
        "读回来的上限照样按学到的时刻作废"
    );
    reloaded.persist_pending().await;
    let again = HeartbeatLearning::default();
    again.persist_under(&root);
    assert_eq!(
        again
            .table()
            .get(&net("d"))
            .and_then(|learned| learned.ceiling),
        None,
        "作废写回了"
    );
    let _ = std::fs::remove_dir_all(&root);
}
