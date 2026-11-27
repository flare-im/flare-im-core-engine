//! 消息反应交给宿主前的整理。

use super::model::ReactionEntry;

/// 交给宿主的反应列表：表情去空白、空表情和 0 次的去掉，用户 id 去空白后排序，
/// 次数不少于用户数，按表情排序。各端直接渲染，不再自己整理。
pub fn normalized_reactions(reactions: &[ReactionEntry]) -> Vec<ReactionEntry> {
    let mut out: Vec<ReactionEntry> = reactions
        .iter()
        .filter_map(|reaction| {
            let emoji = reaction.emoji.trim();
            if emoji.is_empty() {
                return None;
            }
            let mut user_ids: Vec<String> = reaction
                .user_ids
                .iter()
                .map(|id| id.trim())
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect();
            user_ids.sort();
            let count = reaction
                .count
                .max(u32::try_from(user_ids.len()).unwrap_or(u32::MAX));
            (count > 0).then(|| ReactionEntry {
                emoji: emoji.to_owned(),
                user_ids,
                count,
            })
        })
        .collect();
    out.sort_by(|a, b| a.emoji.cmp(&b.emoji));
    out
}

#[cfg(test)]
mod tests {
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
}
