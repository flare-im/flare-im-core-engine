use super::{MediaProgressiveStage, MediaProgressiveState};

#[test]
fn progressive_state_advances_in_display_order() {
    let mut state = MediaProgressiveState::placeholder("file-1", 10);

    let blurhash = state
        .apply_blurhash("LKO2?U%2Tw=w]~RBVZRi};RPxuwH", 11)
        .expect("blurhash event");
    assert_eq!(blurhash.stage, MediaProgressiveStage::Blurhash);
    assert_eq!(state.stage, MediaProgressiveStage::Blurhash);

    let thumbnail = state
        .apply_thumbnail("cache://thumb/file-1", 12)
        .expect("thumbnail event");
    assert_eq!(thumbnail.stage, MediaProgressiveStage::Thumbnail);

    let low = state
        .apply_low_resolution("cache://low/file-1", 13)
        .expect("low resolution event");
    assert_eq!(low.stage, MediaProgressiveStage::LowResolution);

    let full = state
        .apply_full_resolution("cache://full/file-1", 14)
        .expect("full resolution event");
    assert_eq!(full.stage, MediaProgressiveStage::FullResolution);
    assert_eq!(state.stage, MediaProgressiveStage::FullResolution);
}

#[test]
fn progressive_state_never_downgrades_display_stage() {
    let mut state = MediaProgressiveState::placeholder("file-1", 10);

    assert!(
        state
            .apply_low_resolution("cache://low/file-1", 11)
            .is_some()
    );
    assert!(state.apply_thumbnail("cache://thumb/file-1", 12).is_none());

    assert_eq!(state.stage, MediaProgressiveStage::LowResolution);
    assert_eq!(
        state.low_resolution_cache_key.as_deref(),
        Some("cache://low/file-1")
    );
    assert!(state.thumbnail_cache_key.is_none());
}
