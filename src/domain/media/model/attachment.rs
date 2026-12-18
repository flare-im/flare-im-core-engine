#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentSource {
    Paste,
    Drop,
    Selection,
}

#[derive(Clone)]
pub struct AttachmentCandidate {
    pub name: String,
    pub mime_type: Option<String>,
    pub size_bytes: u64,
    pub header: Vec<u8>,
    pub source: AttachmentSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentMessageKind {
    Video,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentRejectionCode {
    TooLarge,
    TooManyPixels,
    TypeUnsupported,
    CountExceeded,
    Empty,
    NameInvalid,
    NameDuplicate,
}

impl AttachmentRejectionCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TooLarge => "flare.media.attachment_too_large",
            Self::TooManyPixels => "flare.media.attachment_too_many_pixels",
            Self::TypeUnsupported => "flare.media.attachment_type_unsupported",
            Self::CountExceeded => "flare.media.attachment_count_exceeded",
            Self::Empty => "flare.media.attachment_empty",
            Self::NameInvalid => "flare.media.attachment_name_invalid",
            Self::NameDuplicate => "flare.media.attachment_name_duplicate",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentPlanMessage {
    pub index: u32,
    pub kind: AttachmentMessageKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentRejection {
    pub index: u32,
    pub reason_code: AttachmentRejectionCode,
    pub limit: Option<u32>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct AttachmentPlan {
    pub album: Vec<u32>,
    pub messages: Vec<AttachmentPlanMessage>,
    pub rejected: Vec<AttachmentRejection>,
}
