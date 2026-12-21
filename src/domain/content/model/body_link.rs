//! Display-only annotations for links in message bodies.

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum BodyLinkActivation {
    Direct,
    ConfirmHidden,
    ConfirmSuspicious,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct BodyLinkTarget {
    pub url: String,
    pub host: String,
    pub activation: BodyLinkActivation,
}

/// UTF-16 code units, matching the mention ranges and platform string offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
pub struct BodyLinkRange {
    pub start: u32,
    pub length: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyLink {
    /// JSON Pointer from the message content payload. At any `docJson` field,
    /// continue into the parsed RichDoc. The empty pointer identifies a root link card.
    pub path: String,
    /// Omitted for a whole explicit link node or link card.
    pub range: Option<BodyLinkRange>,
    /// Complete original address, including on each span of a link crossing RichDoc leaves.
    /// Use this spelling to decide a route and the normalized target for opening.
    pub raw_url: String,
    pub target: BodyLinkTarget,
}
