use super::*;

/// 偏移落在真实时区的范围内（UTC-12 到 UTC+14），一周中的分钟落在一周之内。
#[test]
fn the_offset_is_a_real_time_zone() {
    let now = 1_700_000_000_000;
    let offset = utc_offset_minutes(now);
    assert!((-12 * 60..=14 * 60).contains(&offset), "{offset}");
    assert!(local_minute_of_week(now).get() < MinuteOfWeek::MINUTES_PER_WEEK);
}
