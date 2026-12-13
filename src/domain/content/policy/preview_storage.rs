//! 会话列表摘要、`messages.text`、`quote_preview` 等持久化字段使用的**稳定 i18n 载荷**（非展示文案）。
//!
//! 序列化形态（单列字符串，如 SQLite `TEXT`）：
//! `{"k":"im.preview.image","a":{"d":"说明","m":true}}`
//!
//! - **`k`**：应用端用于查表翻译的稳定 key（勿改语义；新增类型请追加新 key）。
//! - **`a`**：可选参数；常用短键：`t` 正文/标题类、`ik` i18n 主键、`ek` 短 event_kind、`p` 插值对象、`fb` 服务端回退文案、`d` 说明、`n` 文件名或数量、`pv` 插件卡按语言的一行…
//!
//! 历史数据若为**非 JSON 纯文本**，应用端应原样展示；新写入均为上述 JSON。

use serde_json::Map;
use serde_json::Value;
use std::collections::HashMap;

/// 稳定预览类型 key（供各端 i18n 映射）。
pub mod keys {
    pub const USER_TEXT: &str = "im.preview.user_text";
    pub const RICH_TEXT: &str = "im.preview.rich_text";
    pub const FILE: &str = "im.preview.file";
    pub const IMAGE: &str = "im.preview.image";
    pub const VIDEO: &str = "im.preview.video";
    pub const AUDIO: &str = "im.preview.audio";
    pub const LOCATION: &str = "im.preview.location";
    pub const CARD: &str = "im.preview.card";
    pub const STICKER: &str = "im.preview.sticker";
    pub const EMOJI: &str = "im.preview.emoji";
    pub const QUOTE: &str = "im.preview.quote";
    pub const LINK: &str = "im.preview.link";
    pub const FORWARD_EMPTY: &str = "im.preview.forward_empty";
    pub const FORWARD_MANY: &str = "im.preview.forward_many";
    pub const THREAD: &str = "im.preview.thread";
    pub const IMAGE_GROUP: &str = "im.preview.image_group";
    pub const SYSTEM: &str = "im.preview.system";
    pub const NOTIFICATION: &str = "im.preview.notification";
    pub const CUSTOM: &str = "im.preview.custom";
    pub const PLACEHOLDER: &str = "im.preview.placeholder";
    /// 解码失败或 `MessageContent` 无 oneof 时使用。
    pub const UNKNOWN: &str = "im.preview.unknown";
}

#[derive(Debug, Clone)]
pub struct PreviewStoragePayload {
    pub k: String,
    pub a: PreviewArguments,
}

/// Arguments for the stored preview. Short field names are part of the persisted JSON.
#[derive(Debug, Clone, Default)]
pub struct PreviewArguments {
    pub description: Option<String>,
    pub emoji: Option<String>,
    pub event_kind: Option<String>,
    pub fallback: Option<String>,
    pub first: Option<Box<PreviewStoragePayload>>,
    pub i18n_key: Option<String>,
    pub inner: Option<Box<PreviewStoragePayload>>,
    pub body: Option<String>,
    pub label: Option<String>,
    pub motion: Option<bool>,
    pub name_or_count: Option<PreviewNameOrCount>,
    pub interpolation: Option<PreviewInterpolation>,
    pub text: Option<String>,
    pub title: Option<String>,
    /// A plugin card's line by language tag of its document, `""` for the
    /// declared one (`UiCatalog::previews`); hosts pick the reader's and fall
    /// back to `description`.
    pub localized: Option<std::collections::BTreeMap<String, String>>,
}

impl PreviewArguments {
    pub(crate) fn is_empty(&self) -> bool {
        self.description.is_none()
            && self.emoji.is_none()
            && self.event_kind.is_none()
            && self.fallback.is_none()
            && self.first.is_none()
            && self.i18n_key.is_none()
            && self.inner.is_none()
            && self.body.is_none()
            && self.label.is_none()
            && self.motion.is_none()
            && self.name_or_count.is_none()
            && self.interpolation.is_none()
            && self.text.is_none()
            && self.title.is_none()
            && self.localized.is_none()
    }

    pub(crate) fn file_name(&self) -> Option<&str> {
        match self.name_or_count.as_ref()? {
            PreviewNameOrCount::Name(name) => Some(name),
            PreviewNameOrCount::Count(_) => None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum PreviewNameOrCount {
    Name(String),
    Count(u64),
}

/// Interpolation values belong to the publisher's localization catalog.
#[derive(Debug, Clone)]
pub struct PreviewInterpolation(pub(crate) String);

impl PreviewStoragePayload {
    /// 纯文本且 `t` 为空时，会话列表等场景视为「无摘要」。
    pub fn is_empty_for_last_preview(&self) -> bool {
        if self.k != keys::USER_TEXT {
            return false;
        }
        self.a
            .text
            .as_deref()
            .is_none_or(|text| text.trim().is_empty())
    }

    /// 插件卡按语言的一行（`pv`）是引擎按卡片状态另算、写进 `messages.text` 的，消息内容里没有。
    /// 按内容重算的是同一张卡（同为插件卡、`d` 相同）时沿用 `stored` 里那份，否则列表会退回 `d`。
    pub fn keep_localized_from(&mut self, stored: &str) {
        if self.k != keys::CUSTOM || self.a.localized.is_some() {
            return;
        }
        let prior = decode_or_user_text(stored);
        if prior.k == keys::CUSTOM && prior.a.description == self.a.description {
            self.a.localized = prior.a.localized;
        }
    }

    /// 这条摘要里不随读者语言变化的文字：正文、标题、说明、插件卡的「[插件名] 卡片摘要」（`d`）等，与会话
    /// 列表展示这条摘要时照原样画出的那段一致。只能用读者语言的类型词表达的摘要（无说明的图片、文件、位置、
    /// 名片、表情、贴纸、投票、多条转发，以及按 `ik` 翻译的系统/通知）为空串，由展示端按消息内容补上。
    pub fn verbatim_text(&self) -> String {
        let arg = |value: Option<&str>| {
            value
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let text = match self.k.as_str() {
            keys::USER_TEXT | keys::LINK | keys::THREAD | keys::PLACEHOLDER => {
                arg(self.a.text.as_deref())
            }
            keys::RICH_TEXT => match (arg(self.a.title.as_deref()), arg(self.a.body.as_deref())) {
                (Some(title), Some(body)) => Some(format!("{title} {body}")),
                (title, body) => title.or(body),
            },
            keys::IMAGE | keys::VIDEO | keys::AUDIO | keys::CUSTOM => {
                arg(self.a.description.as_deref())
            }
            keys::QUOTE => self
                .a
                .inner
                .as_ref()
                .map(|inner| inner.verbatim_text())
                .filter(|text| !text.is_empty()),
            keys::SYSTEM | keys::NOTIFICATION if self.a.i18n_key.is_none() => {
                arg(self.a.text.as_deref())
                    .or_else(|| arg(self.a.body.as_deref()))
                    .or_else(|| arg(self.a.title.as_deref()))
            }
            _ => None,
        };
        text.unwrap_or_default()
    }
}

/// 若已是合法 JSON 载荷则解析；否则视为用户可见原文。
pub fn decode_or_user_text(s: &str) -> PreviewStoragePayload {
    let t = s.trim();
    if t.is_empty() {
        return PreviewStoragePayload {
            k: keys::USER_TEXT.to_string(),
            a: PreviewArguments::default(),
        };
    }
    if let Ok(p) = crate::domain::content::policy::json::from_str::<PreviewStoragePayload>(t) {
        return p;
    }
    let a = PreviewArguments {
        text: Some(s.to_string()),
        ..Default::default()
    };
    PreviewStoragePayload {
        k: keys::USER_TEXT.to_string(),
        a,
    }
}

/// 与 [`DecodedContent::Unknown`]、Elem 解析失败等对齐的预览 JSON。
pub fn unknown_preview_json() -> String {
    serde_json::to_string(&PreviewStoragePayload {
        k: keys::UNKNOWN.to_string(),
        a: PreviewArguments::default(),
    })
    .unwrap_or_default()
}

/// 不应写入 `extra.contentText` 的预览（空串、未知类型、历史 `[未知]` 占位）。
pub fn is_redundant_content_text_extra(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return true;
    }
    if t == "[未知]" {
        return true;
    }
    if let Ok(p) = crate::domain::content::policy::json::from_str::<PreviewStoragePayload>(t)
        && p.k == keys::UNKNOWN
    {
        return true;
    }
    false
}

fn resolve_i18n_key(data: &HashMap<String, String>, fallback_key: &str) -> Option<String> {
    data.get("i18n_key")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            let fk = fallback_key.trim();
            if fk.is_empty() {
                None
            } else {
                Some(fk.to_string())
            }
        })
}

fn i18n_params(data: &HashMap<String, String>) -> Option<PreviewInterpolation> {
    let raw = data.get("i18n_params")?;
    let object = serde_json::from_slice::<Map<String, Value>>(raw.as_bytes()).ok()?;
    if object.is_empty() {
        return None;
    }
    serde_json::to_string(&object)
        .ok()
        .map(PreviewInterpolation)
}

fn localizable_preview(
    storage_key: &str,
    fallback_i18n_key: &str,
    title: Option<&str>,
    body: &str,
    data: &HashMap<String, String>,
    include_event_kind: bool,
) -> PreviewStoragePayload {
    let mut a = PreviewArguments::default();
    if let Some(ik) = resolve_i18n_key(data, fallback_i18n_key) {
        a.i18n_key = Some(ik);
        if include_event_kind {
            let ek = fallback_i18n_key.trim();
            if !ek.is_empty() {
                a.event_kind = Some(ek.to_string());
            }
        }
        if let Some(t) = title.filter(|s| !s.trim().is_empty()) {
            a.title = Some(t.to_string());
        }
        a.interpolation = i18n_params(data);
        if !body.trim().is_empty() {
            a.fallback = Some(body.to_string());
        }
    } else if storage_key == keys::SYSTEM {
        if !body.trim().is_empty() {
            a.text = Some(body.to_string());
        }
    } else if !body.trim().is_empty() {
        a.body = Some(body.to_string());
    } else if let Some(t) = title.filter(|s| !s.trim().is_empty()) {
        a.title = Some(t.to_string());
    }
    PreviewStoragePayload {
        k: storage_key.to_string(),
        a,
    }
}

/// 系统消息会话摘要：优先 `data.i18n_key`（客户端翻译），`fb` 为服务端回退文案。
pub fn localizable_system_preview(
    event_kind: &str,
    body: &str,
    data: &HashMap<String, String>,
) -> PreviewStoragePayload {
    localizable_preview(keys::SYSTEM, event_kind, None, body, data, true)
}

/// 应用内通知摘要：优先 `data.i18n_key`，否则 `notification_type` 作翻译键。
pub fn localizable_notification_preview(
    notification_type: &str,
    title: &str,
    body: &str,
    data: &HashMap<String, String>,
) -> PreviewStoragePayload {
    localizable_preview(
        keys::NOTIFICATION,
        notification_type,
        Some(title),
        body,
        data,
        false,
    )
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/content/policy/preview_storage/tests.rs"]
mod tests;
