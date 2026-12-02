use super::*;

fn key(index: usize) -> (String, String, String) {
    ("account".into(), "plugin".into(), index.to_string())
}

#[test]
fn availability_replaces_oldest_and_filters_expired_generations() {
    let cache = EntryAvailability::default();
    for index in 0..MAX_AVAILABILITY_ANSWERS {
        cache.remember(
            key(index),
            Some(Value::Bool(true)),
            1,
            i64::try_from(index).unwrap(),
        );
    }
    let new = key(MAX_AVAILABILITY_ANSWERS);
    cache.remember(new.clone(), None, 1, 1_000);
    assert_eq!(
        cache.answers.lock().unwrap().len(),
        MAX_AVAILABILITY_ANSWERS
    );
    assert_eq!(cache.answer(&key(0), 1, 1_000), None);
    assert_eq!(
        cache.answer(&key(1), 1, 1_000),
        Some(Some(Value::Bool(true)))
    );
    assert_eq!(cache.answer(&new, 1, 1_000), Some(None));
    assert_eq!(cache.answer(&new, 2, 1_000), None);
    assert_eq!(cache.answer(&new, 1, 1_000 + AVAILABILITY_TTL_MS), None);

    cache.remember(key(MAX_AVAILABILITY_ANSWERS + 1), None, 2, 1_001);
    assert_eq!(cache.answers.lock().unwrap().len(), 1);
}
