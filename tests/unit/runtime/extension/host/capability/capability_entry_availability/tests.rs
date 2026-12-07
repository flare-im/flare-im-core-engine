use super::*;

impl CapabilityApi {
    pub(in crate::runtime::extension::host::capability) fn age_composer_availability_for_test(
        &self,
        user: &str,
    ) {
        let snapshot = self.listing_catalog(user).unwrap();
        for answer in snapshot.availability.answers.lock().unwrap().values_mut() {
            answer.checked_at_ms = Some(now_millis() - AVAILABILITY_TTL_MS);
        }
    }

    pub(in crate::runtime::extension::host::capability) async fn wait_for_composer_availability_for_test(
        &self,
        user: &str,
    ) {
        let snapshot = self.listing_catalog(user).unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while snapshot
                .availability
                .answers
                .lock()
                .unwrap()
                .values()
                .any(|answer| answer.checking)
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("availability refresh settled");
    }
}

#[test]
fn availability_reuses_the_answer_while_only_one_request_is_pending() {
    let availability = EntryAvailability::default();
    let question = (
        "example.tools".to_owned(),
        "example.tools.status".to_owned(),
    );
    let path = "/enabled";
    let read = |now| {
        availability
            .answers
            .lock()
            .unwrap()
            .entry(question.clone())
            .or_default()
            .read(path, now)
    };
    assert_eq!(read(now_millis()), (false, true));
    assert_eq!(read(now_millis()), (false, false));
    assert!(availability.complete(question.clone(), BTreeSet::from([path.to_owned()])));
    assert_eq!(read(now_millis()), (true, false));
    let stale = now_millis() + AVAILABILITY_TTL_MS;
    assert_eq!(read(stale), (true, true));
    assert_eq!(read(stale), (true, false));
    assert!(!availability.complete(question.clone(), BTreeSet::from([path.to_owned()])));
}
