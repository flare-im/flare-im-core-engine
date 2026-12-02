mod error;

pub use error::RichDocV2Error;

use serde::Serialize;

pub const CONTENT_SCHEMA_RICH_DOC: &str = "rich_doc";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RichDocRenderHints {
    pub block_count: u32,
    pub has_code_block: bool,
    pub max_heading_level: Option<u8>,
    pub plain_char_count: usize,
}

/// 与 `RichTextContent` 写入字段对齐的派生结果。
#[derive(Debug, Clone)]
pub struct RichDocDerived {
    pub plain_text: String,
    pub search_text: String,
    pub render_hints: RichDocRenderHints,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NormalizeOptions {
    pub include_source_payload: bool,
}

/// 与 `RichTextContent` 对齐的归一化结果（Rust / Tauri 侧 snake_case）。
#[derive(Debug, Clone)]
pub struct NormalizeOutput {
    pub doc_json: String,
    pub content_schema: String,
    pub version: u32,
    pub plain_text: String,
    pub search_text: String,
    /// 渲染提示对象；落库时写入 `render_hints_json`。
    pub render_hints: RichDocRenderHints,
    pub input_format: Option<String>,
    /// 可选：`source_payload` 单键快照（如 markdown / html）。
    pub source_payload: Option<(String, String)>,
}

impl NormalizeOutput {
    pub(crate) fn from_parts(
        doc_json: String,
        derived: RichDocDerived,
        input_format: Option<String>,
        source_payload: Option<(String, String)>,
    ) -> Self {
        Self {
            doc_json,
            content_schema: CONTENT_SCHEMA_RICH_DOC.into(),
            version: 2,
            plain_text: derived.plain_text,
            search_text: derived.search_text,
            render_hints: derived.render_hints,
            input_format,
            source_payload,
        }
    }

    pub fn render_hints_json_string(&self) -> String {
        serde_json::to_string(&self.render_hints).unwrap_or_else(|_| "{}".into())
    }
}
