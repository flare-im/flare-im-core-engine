use crate::domain::message::model::MessageStatus;
use std::sync::Arc;

use tokio::sync::RwLock;

use super::{MessageDraft, account_operation};
use crate::content::MessageBuilderService;
use crate::domain::content::model::message_elem::Elem;
use crate::domain::{UserProfile, UserWriter};
use crate::infrastructure::persistence::MemoryUserProfileStore;
use crate::infrastructure::persistence::memory_im::MemoryConversationStore;

/// A source the host hands over without a name is named from the identity cache by its sender id, as the
/// timeline names it; a cached profile that only has the id as its name, or none at all, names no one.
#[tokio::test]
async fn a_forward_names_unnamed_sources_from_the_identity_cache() {
    let profiles = Arc::new(MemoryUserProfileStore::new());
    profiles
        .save_batch(&[
            UserProfile::new("u-carol").with_nickname("Lab Carol"),
            UserProfile::new("u-dave"),
            UserProfile::new("u-fay")
                .with_nickname("Fay")
                .with_alias("Fay from the lab"),
        ])
        .await
        .expect("profiles");
    let api = MessageDraft::new(
        account_operation(
            Arc::new(RwLock::new("u-alice".to_string())),
            "message builder",
            None,
        ),
        Arc::new(MemoryConversationStore::new()),
        profiles,
        crate::infrastructure::protocol::wire::content::build_draft::<
            crate::runtime::executor::PlatformClock,
        >,
    );
    let source = |sender: &str, display: &str| {
        let mut message =
            MessageBuilderService::build_text("2ATESTGROUPCID0001", sender, "hi", None, false, &[])
                .expect("source");
        message.sender_display_name = display.into();
        message
    };
    let record = api
        .create_forward(
            "2ATESTGROUPCID0001",
            true,
            "",
            vec![
                source("u-carol", ""),
                source("u-dave", ""),
                source("u-erin", ""),
                source("u-bob", "Lab Bob"),
                source("u-fay", ""),
            ],
        )
        .await
        .expect("forward");
    let Some(Elem::Forward(forward)) = record.content else {
        panic!("a forward elem");
    };
    let names: Vec<Option<&str>> = forward
        .items
        .iter()
        .map(|item| item.source_sender_name.as_deref())
        .collect();
    assert_eq!(
        names,
        vec![
            Some("Lab Carol"),
            None,
            None,
            Some("Lab Bob"),
            Some("Fay from the lab")
        ]
    );
}

/// The forwardability the test catalog declares: only these contributions.
struct Declared(&'static [&'static str]);

#[async_trait::async_trait]
impl super::ForwardableCards for Declared {
    async fn forwardable(&self, card: &flare_im_plugin_sdk_protocol::ui::PluginMessage) -> bool {
        self.0.contains(&card.contribution_id.as_str())
    }
}

fn api() -> MessageDraft {
    MessageDraft::new(
        account_operation(
            Arc::new(RwLock::new("u-alice".to_string())),
            "message builder",
            None,
        ),
        Arc::new(MemoryConversationStore::new()),
        Arc::new(MemoryUserProfileStore::new()),
        crate::infrastructure::protocol::wire::content::build_draft::<
            crate::runtime::executor::PlatformClock,
        >,
    )
}

fn text(server_id: &str, status: MessageStatus) -> crate::domain::message::model::IMMessage {
    let mut message =
        MessageBuilderService::build_text("2ATESTGROUPCID0001", "u-bob", "hi", None, false, &[])
            .expect("text");
    message.server_id = server_id.into();
    message.sender_display_name = "Lab Bob".into();
    message.status = status;
    message
}

fn card(server_id: &str, plugin: &str, name: &str) -> crate::domain::message::model::IMMessage {
    use crate::domain::content::model::message_elem::{CustomElem, PLUGIN_MESSAGE_CARD_TYPE};
    let mut message = text(server_id, MessageStatus::Persisted);
    // As a host hands a card over: its JSON carries the Custom projection and no encoded content.
    message.encoded_content.clear();
    message.content = Some(Elem::Custom(CustomElem {
        r#type: PLUGIN_MESSAGE_CARD_TYPE.into(),
        payload: serde_json::to_vec(&serde_json::json!({
            "pluginId": plugin, "contributionId": format!("{plugin}.card"),
            "schemaVersion": 1, "summary": "恭喜发财", "displayName": name,
            "payload": {"packetId": "p1", "amountMinor": "8888", "amountText": "¥88.88"}
        }))
        .expect("envelope"),
        description: String::new(),
        metadata: Default::default(),
    }));
    message
}

/// A merged forward of four messages that holds a red packet card and a recalled message is refused as a
/// whole, naming both: nothing is left out of the record without the forwarder knowing.
#[tokio::test]
async fn a_forward_refuses_sources_that_cannot_be_forwarded_and_names_them() {
    let sources = vec![
        text("s-1", MessageStatus::Persisted),
        card("s-2", "plugin.example", "示例"),
        text("s-3", MessageStatus::Recalled),
        text("s-4", MessageStatus::Persisted),
    ];
    for api in [
        api(),
        api().with_forwardable_cards(Arc::new(Declared(&["example.poll.card"]))),
    ] {
        let error = api
            .create_forward("2ATESTGROUPCID0001", true, "", sources.clone())
            .await
            .expect_err("refused");
        assert_eq!(
            error.code(),
            Some(crate::error::ErrorCode::InvalidParameter)
        );
        assert_eq!(
            crate::refused_message_ids(&error),
            Some(vec!["s-2".to_owned(), "s-3".to_owned()])
        );
        assert_eq!(
            error.reason(),
            "sdk.message.forward.not_forwardable: s-2, s-3"
        );
    }
    let error = api()
        .create_forward(
            "2ATESTGROUPCID0001",
            false,
            "",
            vec![card("s-2", "plugin.example", "示例")],
        )
        .await
        .expect_err("a single forward too");
    assert_eq!(error.reason(), "sdk.message.forward.not_forwardable: s-2");
    assert_eq!(
        crate::refused_message_ids(&error),
        Some(vec!["s-2".to_owned()])
    );
    // A source picked twice is named once; one without a server id goes by its client id.
    let mut unsent = text("", MessageStatus::Recalled);
    unsent.client_msg_id = "6b1f0c2e9a4d4f7e8c3b2a1d0e9f8a7b".into();
    let error = api()
        .create_forward(
            "2ATESTGROUPCID0001",
            true,
            "",
            vec![
                text("s-3", MessageStatus::Recalled),
                unsent,
                text("s-3", MessageStatus::Recalled),
                text("s-1", MessageStatus::Persisted),
            ],
        )
        .await
        .expect_err("refused");
    assert_eq!(
        crate::refused_message_ids(&error),
        Some(vec![
            "s-3".to_owned(),
            "6b1f0c2e9a4d4f7e8c3b2a1d0e9f8a7b".to_owned()
        ])
    );
    let record = api()
        .create_forward(
            "2ATESTGROUPCID0001",
            true,
            "",
            vec![
                text("s-1", MessageStatus::Persisted),
                text("s-4", MessageStatus::Failed),
            ],
        )
        .await
        .expect("plain and failed messages forward");
    assert!(matches!(record.content, Some(Elem::Forward(ref f)) if f.items.len() == 2));
}

/// A card whose contribution declares `forwardable` goes into the record, read as `[plugin] summary` and
/// never as its data.
#[tokio::test]
async fn a_card_declared_forwardable_is_forwarded_by_its_words() {
    let api = api().with_forwardable_cards(Arc::new(Declared(&["example.poll.card"])));
    let record = api
        .create_forward(
            "2ATESTGROUPCID0001",
            true,
            "",
            vec![
                text("s-1", MessageStatus::Persisted),
                card("s-2", "example.poll", "投票"),
            ],
        )
        .await
        .expect("forward");
    let Some(Elem::Forward(forward)) = record.content else {
        panic!("a forward elem");
    };
    assert_eq!(forward.items[1].plain_text, "[投票] 恭喜发财");
    assert!(forward.items[1].content.is_some());
}
