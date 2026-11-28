use super::{duration_ms, mp4::tests::tiny_mp4, wav::tests::tiny_wav};
use std::io::Cursor;

#[test]
fn dispatches_by_magic() {
    assert_eq!(
        duration_ms(&mut Cursor::new(tiny_mp4(1000, 4000))),
        Some(4000)
    );
    assert_eq!(
        duration_ms(&mut Cursor::new(tiny_wav(32_000, 96_000))),
        Some(3000)
    );
    assert_eq!(duration_ms(&mut Cursor::new(b"RIF".to_vec())), None);
    assert_eq!(duration_ms(&mut Cursor::new(Vec::new())), None);
}
