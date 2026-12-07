use super::ContentBuilder;
use crate::domain::content::policy::rich_doc_v2::{
    RichDocV2Error, pipeline::CONTENT_SCHEMA_RICH_DOC, validate_doc_json,
};
use flare_im_core_protocol_grpc_types::common::{MessageContent, MessageType, RichTextContent};

impl ContentBuilder {
    /// 构建富文本：`doc_json` 在 `content_schema == rich_doc` 时走 [`crate::domain::content::policy::rich_doc_v2::validate_doc_json`]。
    pub fn try_rich_doc(
        doc_json: impl Into<String>,
        content_schema: impl Into<String>,
        plain_text: impl Into<String>,
    ) -> Result<Self, RichDocV2Error> {
        let doc_json = doc_json.into();
        let content_schema = content_schema.into();
        if content_schema == CONTENT_SCHEMA_RICH_DOC {
            validate_doc_json(&doc_json)?;
        }
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::RichText(
                    RichTextContent {
                        doc_json,
                        content_schema,
                        plain_text: plain_text.into(),
                        input_format: None,
                        source_attributes: std::collections::HashMap::new(),
                        input_format_version: None,
                        title: None,
                        search_text: None,
                        render_hints_json: None,
                    },
                ),
            ),
        };
        Ok(Self {
            message_type: MessageType::RichText,
            content: Some(content),
        })
    }

    pub fn rich_text_input_format(mut self, v: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::RichText(
                    ref mut r,
                ),
            ) = c.content
        {
            r.input_format = Some(v.into());
        }
        self
    }

    pub fn rich_text_input_format_version(mut self, v: i32) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::RichText(
                    ref mut r,
                ),
            ) = c.content
        {
            r.input_format_version = Some(v);
        }
        self
    }

    pub fn rich_text_source_payload_entry(
        mut self,
        key: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::RichText(
                    ref mut r,
                ),
            ) = c.content
        {
            r.source_attributes.insert(key.into(), value.into());
        }
        self
    }

    /// 长文标题（`RichTextContent.title`）；`None` 或空串会写入 `None`。
    pub fn rich_text_title(mut self, title: Option<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::RichText(
                    ref mut r,
                ),
            ) = c.content
        {
            r.title = title
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
        }
        self
    }

    /// SDK 派生检索串（`RichTextContent.search_text`）。
    pub fn rich_text_search_text(mut self, search_text: Option<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::RichText(
                    ref mut r,
                ),
            ) = c.content
        {
            r.search_text = search_text
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
        }
        self
    }

    /// 渲染提示 JSON 字符串（`RichTextContent.render_hints_json`）。
    pub fn rich_text_render_hints_json(mut self, render_hints_json: Option<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::RichText(
                    ref mut r,
                ),
            ) = c.content
        {
            r.render_hints_json = render_hints_json
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
        }
        self
    }
}
