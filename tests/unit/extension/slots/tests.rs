use super::*;

#[test]
fn slots_hold_one_value_per_type() {
    struct State(u32);
    let slots = ExtensionSlots::default();
    assert!(slots.get::<State>().is_none());
    assert_eq!(slots.get_or_insert_with(|| State(1)).0, 1);
    assert_eq!(slots.get_or_insert_with(|| State(2)).0, 1);
    let shared = slots.clone();
    assert_eq!(shared.insert(Arc::new(State(3))).map(|old| old.0), Some(1));
    assert_eq!(slots.get::<State>().map(|state| state.0), Some(3));
    assert_eq!(slots.remove::<State>().map(|state| state.0), Some(3));
    slots.insert(Arc::new(7_u8));
    slots.clear();
    assert!(shared.get::<u8>().is_none());
}
