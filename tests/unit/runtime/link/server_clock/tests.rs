use super::*;

const LOCAL: u64 = 1_800_000_000_000;

#[test]
fn without_samples_the_device_clock_is_used() {
    let clock = ServerClock::new();
    assert_eq!(clock.offset_ms(), 0);
    assert_eq!(clock.estimate_ms(), None);
    assert_eq!(clock.to_local_ms(LOCAL as i64), LOCAL as i64);
}

#[test]
fn publishes_the_first_estimate_and_changes_of_a_second_or_more() {
    let clock = ServerClock::new();
    let rx = clock.published.subscribe();
    assert_eq!(*rx.borrow(), None);
    clock.observe_at(LOCAL + 2_000, LOCAL);
    assert_eq!(*rx.borrow(), Some(2_000));
    clock.observe_at(LOCAL + 2_600, LOCAL + 1);
    assert_eq!(*rx.borrow(), Some(2_000));
    clock.observe_at(LOCAL + 3_500, LOCAL + 2);
    assert_eq!(*rx.borrow(), Some(3_498));
}

#[test]
fn a_device_clock_ahead_gives_a_negative_offset() {
    let clock = ServerClock::new();
    clock.observe_at(LOCAL - 5 * 60_000, LOCAL);
    assert_eq!(clock.offset_ms(), -5 * 60_000);
    assert_eq!(
        clock.to_local_ms((LOCAL - 5 * 60_000 + 30_000) as i64),
        (LOCAL + 30_000) as i64
    );
}

#[test]
fn a_device_clock_behind_gives_a_positive_offset() {
    let clock = ServerClock::new();
    clock.observe_at(LOCAL + 7 * 60_000, LOCAL);
    assert_eq!(clock.offset_ms(), 7 * 60_000);
    assert_eq!(clock.estimate_ms(), Some(7 * 60_000));
}

#[test]
fn a_sample_with_no_offset_is_an_estimate() {
    let clock = ServerClock::new();
    clock.observe_at(LOCAL, LOCAL);
    assert_eq!(clock.estimate_ms(), Some(0));
}

#[test]
fn the_least_delayed_sample_wins() {
    let clock = ServerClock::new();
    // Same true offset (-1000), seen through 300 ms, 20 ms and 900 ms of delivery delay.
    clock.observe_at(LOCAL - 1_300, LOCAL);
    clock.observe_at(LOCAL + 1_000 - 1_020, LOCAL + 1_000);
    clock.observe_at(LOCAL + 2_000 - 1_900, LOCAL + 2_000);
    assert_eq!(clock.offset_ms(), -1_020);
}

#[test]
fn samples_outside_the_window_stop_counting() {
    let clock = ServerClock::new();
    clock.observe_at(LOCAL + 60_000, LOCAL);
    // The device clock was moved forward by ten minutes: the true offset drops.
    let later = LOCAL + 10 * 60_000;
    clock.observe_at(later - 600_000 + 60_000, later);
    assert_eq!(clock.offset_ms(), 60_000 - 600_000);
}

#[test]
fn the_latest_sample_is_kept_however_old() {
    let clock = ServerClock::new();
    clock.observe_at(LOCAL + 4_000, LOCAL);
    assert_eq!(clock.offset_ms(), 4_000);
}

#[test]
fn implausible_timestamps_are_ignored() {
    let clock = ServerClock::new();
    clock.observe_at(0, LOCAL);
    clock.observe_at(42, LOCAL);
    assert_eq!(clock.offset_ms(), 0);
}

#[test]
fn clones_share_the_estimate() {
    let clock = ServerClock::new();
    let shared = clock.clone();
    clock.observe_at(LOCAL - 2_000, LOCAL);
    assert_eq!(shared.offset_ms(), -2_000);
}
