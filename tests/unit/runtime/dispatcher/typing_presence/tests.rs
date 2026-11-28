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
    assert!(p.is_empty());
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
fn aggregate_replaces_set() {
    let mut p = TypingPresence::new();
    p.apply_user("c", "u1", true, 0, TTL);
    // server aggregate says u2,u3 are typing now → u1 dropped
    assert_eq!(
        p.apply_aggregate("c", &["u3".into(), "u2".into()], 100, TTL),
        Some(vec!["u2".to_string(), "u3".to_string()])
    );
    // empty aggregate clears
    assert_eq!(p.apply_aggregate("c", &[], 200, TTL), Some(vec![]));
}
