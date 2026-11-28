pub(super) const MAX_WEB_FILE_SIZE: u64 = 10 * 1024 * 1024 * 1024;
pub(super) const WEB_FILE_PART_SIZE: u64 = 16 * 1024 * 1024;

pub(super) struct WebFileRange {
    start: u64,
    end: u64,
    size: u64,
    len: u64,
}

impl WebFileRange {
    pub(super) fn new(start: u64, len: u64, size: u64) -> Option<Self> {
        if len == 0 || len > WEB_FILE_PART_SIZE || size > MAX_WEB_FILE_SIZE {
            return None;
        }
        let end = start.checked_add(len)? - 1;
        (end < size).then_some(Self {
            start,
            end,
            size,
            len,
        })
    }

    pub(super) fn request_header(&self) -> String {
        format!("bytes={}-{}", self.start, self.end)
    }

    pub(super) fn matches_response(
        &self,
        status: u16,
        content_range: Option<&str>,
        content_length: Option<&str>,
    ) -> bool {
        let expected_range = format!("bytes {}-{}/{}", self.start, self.end, self.size);
        status == 206
            && content_range == Some(expected_range.as_str())
            && content_length.and_then(|len| len.parse::<u64>().ok()) == Some(self.len)
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/infrastructure/platform/adapters/media/web_file_range/tests.rs"]
mod tests;
