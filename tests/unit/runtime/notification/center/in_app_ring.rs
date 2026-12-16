use super::*;

const CONFIG: GateConfig = GateConfig::DEFAULT;

/// 每条消息都是普通档、设备间隔都已过时，按秒给出的到达时刻里响了的那些。
fn rings(kind: ConversationKind, ring: &mut InAppRing, at_s: &[i64]) -> Vec<i64> {
    at_s.iter()
        .copied()
        .filter(|&t| ring.ring(t * 1_000, Tier::Normal, kind, &CONFIG, true))
        .collect()
}

/// 一个群每秒一条刷一小时：第 0、30、150、750 s 响，之后每 600 s 一次，共 8 次（与闸门的阶梯回放一致）。
#[test]
fn a_flooding_group_rings_on_the_ladder_not_every_second() {
    let every_second: Vec<i64> = (0..3_600).collect();
    let rang = rings(
        ConversationKind::Group,
        &mut InAppRing::default(),
        &every_second,
    );
    assert_eq!(rang, [0, 30, 150, 750, 1_350, 1_950, 2_550, 3_150]);
}

/// 单聊用短一些的阶梯：10、30、120、300 s。
#[test]
fn a_flooding_direct_chat_uses_the_direct_ladder() {
    let every_second: Vec<i64> = (0..500).collect();
    let rang = rings(
        ConversationKind::Direct,
        &mut InAppRing::default(),
        &every_second,
    );
    assert_eq!(rang, [0, 10, 40, 160, 460]);
}

/// 稀疏的消息每条都响；刷屏停下后每安静满一档的间隔降一档，最后回到 0 档。
#[test]
fn sparse_messages_always_ring_and_quiet_spells_step_down() {
    let mut ring = InAppRing::default();
    assert_eq!(
        rings(ConversationKind::Group, &mut ring, &[0, 40, 100, 200]),
        [0, 40, 100, 200]
    );

    let mut ring = InAppRing::default();
    // 升到 600 s 档：0 响，1 被压住，30 响并升档，31 被压住，150 响并升档。
    assert_eq!(
        rings(ConversationKind::Group, &mut ring, &[0, 1, 30, 31, 150]),
        [0, 30, 150]
    );
    // 安静 600 + 120 s：降两档回到 30 s 档，来了就响，29 s 后的一条不响。
    assert_eq!(
        rings(ConversationKind::Group, &mut ring, &[870, 899, 900]),
        [870, 900]
    );
}

/// 点名与紧急不看阶梯，但设备间隔没过（或这一批已经响过）时不响；静默档从不响。
#[test]
fn priority_skips_the_ladder_but_not_the_device_gap_and_quiet_never_rings() {
    let group = ConversationKind::Group;
    let mut ring = InAppRing::default();
    assert!(ring.ring(0, Tier::Normal, group, &CONFIG, true));
    assert!(!ring.ring(2_000, Tier::Normal, group, &CONFIG, true));
    assert!(ring.ring(3_000, Tier::Priority, group, &CONFIG, true));
    assert!(!ring.ring(3_000, Tier::Priority, group, &CONFIG, false));

    let mut quiet = InAppRing::default();
    assert!(!quiet.ring(0, Tier::Quiet, group, &CONFIG, true));
    // 静默的那条也算开了槽位：下一条普通消息不是第一条，但还没响过，照样响。
    assert!(quiet.ring(1_000, Tier::Normal, group, &CONFIG, true));
}

/// 第一条撞上设备间隔没响，下一条不必等阶梯；空闲满槽位过期时长后从头算。
#[test]
fn a_blocked_first_ring_and_an_expired_slot_both_start_over() {
    let group = ConversationKind::Group;
    let mut ring = InAppRing::default();
    assert!(!ring.ring(0, Tier::Normal, group, &CONFIG, false));
    assert!(ring.ring(2_000, Tier::Normal, group, &CONFIG, true));

    let mut ring = InAppRing::default();
    assert_eq!(rings(group, &mut ring, &[0, 1, 30, 31, 150]), [0, 30, 150]);
    let expiry_s = CONFIG.slot_idle_expiry_ms / 1_000;
    let back = 150 + expiry_s;
    // 过期后是第一条：响，阶梯回到 30 s 档。
    assert_eq!(
        rings(group, &mut ring, &[back, back + 1, back + 30]),
        [back, back + 30]
    );
}
