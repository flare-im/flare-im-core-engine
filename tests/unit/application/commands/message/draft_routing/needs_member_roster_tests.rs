use super::needs_member_roster;
use crate::domain::Conversation;

fn user_set_group(max_seq: u64) -> Conversation {
    let mut conv = Conversation::from_conversation_id("2ATESTGROUPCID0001".to_string());
    conv.ext
        .insert("group_source".to_string(), "user_ids".to_string());
    conv.max_seq = max_seq;
    conv
}

#[test]
fn user_set_group_carries_roster_until_established() {
    // 未建群(max_seq==0):必须带成员表用于服务端建群。
    assert!(needs_member_roster(&user_set_group(0)));
}

#[test]
fn user_set_group_omits_roster_after_established() {
    // 已建群(max_seq>0):成员恒定、服务端已持有 → 省略,回到 O(1)。
    assert!(!needs_member_roster(&user_set_group(7)));
}

#[test]
fn user_set_group_omits_roster_when_server_established_flag_set() {
    // 显式建群 RPC 成功 → 即便 max_seq==0(尚无消息),首条消息也不带成员表。
    let mut conv = user_set_group(0);
    conv.ext
        .insert("group_server_established".to_string(), "1".to_string());
    assert!(!needs_member_roster(&conv));
}

#[test]
fn non_user_set_group_always_carries_roster() {
    // 非 ad-hoc 用户集合群(无 group_source 标记,可能可变成员)即便已建群也按原样携带,不受优化影响。
    let mut conv = Conversation::from_conversation_id("2ATESTGROUPCID0002".to_string());
    conv.max_seq = 99;
    assert!(needs_member_roster(&conv));
}
