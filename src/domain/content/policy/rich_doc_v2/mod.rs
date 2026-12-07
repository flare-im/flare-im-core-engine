//! RichDoc v2：协议归一化、校验与派生字段（IM 富文本唯一结构化形态）。
//!
//! - 前端 **禁止** 自行拼装 doc JSON；应通过 Tauri command 调用本模块。
//! - 与 `flare-im-core-protocol-grpc-types` `RichTextContent` / `message_content.proto` 注释对齐。

mod extract;
mod from_html;
pub(crate) mod from_markdown;
pub mod pipeline;
pub mod validate;

pub use crate::domain::content::model::rich_doc_v2::{RichDocRenderHints, RichDocV2Error};
pub use crate::domain::content::policy::rich_doc_v2::extract::{
    RichDocDerived, derive_from_json_str, derive_from_value,
};
pub use crate::domain::content::policy::rich_doc_v2::pipeline::{
    NormalizeOptions, NormalizeOutput, normalize_from_doc_json, normalize_from_html,
    normalize_from_html_with_options, normalize_from_markdown,
    normalize_from_markdown_with_options,
};
pub use crate::domain::content::policy::rich_doc_v2::validate::{
    MAX_RICH_DOC_JSON_BYTES, MAX_RICH_DOC_NODES, MAX_RICH_DOC_SOURCE_BYTES,
    MAX_RICH_DOC_TEXT_BYTES, validate_doc_json,
};
