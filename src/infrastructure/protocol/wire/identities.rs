//! JSON representations of the published Engine models.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::people::model::profile::UserProfile;
use crate::domain::people::model::refs::{MemberRef, UserRef};
use crate::domain::people::policy::display_name::{
    DisplayName, NameEntity, NameSource, ParticipantDisplaySnapshot,
};

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "UserRef", rename_all = "camelCase")]
#[schemars(rename = "UserRef")]
struct UserRefWire {
    pub user_id: String,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "MemberRef", rename_all = "camelCase")]
#[schemars(rename = "MemberRef")]
struct MemberRefWire {
    pub conversation_id: String,
    pub user: UserRef,
}

/// 用户资料：显示名称 + 头像，供消息发送者/会话最后一条发送者展示
#[derive(Serialize, Deserialize)]
#[serde(remote = "UserProfile", rename_all = "camelCase")]
struct UserProfileWire {
    pub user_id: String,
    /// 展示用名称（昵称或业务 display_name）
    pub nickname: String,
    /// 头像 URL
    pub avatar_url: String,
    /// 当前用户给这个账号起的私有标签（业务层里的好友备注）；人名解析链里排第一。
    #[serde(default)]
    pub alias: String,
}

/// Where a [`DisplayName::Named`] text came from. For tests and diagnostics only:
/// hosts render every named value the same way.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "NameSource", rename_all = "camelCase")]
#[schemars(rename = "NameSource")]
enum NameSourceWire {
    /// The private label the current user gave the account.
    Alias,
    /// The account's name inside this conversation.
    MemberNickname,
    /// The account's own name in the identity cache.
    Profile,
    /// The sender name a message carried when it was sent.
    Snapshot,
    /// The private label the current user gave the conversation.
    Remark,
    /// The conversation's business name.
    Name,
}

/// What an unnamed value names; follows [`ConversationType`].
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "NameEntity", rename_all = "camelCase")]
#[schemars(rename = "NameEntity")]
enum NameEntityWire {
    Person,
    Group,
    System,
    Ai,
    Customer,
    Channel,
    Broadcast,
    Temp,
}

/// The final name of a person or a conversation, ready for the kit to render.
///
/// Wire (camelCase JSON, tagged by `kind`):
/// - `{"kind":"named","text":"Alice","source":"alias"}`
/// - `{"kind":"members","names":["Zhang San","Li Si"],"total":12}`: an unnamed
///   group titled by up to three of its named members (never the current user);
///   `total` counts every member, the current user included.
/// - `{"kind":"unnamed","entity":"person","idTail":"9876"}`: `idTail` is
///   [`id_tail`] of the id, empty when there is no id (and for unnamed groups).
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "DisplayName", tag = "kind", rename_all = "camelCase")]
#[schemars(rename = "DisplayName")]
enum DisplayNameWire {
    Named {
        text: String,
        source: NameSource,
    },
    Members {
        names: Vec<String>,
        total: u32,
    },
    #[serde(rename_all = "camelCase")]
    Unnamed {
        entity: NameEntity,
        id_tail: String,
    },
}

/// The name an account has inside one conversation, as a business SDK tells the
/// core (a group nickname). An empty `nickname` clears it.
#[derive(Serialize, Deserialize)]
#[serde(remote = "ParticipantDisplaySnapshot", rename_all = "camelCase")]
struct ParticipantDisplaySnapshotWire {
    pub conversation_id: String,
    pub user_id: String,
    pub nickname: String,
}

model_wire!(UserRef, UserRefWire);
model_wire!(MemberRef, MemberRefWire);
model_json!(UserProfile, UserProfileWire);
model_wire!(NameSource, NameSourceWire);
model_wire!(NameEntity, NameEntityWire);
model_wire!(DisplayName, DisplayNameWire);
model_json!(ParticipantDisplaySnapshot, ParticipantDisplaySnapshotWire);
