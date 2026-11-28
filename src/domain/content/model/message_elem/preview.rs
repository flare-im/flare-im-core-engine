use super::plugin::{PLUGIN_MESSAGE_CARD_TYPE, plugin_card_envelope};
use super::{CustomElem, Elem, image_elem_is_motion};
use crate::domain::content::policy::preview_storage::{
    PreviewStoragePayload, decode_or_user_text, keys, localizable_notification_preview,
    localizable_system_preview,
};
use serde_json::{Map, Value, json};

/// 将 [`Elem`] 转为存储用 i18n 载荷（稳定 `k` + 参数 `a`）。
pub fn elem_preview_storage_payload(elem: &Elem) -> PreviewStoragePayload {
    use Elem::*;
    match elem {
        Text(t) => {
            let mut a = Map::new();
            a.insert("t".into(), Value::String(t.text.clone()));
            PreviewStoragePayload {
                k: keys::USER_TEXT.to_string(),
                a,
            }
        }
        RichText(r) => {
            let mut a = Map::new();
            if let Some(title) = r.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                a.insert("title".into(), Value::String(title.to_string()));
            }
            let body = r.plain_text.trim();
            if !body.is_empty() {
                a.insert("body".into(), Value::String(body.to_string()));
            }
            PreviewStoragePayload {
                k: keys::RICH_TEXT.to_string(),
                a,
            }
        }
        File(f) => {
            let mut a = Map::new();
            if !f.file_name.is_empty() {
                a.insert("n".into(), Value::String(f.file_name.clone()));
            }
            PreviewStoragePayload {
                k: keys::FILE.to_string(),
                a,
            }
        }
        Image(i) => {
            let mut a = Map::new();
            if image_elem_is_motion(i) {
                a.insert("m".into(), Value::Bool(true));
            }
            if !i.description.trim().is_empty() {
                a.insert("d".into(), Value::String(i.description.clone()));
            }
            PreviewStoragePayload {
                k: keys::IMAGE.to_string(),
                a,
            }
        }
        Video(v) => {
            let mut a = Map::new();
            if !v.description.trim().is_empty() {
                a.insert("d".into(), Value::String(v.description.clone()));
            }
            PreviewStoragePayload {
                k: keys::VIDEO.to_string(),
                a,
            }
        }
        Audio(aud) => {
            let mut a = Map::new();
            if !aud.description.trim().is_empty() {
                a.insert("d".into(), Value::String(aud.description.clone()));
            }
            PreviewStoragePayload {
                k: keys::AUDIO.to_string(),
                a,
            }
        }
        Location(l) => {
            let mut a = Map::new();
            let label = if !l.title.is_empty() {
                l.title.as_str()
            } else if !l.address.is_empty() {
                l.address.as_str()
            } else {
                ""
            };
            if !label.is_empty() {
                a.insert("label".into(), Value::String(label.to_string()));
            }
            PreviewStoragePayload {
                k: keys::LOCATION.to_string(),
                a,
            }
        }
        Card(c) => {
            let mut a = Map::new();
            let label = if !c.title.is_empty() {
                c.title.as_str()
            } else if !c.id.is_empty() {
                c.id.as_str()
            } else {
                ""
            };
            if !label.is_empty() {
                a.insert("label".into(), Value::String(label.to_string()));
            }
            PreviewStoragePayload {
                k: keys::CARD.to_string(),
                a,
            }
        }
        Sticker(_) => PreviewStoragePayload {
            k: keys::STICKER.to_string(),
            a: Map::new(),
        },
        Emoji(e) => {
            let mut a = Map::new();
            a.insert("e".into(), Value::String(e.emoji.clone()));
            PreviewStoragePayload {
                k: keys::EMOJI.to_string(),
                a,
            }
        }
        Quote(q) => {
            if let Some(ref c) = q.current_content {
                let inner = elem_preview_storage_payload(c);
                if !inner.is_empty_for_last_preview() {
                    let mut a = Map::new();
                    a.insert(
                        "inner".into(),
                        serde_json::to_value(&inner).unwrap_or(Value::Null),
                    );
                    return PreviewStoragePayload {
                        k: keys::QUOTE.to_string(),
                        a,
                    };
                }
            }
            if !q.quoted_text_preview.trim().is_empty() {
                decode_or_user_text(&q.quoted_text_preview)
            } else {
                PreviewStoragePayload {
                    k: keys::QUOTE.to_string(),
                    a: Map::new(),
                }
            }
        }
        LinkCard(l) => {
            let mut a = Map::new();
            if !l.title.trim().is_empty() {
                a.insert("t".into(), Value::String(l.title.clone()));
            }
            PreviewStoragePayload {
                k: keys::LINK.to_string(),
                a,
            }
        }
        Forward(f) => {
            let n = f.items.len();
            if n == 0 {
                PreviewStoragePayload {
                    k: keys::FORWARD_EMPTY.to_string(),
                    a: Map::new(),
                }
            } else if n == 1 {
                if let Some(ref c) = f.items[0].content {
                    elem_preview_storage_payload(c)
                } else {
                    user_text_preview(&f.items[0].plain_text)
                }
            } else {
                let mut a = Map::new();
                a.insert("n".into(), json!(n as u64));
                if let Some(ref c) = f.items[0].content {
                    let first = elem_preview_storage_payload(c);
                    if let Ok(v) = serde_json::to_value(&first) {
                        a.insert("first".into(), v);
                    }
                } else if !f.items[0].plain_text.is_empty() {
                    let first = user_text_preview(&f.items[0].plain_text);
                    if let Ok(v) = serde_json::to_value(&first) {
                        a.insert("first".into(), v);
                    }
                }
                PreviewStoragePayload {
                    k: keys::FORWARD_MANY.to_string(),
                    a,
                }
            }
        }
        Thread(t) => {
            let mut a = Map::new();
            if !t.thread_title.trim().is_empty() {
                a.insert("t".into(), Value::String(t.thread_title.clone()));
            }
            PreviewStoragePayload {
                k: keys::THREAD.to_string(),
                a,
            }
        }
        MiniProgram(m) => {
            let mut a = Map::new();
            if !m.title.trim().is_empty() {
                a.insert("t".into(), Value::String(m.title.clone()));
            }
            PreviewStoragePayload {
                k: keys::MINI_PROGRAM.to_string(),
                a,
            }
        }
        ImageGroup(_) => PreviewStoragePayload {
            k: keys::IMAGE_GROUP.to_string(),
            a: Map::new(),
        },
        System(s) => localizable_system_preview(&s.event_kind, &s.body, &s.data),
        Notification(n) => {
            localizable_notification_preview(&n.notification_type, &n.title, &n.body, &n.data)
        }
        Vote(_) => PreviewStoragePayload {
            k: keys::VOTE.to_string(),
            a: Map::new(),
        },
        Task(t) => {
            let mut a = Map::new();
            if !t.title.trim().is_empty() {
                a.insert("t".into(), Value::String(t.title.clone()));
            }
            PreviewStoragePayload {
                k: keys::TASK.to_string(),
                a,
            }
        }
        Schedule(_) => PreviewStoragePayload {
            k: keys::SCHEDULE.to_string(),
            a: Map::new(),
        },
        Announcement(ann) => {
            let mut map = Map::new();
            if !ann.title.trim().is_empty() {
                map.insert("t".into(), Value::String(ann.title.clone()));
            }
            PreviewStoragePayload {
                k: keys::ANNOUNCEMENT.to_string(),
                a: map,
            }
        }
        Custom(c) => {
            let mut a = Map::new();
            let text = plugin_card_preview(c).unwrap_or_else(|| c.description.trim().to_owned());
            if !text.is_empty() {
                a.insert("d".into(), Value::String(text));
            }
            PreviewStoragePayload {
                k: keys::CUSTOM.to_string(),
                a,
            }
        }
        Placeholder(p) => {
            let mut a = Map::new();
            if !p.fallback_text.trim().is_empty() {
                a.insert("t".into(), Value::String(p.fallback_text.clone()));
            }
            PreviewStoragePayload {
                k: keys::PLACEHOLDER.to_string(),
                a,
            }
        }
    }
}

/// 插件卡的摘要：`[插件名] 卡片摘要`，都取自卡片信封——卡片摘要是插件为卡片声明的回退文本，插件名是平台
/// 代发时写入的清单名称；缺哪个就只用另一个。信封无效时为 `None`（按普通自定义消息处理）。信封里的卡片
/// 数据（`payload`）与状态层都不读，所以摘要里只有插件自己公开的文字。
fn plugin_card_preview(custom: &CustomElem) -> Option<String> {
    if custom.r#type != PLUGIN_MESSAGE_CARD_TYPE {
        return None;
    }
    let envelope = plugin_card_envelope(&custom.payload)?;
    let name = envelope
        .display_name
        .as_deref()
        .map(str::trim)
        .unwrap_or_default();
    let summary = envelope.summary.trim();
    Some(match (name.is_empty(), summary.is_empty()) {
        (false, false) => format!("[{name}] {summary}"),
        (false, true) => format!("[{name}]"),
        (true, _) => summary.to_owned(),
    })
}

/// 列表摘要：JSON 字符串形态，与 [`elem_preview_storage_payload`] 一致；供 `messages.text`、`quote_preview` 等持久化，
/// 由展示端按读者语言翻译。
pub fn elem_plain_summary(elem: &Elem) -> String {
    serde_json::to_string(&elem_preview_storage_payload(elem)).unwrap_or_default()
}

/// 转发条目的 `plain_text`：这条消息不随读者语言变化的可读文字，与会话列表摘要同一套规则
/// （[`PreviewStoragePayload::verbatim_text`]）。插件卡是「[插件名] 卡片摘要」，不读卡片数据，卡片里的金额不会进来；
/// 只能用类型词表达的消息（无说明的图片、文件、贴纸、投票…）为空串，展示端按条目里的完整内容在读者语言里补。
pub fn elem_plain_text(elem: &Elem) -> String {
    elem_preview_storage_payload(elem).verbatim_text()
}

/// 转发条目已有的可读文字作为正文摘要（条目没有内容时用）。
fn user_text_preview(text: &str) -> PreviewStoragePayload {
    let mut a = Map::new();
    if !text.trim().is_empty() {
        a.insert("t".into(), Value::String(text.to_string()));
    }
    PreviewStoragePayload {
        k: keys::USER_TEXT.to_string(),
        a,
    }
}
