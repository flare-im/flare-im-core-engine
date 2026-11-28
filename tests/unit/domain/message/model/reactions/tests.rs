use super::*;

#[test]
fn reactions_are_trimmed_counted_and_sorted() {
    let raw = vec![
        ReactionEntry {
            emoji: " b ".into(),
            user_ids: vec!["u2".into(), " u1".into(), "".into()],
            count: 1,
        },
        ReactionEntry {
            emoji: "  ".into(),
            user_ids: vec!["u3".into()],
            count: 1,
        },
        ReactionEntry {
            emoji: "a".into(),
            user_ids: vec![],
            count: 0,
        },
    ];
    let out = normalized_reactions(&raw);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].emoji, "b");
    assert_eq!(out[0].user_ids, vec!["u1".to_string(), "u2".to_string()]);
    assert_eq!(out[0].count, 2);
}
