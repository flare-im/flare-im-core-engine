use super::*;

const TTL: u64 = 6_000;

#[test]
fn user_typing_then_stop() {
    let mut p = TypingPresence::new();
    assert_eq!(
        p.apply_user("c", "u1", true, 0, TTL),
        Some(vec!["u1".into()])
    );
    // re-applying the same state does not report a change
    assert_eq!(p.apply_user("c", "u1", true, 1000, TTL), None);
    assert_eq!(p.apply_user("c", "u1", false, 2000, TTL), Some(vec![]));
}

#[test]
fn expires_after_ttl_without_refresh() {
    let mut p = TypingPresence::new();
    p.apply_user("c", "u1", true, 0, TTL);
    // still live just before ttl
    assert_eq!(p.snapshot("c", TTL - 1), vec!["u1".to_string()]);
    // prune after ttl clears it and reports the change
    assert_eq!(p.prune(TTL + 1), vec![("c".to_string(), vec![])]);
    assert!(p.by_conversation.is_empty());
}

#[test]
fn refresh_renews_expiry() {
    let mut p = TypingPresence::new();
    p.apply_user("c", "u1", true, 0, TTL);
    p.apply_user("c", "u1", true, TTL - 1000, TTL); // renew before expiry
    // original expiry passed, but renewed keeps it live
    assert_eq!(p.snapshot("c", TTL + 100), vec!["u1".to_string()]);
}

#[test]
fn multiple_users_sorted() {
    let mut p = TypingPresence::new();
    p.apply_user("c", "u2", true, 0, TTL);
    assert_eq!(
        p.apply_user("c", "u1", true, 0, TTL),
        Some(vec!["u1".to_string(), "u2".to_string()])
    );
}

#[test]
fn late_stop_clears_the_published_indicator_before_the_sweep() {
    let mut p = TypingPresence::new();
    p.apply_user("c", "u1", true, 0, TTL);
    assert_eq!(p.apply_user("c", "u1", false, TTL, TTL), Some(vec![]));
    assert!(p.by_conversation.is_empty());
}

#[test]
fn tracks_bounded_live_sets_and_admits_new_entries_after_expiry() {
    let mut p = TypingPresence::new();
    for index in 0..MAX_TYPING_CONVERSATIONS {
        p.apply_user(&index.to_string(), "user", true, 0, TTL);
    }
    assert_eq!(p.apply_user("overflow", "user", true, 0, TTL), None);
    assert_eq!(p.by_conversation.len(), MAX_TYPING_CONVERSATIONS);
    for index in 1..MAX_TYPING_USERS_PER_CONVERSATION {
        p.apply_user("0", &index.to_string(), true, 0, TTL);
    }
    assert_eq!(p.apply_user("0", "overflow", true, 0, TTL), None);
    assert_eq!(p.snapshot("0", 0).len(), MAX_TYPING_USERS_PER_CONVERSATION);
    p.apply_user("0", "user", true, TTL - 1, TTL);
    p.prune(TTL);
    assert_eq!(p.snapshot("0", TTL), vec!["user"]);
    assert!(p.apply_user("overflow", "user", true, TTL, TTL).is_some());
}
