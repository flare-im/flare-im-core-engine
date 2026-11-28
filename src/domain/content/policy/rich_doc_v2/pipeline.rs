//! 归一化入口：Markdown / HTML / 已有 doc JSON → 校验 + 派生字段。

use serde_json::Value;

use crate::domain::content::policy::rich_doc_v2::RichDocV2Error;
use crate::domain::content::policy::rich_doc_v2::extract::derive_from_value;
use crate::domain::content::policy::rich_doc_v2::from_html::html_fragment_to_doc_value;
use crate::domain::content::policy::rich_doc_v2::from_markdown::markdown_to_doc_value;
use crate::domain::content::policy::rich_doc_v2::validate::{
    validate_doc_json, validate_source_payload_bytes,
};

pub use crate::domain::content::model::rich_doc_v2::{
    CONTENT_SCHEMA_RICH_DOC, NormalizeOptions, NormalizeOutput,
};
pub const INPUT_FORMAT_MARKDOWN: &str = "markdown";
pub const INPUT_FORMAT_HTML: &str = "html";

/// Markdown → RichDoc v2 → 校验 → 派生 `plain_text` / `search_text` / `render_hints`。
pub fn normalize_from_markdown(md: &str) -> Result<NormalizeOutput, RichDocV2Error> {
    normalize_from_markdown_with_options(md, NormalizeOptions::default())
}

pub fn normalize_from_markdown_with_options(
    md: &str,
    options: NormalizeOptions,
) -> Result<NormalizeOutput, RichDocV2Error> {
    validate_source_payload_bytes(md)?;
    let doc = markdown_to_doc_value(md)?;
    finalize_doc_value(doc, Some(INPUT_FORMAT_MARKDOWN), md, options)
}

/// HTML 片段 → RichDoc v2 → …（需 `rich-doc-html` feature）。
pub fn normalize_from_html(html: &str) -> Result<NormalizeOutput, RichDocV2Error> {
    normalize_from_html_with_options(html, NormalizeOptions::default())
}

pub fn normalize_from_html_with_options(
    html: &str,
    options: NormalizeOptions,
) -> Result<NormalizeOutput, RichDocV2Error> {
    validate_source_payload_bytes(html)?;
    let doc = html_fragment_to_doc_value(html)?;
    finalize_doc_value(doc, Some(INPUT_FORMAT_HTML), html, options)
}

/// 客户端已持有权威 doc JSON（例如自研编辑器直出）时：仅校验 + 派生。
pub fn normalize_from_doc_json(doc_json: &str) -> Result<NormalizeOutput, RichDocV2Error> {
    validate_doc_json(doc_json)?;
    let v: Value = serde_json::from_slice(doc_json.as_bytes())
        .map_err(|e| RichDocV2Error::InvalidJson(e.to_string()))?;
    let derived = derive_from_value(&v)?;
    Ok(NormalizeOutput::from_parts(
        doc_json.to_string(),
        derived,
        None,
        None,
    ))
}

fn finalize_doc_value(
    doc: Value,
    input_format: Option<&str>,
    source_snapshot: &str,
    options: NormalizeOptions,
) -> Result<NormalizeOutput, RichDocV2Error> {
    let doc_json = serde_json::to_string(&doc)
        .map_err(|e| RichDocV2Error::InvalidStructure(format!("serialize doc: {e}")))?;
    validate_doc_json(&doc_json)?;
    let derived = derive_from_value(&doc)?;
    let snap_key = input_format.unwrap_or("raw");
    let source_payload = if options.include_source_payload {
        Some((snap_key.to_string(), source_snapshot.to_string()))
    } else {
        None
    };
    Ok(NormalizeOutput::from_parts(
        doc_json,
        derived,
        input_format.map(String::from),
        source_payload,
    ))
}

#[cfg(test)]
#[path = "../../../../../tests/unit/domain/content/policy/rich_doc_v2/pipeline/tests.rs"]
mod tests;
