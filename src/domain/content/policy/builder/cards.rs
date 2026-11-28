use super::{APP_CARD_MINI_PROGRAM, BuiltContent, ContentBuilder, app_card, update_json_payload};
use flare_proto::common::{
    ForwardContent, ForwardItem, ForwardMode, LinkCardContent, MessageContent, MessageType,
    QuoteContent, TextContent, ThreadContent,
};
use serde_json::json;

impl ContentBuilder {
    pub fn quote(quoted_message_id: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(flare_proto::common::message_content::Content::Quote(
                std::boxed::Box::new(QuoteContent {
                    quoted_message_id: quoted_message_id.into(),
                    quoted_sender_id: String::new(),
                    quoted_text_preview: String::new(),
                    quoted_content: None,
                    current_content: None,
                }),
            )),
        };
        Self {
            message_type: MessageType::Quote,
            content: Some(content),
        }
    }

    pub fn quoted_sender_id(mut self, s: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::Quote(ref mut q)) = c.content
        {
            q.quoted_sender_id = s.into();
        }
        self
    }

    pub fn quoted_text_preview(mut self, s: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::Quote(ref mut q)) = c.content
        {
            q.quoted_text_preview = s.into();
        }
        self
    }

    pub fn quoted_content(mut self, content: MessageContent) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::Quote(ref mut q)) = c.content
        {
            q.quoted_content = Some(Box::new(content));
        }
        self
    }

    pub fn quoted(mut self, content: BuiltContent) -> Self {
        self = self.quoted_content(content.inner);
        self
    }

    pub fn current_text(mut self, s: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::Quote(ref mut q)) = c.content
        {
            q.current_content = Some(Box::new(MessageContent {
                content: Some(flare_proto::common::message_content::Content::Text(
                    flare_proto::common::TextContent {
                        text: s.into(),
                        mentions: Vec::new(),
                    },
                )),
            }));
        }
        self
    }

    pub fn current_content(mut self, content: MessageContent) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::Quote(ref mut q)) = c.content
        {
            // 防止出现 Quote 套 Quote，避免展示与摘要链路歧义。
            let is_quote = matches!(
                content.content,
                Some(flare_proto::common::message_content::Content::Quote(_))
            );
            q.current_content = if is_quote {
                None
            } else {
                Some(Box::new(content))
            };
        }
        self
    }

    pub fn current(mut self, content: BuiltContent) -> Self {
        if content.message_type == MessageType::Quote {
            return self;
        }
        self = self.current_content(content.inner);
        self
    }

    pub fn thread(thread_id: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(flare_proto::common::message_content::Content::Thread(
                std::boxed::Box::new(ThreadContent {
                    thread_id: thread_id.into(),
                    thread_title: String::new(),
                    root_content: None,
                    attributes: std::collections::HashMap::new(),
                }),
            )),
        };
        Self {
            message_type: MessageType::Thread,
            content: Some(content),
        }
    }

    pub fn thread_title(mut self, s: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::Thread(ref mut t)) =
                c.content
        {
            t.thread_title = s.into();
        }
        self
    }

    pub fn forward(mode: ForwardMode, title: Option<String>, items: Vec<ForwardItem>) -> Self {
        let content = MessageContent {
            content: Some(flare_proto::common::message_content::Content::Forward(
                ForwardContent {
                    mode: mode as i32,
                    title,
                    items,
                },
            )),
        };
        Self {
            message_type: MessageType::Forward,
            content: Some(content),
        }
    }

    pub fn forward_title(mut self, s: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::Forward(ref mut f)) =
                c.content
        {
            let t = s.into();
            f.title = if t.trim().is_empty() { None } else { Some(t) };
        }
        self
    }

    pub fn link_card(url: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(flare_proto::common::message_content::Content::LinkCard(
                LinkCardContent {
                    url: url.into(),
                    title: String::new(),
                    description: String::new(),
                    thumbnail_url: String::new(),
                    site_name: String::new(),
                },
            )),
        };
        Self {
            message_type: MessageType::LinkCard,
            content: Some(content),
        }
    }

    pub fn link_card_thumbnail_url(mut self, u: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::LinkCard(ref mut l)) =
                c.content
        {
            l.thumbnail_url = u.into();
        }
        self
    }

    pub fn link_card_site_name(mut self, s: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::LinkCard(ref mut l)) =
                c.content
        {
            l.site_name = s.into();
        }
        self
    }

    pub fn title(mut self, t: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content {
            match c.content {
                Some(flare_proto::common::message_content::Content::LinkCard(ref mut l)) => {
                    l.title = t.into();
                }
                Some(flare_proto::common::message_content::Content::AppCard(ref mut m))
                    if m.card_type == APP_CARD_MINI_PROGRAM =>
                {
                    m.title = t.into();
                }
                Some(flare_proto::common::message_content::Content::Location(ref mut loc)) => {
                    loc.title = t.into();
                }
                Some(flare_proto::common::message_content::Content::Card(ref mut card)) => {
                    card.title = t.into();
                }
                _ => {}
            }
        }
        self
    }

    pub fn page_path(mut self, p: impl Into<String>) -> Self {
        let page_path = p.into();
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::AppCard(ref mut m)) =
                c.content
            && m.card_type == APP_CARD_MINI_PROGRAM
        {
            update_json_payload(m, "page_path", json!(page_path));
        }
        self
    }

    pub fn mini_program(app_id: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(flare_proto::common::message_content::Content::AppCard(
                app_card(app_id, APP_CARD_MINI_PROGRAM, String::new()),
            )),
        };
        Self {
            message_type: MessageType::AppCard,
            content: Some(content),
        }
    }

    pub fn mini_program_thumbnail_url(mut self, u: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::AppCard(ref mut m)) =
                c.content
            && m.card_type == APP_CARD_MINI_PROGRAM
        {
            m.thumbnail_url = u.into();
        }
        self
    }

    /// 合并 `MiniProgramContent.attributes`（跳过空 key）。
    pub fn mini_program_extend_extra(
        mut self,
        entries: std::collections::HashMap<String, String>,
    ) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_proto::common::message_content::Content::AppCard(ref mut m)) =
                c.content
            && m.card_type == APP_CARD_MINI_PROGRAM
        {
            for (k, v) in entries {
                let k = k.trim().to_string();
                if !k.is_empty() {
                    m.attributes.insert(k, v);
                }
            }
        }
        self
    }
}
