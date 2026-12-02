use super::*;

fn presence(is_online: bool, status: &str, last_seen_ms: i64) -> UserPresenceDto {
    UserPresenceDto {
        user_id: "u".into(),
        is_online,
        status: status.into(),
        last_seen_ms,
        devices: Vec::new(),
        display: None,
        freshness: Default::default(),
    }
    .projected()
}

#[test]
fn hint_display_matches_the_read_projection() {
    assert_eq!(PresenceDisplay::of_hint("Busy"), PresenceDisplay::Busy);
    assert_eq!(
        PresenceDisplay::of_hint("invisible"),
        PresenceDisplay::Offline
    );
    assert_eq!(PresenceDisplay::of_hint("custom"), PresenceDisplay::Online);
}

#[test]
fn display_follows_online_status_and_last_seen() {
    assert_eq!(
        presence(true, "BUSY", 0).display,
        Some(PresenceDisplay::Busy)
    );
    assert_eq!(presence(true, "", 0).display, Some(PresenceDisplay::Online));
    assert_eq!(
        presence(false, "offline", 5).display,
        Some(PresenceDisplay::Offline)
    );
    assert_eq!(presence(false, "offline", 0).display, None);
}
