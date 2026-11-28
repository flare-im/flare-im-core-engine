use super::*;

fn candidates() -> Vec<MentionCandidate> {
    vec![
        MentionCandidate {
            user_id: "webtest2".to_string(),
            display_names: vec!["张三".to_string()],
        },
        MentionCandidate {
            user_id: "u2".to_string(),
            display_names: vec!["张三丰".to_string()],
        },
    ]
}

#[test]
fn chinese_at_all_triggers_mention_all() {
    // 这条是本次修复的起点：中文用户打 @全员 从来没生效过。
    for text in ["@全员 开会了", "你好@所有人", "@全员", "开会@全员！"] {
        assert!(
            parse_mentions(text, &candidates()).mention_all,
            "{text} 应当触发 @全员"
        );
    }
}

#[test]
fn ascii_at_all_still_works() {
    assert!(parse_mentions("@all hello", &candidates()).mention_all);
    assert!(parse_mentions("hi @everyone", &candidates()).mention_all);
    assert!(parse_mentions("@ALL", &candidates()).mention_all);
}

#[test]
fn email_like_text_is_not_a_mention() {
    // 前一个字符不是空白也不是 CJK → 不是提及边界。
    let parsed = parse_mentions("联系 foo@all.com", &candidates());
    assert!(!parsed.mention_all, "邮箱不能被误判成 @全员");
}

#[test]
fn mentions_by_user_id_and_display_name() {
    assert_eq!(
        parse_mentions("@webtest2 在吗", &candidates()).user_ids,
        vec!["webtest2".to_string()]
    );
    assert_eq!(
        parse_mentions("@张三 在吗", &candidates()).user_ids,
        vec!["webtest2".to_string()],
        "中文显示名必须能被提及——旧的 ASCII-only 正则做不到"
    );
}

#[test]
fn longest_candidate_wins() {
    // @张三丰 不能被 @张三 抢走，否则提及到错误的人。
    assert_eq!(
        parse_mentions("@张三丰 你好", &candidates()).user_ids,
        vec!["u2".to_string()]
    );
}

#[test]
fn non_member_mention_is_ignored() {
    assert!(
        parse_mentions("@nobody 在吗", &candidates())
            .user_ids
            .is_empty()
    );
}

fn text_content_with(
    mentions: Vec<flare_proto::common::Mention>,
) -> flare_proto::common::MessageContent {
    flare_proto::common::MessageContent {
        content: Some(flare_proto::common::message_content::Content::Text(
            flare_proto::common::TextContent {
                text: "hi".to_string(),
                mentions,
            },
        )),
    }
}

#[test]
fn mention_all_survives_the_round_trip() {
    // 这条钉的是跨端那一段：发送侧把 @全员 写进 content，接收侧必须读回来。
    // 曾经只写不读，对端收到的 mentionAll 恒为 false。
    let content = text_content_with(vec![flare_proto::common::Mention {
        r#type: flare_proto::common::MentionType::All as i32,
        ..Default::default()
    }]);
    assert!(mentions_from_content(&content).mention_all);
}

#[test]
fn user_mentions_survive_the_round_trip() {
    let content = text_content_with(vec![
        flare_proto::common::Mention {
            r#type: flare_proto::common::MentionType::User as i32,
            user_id: "u1".to_string(),
            ..Default::default()
        },
        flare_proto::common::Mention {
            r#type: flare_proto::common::MentionType::Multi as i32,
            user_ids: vec!["u2".to_string(), "u1".to_string()],
            ..Default::default()
        },
    ]);
    let parsed = mentions_from_content(&content);
    assert!(!parsed.mention_all);
    assert_eq!(parsed.user_ids, vec!["u1".to_string(), "u2".to_string()]);
}

#[test]
fn duplicate_mentions_are_deduped_in_order() {
    let parsed = parse_mentions("@张三 @u2 @webtest2", &candidates());
    assert_eq!(
        parsed.user_ids,
        vec!["webtest2".to_string(), "u2".to_string()]
    );
}
