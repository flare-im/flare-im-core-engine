use super::*;

fn ids(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn merged_is_one_unit_per_target_and_single_one_per_source() {
    let merged = plan_forward_units(&ids(&["t1", "t2", "t1"]), &ids(&["a", "b", "a", ""]), true);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].source_ids, ids(&["a", "b"]));
    let single = plan_forward_units(&ids(&["t1"]), &ids(&["a", "b"]), false);
    assert_eq!(single.len(), 2);
    assert_ne!(single[0].key, single[1].key);
    assert!(plan_forward_units(&ids(&["t1"]), &[], true).is_empty());
}

#[test]
fn refusal_scope() {
    assert_eq!(
        forward_refusal_scope(&ids(&["a"]), 2),
        ForwardRefusalScope::Some
    );
    assert_eq!(
        forward_refusal_scope(&ids(&["a", "b"]), 2),
        ForwardRefusalScope::All
    );
    assert_eq!(forward_refusal_scope(&[], 2), ForwardRefusalScope::All);
}
