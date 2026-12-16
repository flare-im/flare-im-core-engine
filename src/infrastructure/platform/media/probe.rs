use std::path::Path;

use crate::domain::media::port::MediaProbe;

pub(crate) struct PlatformMediaProbe;

impl MediaProbe for PlatformMediaProbe {
    fn file_size(&self, _path: &Path) -> i64 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            std::fs::metadata(_path)
                .ok()
                .and_then(|meta| i64::try_from(meta.len()).ok())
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

    fn image_size(&self, _path: &Path) -> Option<(u32, u32)> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut file = std::fs::File::open(_path).ok()?;
            crate::domain::media::pixel_size(&mut file)
        }
        #[cfg(target_arch = "wasm32")]
        {
            None
        }
    }
}
