use std::path::Path;

use crate::domain::media::port::MediaProbe;

pub(crate) struct PlatformMediaProbe;

impl MediaProbe for PlatformMediaProbe {
    fn file_size(&self, _path: &Path) -> i64 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            std::fs::metadata(_path)
                .map(|meta| meta.len() as i64)
                .unwrap_or(0)
        }
        #[cfg(target_arch = "wasm32")]
        {
            0
        }
    }

    fn duration_ms(&self, _path: &Path) -> Option<u64> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            crate::infrastructure::platform::media::duration::file_duration_ms(_path)
        }
        #[cfg(target_arch = "wasm32")]
        {
            None
        }
    }
}
