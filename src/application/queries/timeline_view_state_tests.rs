//! 到达顺序向量（core-sdk `sdk-spec/golden/view/timeline-arrival.json`）：各平台的
//! `TimelineViewState` 对着同一份向量测。

use serde_json::Value;

use super::TimelineViewState;
use crate::domain::{TimelineViewPageResponse, ViewOpenResponse, ViewUpdate};

fn arrival_vectors() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flare-im-core-sdk/sdk-spec/golden/view/timeline-arrival.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("timeline-arrival.json"))
        .expect("arrival vectors are JSON")
}

fn decode<T: serde::de::DeserializeOwned>(value: &Value) -> T {
    serde_json::from_value(value.clone()).expect("a wire payload")
}

#[test]
fn the_host_window_follows_the_arrival_vectors() {
    let vectors = arrival_vectors();
    let cases = vectors["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let mut state = TimelineViewState::default();
        for step in case["steps"].as_array().unwrap() {
            if let Some(open) = step.get("open") {
                state.open(&decode::<ViewOpenResponse>(open)).unwrap();
            } else if let Some(event) = step.get("event") {
                state.receive(&decode::<ViewUpdate>(event));
            } else if let Some(snapshot) = step.get("snapshot") {
                state
                    .replace(&decode::<ViewOpenResponse>(snapshot))
                    .unwrap();
            } else if let Some(page) = step.get("page") {
                state.paged(&decode::<TimelineViewPageResponse>(page));
            } else {
                let expect = &step["expect"];
                let keys = state
                    .rows
                    .iter()
                    .map(|row| row.row_key())
                    .collect::<Vec<_>>();
                assert_eq!(keys, decode::<Vec<String>>(&expect["rows"]), "{name}");
                assert_eq!(
                    state.revision,
                    expect["revision"].as_u64().unwrap(),
                    "{name}"
                );
                assert_eq!(
                    state.needs_snapshot(),
                    expect["needsSnapshot"] == true,
                    "{name}"
                );
                assert_eq!(state.has_older, expect["hasOlder"] == true, "{name}");
                assert_eq!(state.has_newer, expect["hasNewer"] == true, "{name}");
                assert_eq!(
                    state.attached_to_latest,
                    expect["attachedToLatest"] == true,
                    "{name}"
                );
            }
        }
    }
}
