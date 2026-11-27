//! 待发消息的会话路由与转发前检查：按本地会话写入 channel 与类型、建群前带成员表，
//! 解析正文提及，拒掉不能转发的源消息并给它们补发送者名。只构建，不发送。

use std::sync::Arc;

use crate::domain::content::MessageBuilderService;
use crate::domain::conversation::id as conversation_id;
use crate::domain::message::model::IMMessage;
use crate::domain::{ConversationIdentityService, ConversationStore, UserReader};
use crate::error::{CoreSdkError, ErrorCode, Result};

/// 是否需要随消息携带整张成员表(`group_member_ids`)。
///
/// ad-hoc 用户集合群(`ext["group_source"]=="user_ids"`)的成员集合**恒定**(conversation_id=hash(成员集),
/// 加减成员即是另一个 conversation_id),服务端首条消息即建群并永久持有成员。故仅在**尚未建群**
/// (`max_seq==0` —— 还没有任何带服务端 seq 的消息落地;乐观消息 seq=0 不计)时随消息带成员表用于建群;
/// 一旦建立(`max_seq>0`)即省略,使每条消息回到 O(1):避免 `group_member_ids` 整表膨胀穿 WAL/NATS/投递,
/// 并让 ingest 的 ensure 缓存生效(participants 仅发送者 → 命中缓存,跳过 O(成员) 的 CreateConversation)。
/// 命名/可变成员群不在此优化内,仍按原样携带。同发送者消息经可靠队列**有序**到达,首条(带成员表)必先于
/// 后续(省略)被服务端处理,且失败重试沿用首条原始载荷,故省略不会丢成员。
fn needs_member_roster(conv: &crate::domain::Conversation) -> bool {
    let is_user_set_group = conv
        .ext
        .get("group_source")
        .map(|source| source == "user_ids")
        .unwrap_or(false);
    // 已建群的判据(任一即可):① 显式建群 RPC 成功(get_group_by_user_ids 置 group_server_established=1)——
    // 这样**首条消息**就不带成员表;② 已有带服务端 seq 的消息落地(max_seq>0)——RPC 失败兜底路径建群后亦不再带。
    let server_established = conv
        .ext
        .get("group_server_established")
        .map(|v| v == "1")
        .unwrap_or(false)
        || conv.max_seq > 0;
    !(is_user_set_group && server_established)
}

/// 插件卡片能不能转发：它在当前授权目录里的 message-content 贡献声明了 `forwardable`。
#[async_trait::async_trait]
pub(crate) trait ForwardableCards: Send + Sync {
    async fn forwardable(&self, card: &flare_im_plugin_protocol::ui::PluginMessage) -> bool;
}

#[derive(Clone)]
pub(crate) struct MessageDraftRouting {
    conversations: Arc<dyn ConversationStore>,
    /// 身份缓存：转发记录给源消息的发送者补名字。
    profiles: Arc<dyn UserReader>,
    /// 插件卡片的可转发判定（授权目录）；没有时插件卡片一律不能转发。
    plugin_cards: Option<Arc<dyn ForwardableCards>>,
}

impl MessageDraftRouting {
    pub(crate) fn new(
        conversations: Arc<dyn ConversationStore>,
        profiles: Arc<dyn UserReader>,
    ) -> Self {
        Self {
            conversations,
            profiles,
            plugin_cards: None,
        }
    }

    pub(crate) fn with_forwardable_cards(mut self, cards: Arc<dyn ForwardableCards>) -> Self {
        self.plugin_cards = Some(cards);
        self
    }

    /// 转发的每条源消息都必须能转发（[`crate::domain::message_actions::message_forwardable`]，菜单的
    /// 「转发」读的是同一条规则）：有一条不能就整个拒掉，并按 id（服务端 id，没有时客户端 id，每条一次）
    /// 点名在 `refusedMessageIds` 里，不静默跳过——跳过的话，选了几条、记录里少几条，用户无从知道。
    pub(crate) async fn refuse_unforwardable(&self, sources: &[IMMessage]) -> Result<()> {
        let mut refused = Vec::new();
        for source in sources {
            let plugin_forwardable = match (source.plugin_message(), &self.plugin_cards) {
                (Some(card), Some(cards)) => cards.forwardable(&card).await,
                _ => false,
            };
            if !crate::domain::message_actions::message_forwardable(source, plugin_forwardable) {
                let server_id = source.server_id.trim();
                let id = if server_id.is_empty() {
                    source.client_msg_id.trim()
                } else {
                    server_id
                };
                if !refused.iter().any(|seen| seen == id) {
                    refused.push(id.to_owned());
                }
            }
        }
        if refused.is_empty() {
            return Ok(());
        }
        let refusal = CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            format!(
                "sdk.message.forward.not_forwardable: {}",
                refused.join(", ")
            ),
        );
        Err(crate::error::refusing_messages(refusal, &refused))
    }

    /// 宿主交来的源消息缺发送者名时（没经过时间线读取的身份填充，或读取时缓存里还没有这个人），按 sender_id
    /// 查身份缓存补上，与时间线展示同一个名字来源。
    pub(crate) async fn name_forward_sources(&self, sources: &mut [IMMessage]) -> Result<()> {
        let mut missing: Vec<String> = sources
            .iter()
            .filter(|source| MessageBuilderService::forward_sender_name(source).is_none())
            .map(|source| source.sender_id.trim().to_owned())
            .filter(|id| !id.is_empty())
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        missing.sort();
        missing.dedup();
        let profiles = self.profiles.get_many(&missing).await?;
        for source in sources.iter_mut() {
            if MessageBuilderService::forward_sender_name(source).is_some() {
                continue;
            }
            // 人名解析链（别名、资料名）；没有名字就不写，展示端按无名渲染，不把 id 当名字。
            if let Some(profile) = profiles.get(source.sender_id.trim())
                && let Some(name) = crate::domain::resolve_person_name(
                    &source.sender_id,
                    &profile.name_candidates(),
                    None,
                )
                .text()
            {
                source.sender_display_name = name.to_owned();
            }
        }
        Ok(())
    }

    pub(crate) async fn route_message(
        &self,
        conversation_id: &str,
        mut msg: IMMessage,
        current_user_id: &str,
    ) -> Result<IMMessage> {
        let Some(mut conv) = self.conversations.get(conversation_id).await? else {
            // A recipient already authorized on the server can address this CID
            // before its local summary arrives. The server resolves membership.
            if let Ok(kind) = conversation_id::validate_conversation_id(conversation_id) {
                msg.conversation_type = kind as i32;
                msg.channel_id.clear();
            }
            return Ok(msg);
        };

        if conv.conversation_type.is_single_chat_conversation() {
            let peer_hint = conv
                .participants
                .iter()
                .chain(conv.member_preview.iter())
                .map(|p| p.user_id.trim())
                .find(|id| !id.is_empty() && *id != current_user_id)
                .map(ToOwned::to_owned);
            if ConversationIdentityService::repair_single_chat_channel(
                &mut conv,
                current_user_id,
                peer_hint.as_deref(),
            ) {
                self.conversations.save_one(&conv).await?;
            }
        }

        msg.channel_id = conv.channel_id.clone();
        msg.conversation_type = conv.conversation_type.to_proto_int();
        if conv.conversation_type.is_group_chat_conversation() && needs_member_roster(&conv) {
            let participant_ids = conv
                .participants
                .iter()
                .map(|p| p.user_id.trim())
                .filter(|id| !id.is_empty())
                .collect::<Vec<_>>()
                .join(",");
            let member_ids = if participant_ids.is_empty() {
                conv.ext
                    .get("group_member_ids")
                    .cloned()
                    .unwrap_or_default()
            } else {
                participant_ids
            };
            if !member_ids.trim().is_empty() {
                msg.attributes
                    .entry("group_member_ids".to_string())
                    .or_insert(member_ids);
            }
        }

        Ok(msg)
    }

    /// 按会话成员名册解析正文里的提及。取不到会话时只解析 `@全员`
    /// （它不依赖名册），不因为名册缺失而整体失效。
    pub(crate) async fn resolve_text_mentions(
        &self,
        conversation_id: &str,
        text: &str,
        sender_id: &str,
        explicit_user_ids: &[String],
    ) -> Vec<crate::domain::content::TextMention> {
        // 正文里没有 '@' 就什么都不用做 —— 绝大多数消息都是这样。
        //
        // 这里原本无条件读一次会话存储再组名册：在 web 上那是一次 IndexedDB 读，
        // 还要排进 WASM 的单槽 invoke 队列，实测把「点击→上屏」从 92ms 推到 601ms，
        // 而发送→上屏的预算是 **16ms**（下一帧）。热路径上不能有这种无条件 I/O。
        if !text.contains('@') {
            return Vec::new();
        }

        let mut candidates: Vec<crate::domain::content::MentionCandidate> = Vec::new();
        if let Ok(Some(conv)) = self.conversations.get(conversation_id).await {
            // participants 与 member_preview 同型，合并成一份名册；
            // 大群里 participants 可能被截断，member_preview 常是补充来源。
            for p in conv.participants.iter().chain(conv.member_preview.iter()) {
                let id = p.user_id.trim();
                // 自己不算被提及。
                if id.is_empty() || id == sender_id {
                    continue;
                }
                let nickname = p.nickname.trim();
                match candidates.iter_mut().find(|c| c.user_id == id) {
                    Some(existing) => {
                        if !nickname.is_empty()
                            && !existing.display_names.iter().any(|n| n == nickname)
                        {
                            existing.display_names.push(nickname.to_string());
                        }
                    }
                    None => candidates.push(crate::domain::content::MentionCandidate {
                        user_id: id.to_string(),
                        display_names: if nickname.is_empty() {
                            Vec::new()
                        } else {
                            vec![nickname.to_string()]
                        },
                    }),
                }
            }
        }
        // The stored roster may only contain IDs and group nicknames. The member
        // picker also shows aliases and profile names from the local identity cache.
        let ids: Vec<_> = candidates
            .iter()
            .map(|candidate| candidate.user_id.clone())
            .collect();
        if !ids.is_empty()
            && let Ok(profiles) = self.profiles.get_many(&ids).await
        {
            for candidate in &mut candidates {
                let Some(profile) = profiles.get(&candidate.user_id) else {
                    continue;
                };
                let names = profile.name_candidates();
                for name in [names.alias.trim(), names.profile_name.trim()] {
                    if !name.is_empty()
                        && !candidate
                            .display_names
                            .iter()
                            .any(|existing| existing == name)
                    {
                        candidate.display_names.push(name.to_owned());
                    }
                }
            }
        }
        for id in explicit_user_ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
        {
            if !candidates.iter().any(|candidate| candidate.user_id == id) {
                candidates.push(crate::domain::content::MentionCandidate {
                    user_id: id.to_owned(),
                    display_names: Vec::new(),
                });
            }
        }
        crate::domain::content::resolve_mentions(text, &candidates)
    }
}

#[cfg(test)]
mod needs_member_roster_tests {
    use super::needs_member_roster;
    use crate::domain::Conversation;

    fn user_set_group(max_seq: u64) -> Conversation {
        let mut conv = Conversation::from_conversation_id("2ATESTGROUPCID0001".to_string());
        conv.ext
            .insert("group_source".to_string(), "user_ids".to_string());
        conv.max_seq = max_seq;
        conv
    }

    #[test]
    fn user_set_group_carries_roster_until_established() {
        // 未建群(max_seq==0):必须带成员表用于服务端建群。
        assert!(needs_member_roster(&user_set_group(0)));
    }

    #[test]
    fn user_set_group_omits_roster_after_established() {
        // 已建群(max_seq>0):成员恒定、服务端已持有 → 省略,回到 O(1)。
        assert!(!needs_member_roster(&user_set_group(7)));
    }

    #[test]
    fn user_set_group_omits_roster_when_server_established_flag_set() {
        // 显式建群 RPC 成功 → 即便 max_seq==0(尚无消息),首条消息也不带成员表。
        let mut conv = user_set_group(0);
        conv.ext
            .insert("group_server_established".to_string(), "1".to_string());
        assert!(!needs_member_roster(&conv));
    }

    #[test]
    fn non_user_set_group_always_carries_roster() {
        // 非 ad-hoc 用户集合群(无 group_source 标记,可能可变成员)即便已建群也按原样携带,不受优化影响。
        let mut conv = Conversation::from_conversation_id("2ATESTGROUPCID0002".to_string());
        conv.max_seq = 99;
        assert!(needs_member_roster(&conv));
    }
}
