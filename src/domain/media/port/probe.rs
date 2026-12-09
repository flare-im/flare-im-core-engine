/// Local file metadata needed to build an optimistic attachment preview.
pub(crate) trait MediaProbe: Send + Sync {
    fn file_size(&self, path: &std::path::Path) -> i64;
    fn duration_ms(&self, path: &std::path::Path) -> Option<u64>;
    /// Pixel width and height of a local image, turned as it displays.
    fn image_size(&self, path: &std::path::Path) -> Option<(u32, u32)>;
}
