use std::collections::VecDeque;
use std::sync::Arc;

use tokio::sync::Mutex;

use crate::domain::UploadedMedia;
use crate::error::{CoreSdkError, ErrorCode, Result};
use crate::infrastructure::transport::InitiateDirectUploadHttpResponse;

type BrowserFileKey = (String, String, &'static str);
type Slot = Arc<Mutex<BrowserFileUpload>>;
const MAX_BROWSER_FILE_UPLOADS: usize = 128;

#[derive(Default)]
pub(super) struct BrowserFileUpload {
    pub(super) session: Option<InitiateDirectUploadHttpResponse>,
    pub(super) completing: bool,
    pub(super) completed: Option<UploadedMedia>,
}

/// Recent resumable uploads, from least to most recently used. A caller holds
/// its slot across awaits, including while it waits for another upload of the
/// same file. Only idle slots are eligible for eviction.
#[derive(Default)]
pub(super) struct BrowserFileUploads {
    slots: VecDeque<(BrowserFileKey, Slot)>,
}

impl BrowserFileUploads {
    pub(super) fn acquire(&mut self, key: &BrowserFileKey) -> Result<Slot> {
        if let Some(index) = self.slots.iter().position(|(stored, _)| stored == key)
            && let Some(entry) = self.slots.remove(index)
        {
            let slot = entry.1.clone();
            self.slots.push_back(entry);
            return Ok(slot);
        }
        if self.slots.len() == MAX_BROWSER_FILE_UPLOADS {
            let idle = self
                .slots
                .iter()
                .position(|(_, slot)| Arc::strong_count(slot) == 1)
                .ok_or_else(|| {
                    CoreSdkError::localized(
                        ErrorCode::ResourceExhausted,
                        "too many active browser file uploads",
                    )
                })?;
            self.slots.remove(idle);
        }
        let slot = Slot::default();
        self.slots.push_back((key.clone(), slot.clone()));
        Ok(slot)
    }

    pub(super) fn release_completed(&mut self, key: &BrowserFileKey, slot: &Slot) {
        // Keep the completed result visible while another caller holds this slot.
        if Arc::strong_count(slot) == 2 {
            self.slots
                .retain(|(stored, current)| stored != key || !Arc::ptr_eq(slot, current));
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/platform/media/browser_uploads/tests.rs"]
mod tests;
