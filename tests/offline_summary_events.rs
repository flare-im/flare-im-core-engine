//! Startup replay over loopback, with unchanged or absent summary rows.
#![cfg(not(target_arch = "wasm32"))]

mod link_lab;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use flare_im_core_engine::content::preview_storage::{decode_or_user_text, keys};
use flare_im_core_engine::event::{ReadinessStage, SdkEvent, SdkEventKind, SyncNotify};
use flare_im_core_engine::prelude::{IMClient, SyncTrigger};
use flare_im_core_engine::storage::{StoreProvider, in_memory_im_provider};
use flare_im_core_protocol::common::{
    ConversationSummary, ConversationsSyncRes, DataPacket, Event, EventEnvelope, EventType,
    GetSyncCursorSyncRes, Message, MessageContent, MessageEditEvent, MessagePreview,
    MessageRecallEvent, MessageType, MultiDeviceCursor, QueryEventsSyncRes,
    SnapshotConversationRow, SyncRes, SyncSnapshotSyncRes, TextContent, data_packet, event,
    message_content, sync::Payload as Request, sync_res::Payload as Reply,
};
use flare_im_transport::config_types::TransportProtocol;
use flare_im_transport::protocol::{Frame, PayloadCommand, Reliability, builder};
use flare_im_transport::server::{FlareServer, FlareServerBuilder, ServerEventHandler};
use link_lab::{
    Gate, USER_ID, connect, data_root, development_endpoints, free_tcp_port, lab_client_with_stores,
};
use prost::Message as _;

fn text(value: &str) -> MessageContent {
    MessageContent {
        content: Some(message_content::Content::Text(TextContent {
            text: value.into(),
            ..Default::default()
        })),
    }
}

fn summary(id: &str) -> ConversationSummary {
    ConversationSummary {
        conversation_id: id.into(),
        max_conversation_seq: 1,
        updated_at: 1000,
        last_message: Some(MessagePreview {
            message_id: format!("s-{id}"),
            sender_id: "bob".into(),
            r#type: MessageType::Text.into(),
            text: "original".into(),
            created_at: 1000,
        }),
        ..Default::default()
    }
}

fn snapshot_row(id: &str) -> SnapshotConversationRow {
    SnapshotConversationRow {
        conversation_id: id.into(),
        last_conversation_seq: 1,
        last_message_at: 1000,
        summary: Some(summary(id)),
        messages: vec![Message {
            conversation_id: id.into(),
            conversation_seq: 1,
            server_id: format!("s-{id}"),
            client_msg_id: format!("m-{id}"),
            sender_id: "bob".into(),
            message_type: MessageType::Text.into(),
            created_at: 1000,
            content: Some(text("original")),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn change(id: &str) -> Event {
    let server_msg_id = format!("s-{id}");
    let (kind, payload) = match id {
        "c1" => (
            EventType::EventMessageRecall,
            event::Payload::Recall(MessageRecallEvent {
                server_msg_id,
                ..Default::default()
            }),
        ),
        "c2" => (
            EventType::EventMessageEdit,
            event::Payload::Edit(MessageEditEvent {
                server_msg_id,
                new_content: Some(text("edited")),
                ..Default::default()
            }),
        ),
        _ => panic!("unexpected conversation {id}"),
    };
    Event {
        conversation_id: id.into(),
        conversation_seq: 2,
        event_id: format!("event-{id}"),
        r#type: kind.into(),
        payload: Some(payload),
        ..Default::default()
    }
}

#[derive(Default)]
struct SyncFixture {
    extra_rows: Vec<SnapshotConversationRow>,
    changed: AtomicBool,
    summary_cursor: Mutex<Option<String>>,
    queries: Mutex<Vec<(String, u64)>>,
}

impl SyncFixture {
    fn reply(&self, request: Request) -> Reply {
        match request {
            Request::SyncSnapshot(_) => Reply::SyncSnapshotRes(SyncSnapshotSyncRes {
                conversations: [snapshot_row("c1"), snapshot_row("c2")]
                    .into_iter()
                    .chain(self.extra_rows.iter().cloned())
                    .collect(),
                ..Default::default()
            }),
            Request::GetSyncCursor(_) => Reply::GetSyncCursor(GetSyncCursorSyncRes {
                cursor: Some(MultiDeviceCursor {
                    last_conversation_seq: 1000,
                    ..Default::default()
                }),
                ..Default::default()
            }),
            Request::UpdateSyncCursor(_) => Reply::UpdateSyncCursor(Default::default()),
            Request::Conversations(page) => {
                *self.summary_cursor.lock().unwrap() = Some(page.cursor);
                Reply::Conversations(ConversationsSyncRes {
                    conversations: vec![summary("c1")],
                    next_cursor: "1000|c1".into(),
                    ..Default::default()
                })
            }
            Request::QueryEvents(query) => {
                let event = (self.changed.load(Ordering::SeqCst)
                    && query.after_conversation_seq == 1)
                    .then(|| change(&query.conversation_id))
                    .filter(|event| query.event_types.contains(&event.r#type));
                self.queries
                    .lock()
                    .unwrap()
                    .push((query.conversation_id, query.after_conversation_seq));
                Reply::QueryEvents(QueryEventsSyncRes {
                    envelope: Some(EventEnvelope {
                        max_conversation_seq: if event.is_some() { 2 } else { 0 },
                        events: event.into_iter().collect(),
                        ..Default::default()
                    }),
                    ..Default::default()
                })
            }
            Request::GetUserNotificationSettings(_) => {
                Reply::GetUserNotificationSettings(Default::default())
            }
            _ => panic!("unexpected sync request"),
        }
    }

    fn check_requests(&self, checkpoint: u64) {
        let cursor = self.summary_cursor.lock().unwrap().take();
        let mut queries = std::mem::take(&mut *self.queries.lock().unwrap());
        if checkpoint == 0 {
            assert!(cursor.is_none());
            assert!(queries.is_empty(), "the initial snapshot covers both rows");
        } else {
            assert_eq!(cursor.as_deref(), Some("1000"));
            queries.sort();
            assert_eq!(
                queries,
                [("c1".into(), checkpoint), ("c2".into(), checkpoint)]
            );
        }
    }
}

#[async_trait]
impl ServerEventHandler for SyncFixture {
    async fn handle_data(
        &self,
        command: &PayloadCommand,
        _: &str,
    ) -> flare_im_transport::error::Result<Option<Frame>> {
        let packet = DataPacket::decode(command.payload.as_slice()).unwrap();
        let Some(data_packet::Payload::SyncRequest(request)) = packet.payload else {
            return Ok(None);
        };
        let response = DataPacket {
            payload: Some(data_packet::Payload::SyncResponse(SyncRes {
                payload: Some(self.reply(request.payload.unwrap())),
            })),
        };
        Ok(Some(builder::frame_with_payload_command(
            builder::data_message(
                command.message_id.clone(),
                response.encode_to_vec(),
                None,
                None,
            ),
            Reliability::AtLeastOnce,
        )))
    }
}

async fn check_list(client: &IMClient, restarted: bool) {
    let mut rows = client.conversation().unwrap().list().await.unwrap().value;
    rows.sort_by(|a, b| a.conversation_id.cmp(&b.conversation_id));
    assert_eq!(rows.len(), 2);
    for (row, id) in rows.into_iter().zip(["c1", "c2"]) {
        assert_eq!(row.conversation_id, id);
        assert_eq!(row.last_message_id, Some(format!("s-{id}")));
        assert_eq!(row.max_seq, 1);
        assert_eq!(row.last_message_at, Some(1000));
        let preview = row.last_message_preview.unwrap();
        assert_eq!(row.last_message.unwrap().text, preview);
        let preview = decode_or_user_text(&preview);
        if restarted && id == "c1" {
            assert_eq!(preview.k, keys::SYSTEM);
            assert_eq!(preview.a.event_kind.as_deref(), Some("message.recalled"));
        } else {
            assert_eq!(
                preview.a.text.as_deref(),
                Some(if restarted { "edited" } else { "original" })
            );
        }
    }
}

async fn connect_and_converge(client: &IMClient, restarted: bool) {
    let mut events = client.subscribe_event_kind(SdkEventKind::Sync).unwrap();
    connect(client).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut started = None;
        loop {
            if let SdkEvent::Sync(SyncNotify::Readiness { stage, run }) =
                events.recv().await.unwrap()
            {
                match stage {
                    ReadinessStage::LocalReady => started = Some(run.trigger),
                    ReadinessStage::Converged => break,
                    _ => {}
                }
            }
        }
        let expected = if restarted {
            SyncTrigger::WarmStartupCalibration
        } else {
            SyncTrigger::InitialLogin
        };
        assert_eq!(started, Some(expected));
    })
    .await
    .expect("startup sync did not finish");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn offline_summary_replays_recall_and_edit_without_opening_chat() {
    let root = data_root("offline-summary", "events");
    let stores = in_memory_im_provider();
    check_restarts(&root, async || stores.clone()).await;
}

#[cfg(feature = "lifecycle-sqlite")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn offline_summary_replays_recall_and_edit_after_reopening_sqlite() {
    use flare_im_core_engine_storage_sqlite::provider::open_sqlite_store_for_user;

    let root = data_root("offline-summary", "sqlite");
    check_restarts(&root, async || {
        open_sqlite_store_for_user(&root, "flare-im-core-sdk", "app-a", USER_ID)
            .await
            .unwrap()
    })
    .await;
}

async fn start_server(fixture: Arc<SyncFixture>) -> (FlareServer, String) {
    let address = format!("127.0.0.1:{}", free_tcp_port());
    let server = FlareServerBuilder::new(address.clone(), fixture)
        .with_protocols(vec![TransportProtocol::WebSocket])
        .with_protocol_address(TransportProtocol::WebSocket, address.clone())
        .with_ap_id("development")
        .enable_auth()
        .with_authenticator(Arc::new(Gate::default()))
        .build()
        .unwrap();
    server.start().await.unwrap();
    (server, address)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn warm_startup_queries_only_the_twenty_most_recent_conversations() {
    let root = data_root("offline-summary", "recent");
    let stores = in_memory_im_provider();
    let extra_rows = (1..=21)
        .map(|i| {
            let mut row = snapshot_row(&format!("recent-{i}"));
            let at = 1000 + i;
            row.last_message_at = at;
            row.messages[0].created_at = at;
            let summary = row.summary.as_mut().unwrap();
            summary.last_message.as_mut().unwrap().created_at = at;
            // An old pinned row sorts ahead of newer rows in the local list.
            summary.is_pinned = i == 1;
            row
        })
        .collect();
    let fixture = Arc::new(SyncFixture {
        extra_rows,
        ..Default::default()
    });
    let (server, address) = start_server(fixture.clone()).await;
    for restarted in [false, true] {
        let client = lab_client_with_stores(
            development_endpoints(format!("ws://{address}")),
            &root,
            |_| {},
            stores.clone(),
        )
        .await;
        connect_and_converge(&client, restarted).await;
        assert_eq!(
            client
                .conversation()
                .unwrap()
                .list()
                .await
                .unwrap()
                .value
                .len(),
            23
        );
        if !restarted {
            fixture.check_requests(0);
        }
        client.disconnect().await.unwrap();
    }
    server.stop().await.unwrap();
    let expected: Vec<_> = (2..=21).rev().map(|i| (format!("recent-{i}"), 1)).collect();
    assert_eq!(*fixture.queries.lock().unwrap(), expected);
}

async fn check_restarts(root: &std::path::Path, reopen: impl AsyncFn() -> StoreProvider) {
    let fixture = Arc::new(SyncFixture::default());
    let (server, address) = start_server(fixture.clone()).await;
    for checkpoint in [0, 1, 2] {
        // Only the account store survives. The first snapshot seeds message and event checkpoints.
        let stores = reopen().await;
        let restarted = checkpoint > 0;
        fixture.changed.store(restarted, Ordering::SeqCst);
        let client = lab_client_with_stores(
            development_endpoints(format!("ws://{address}")),
            root,
            |_| {},
            stores.clone(),
        )
        .await;
        connect_and_converge(&client, restarted).await;
        check_list(&client, restarted).await;
        fixture.check_requests(checkpoint);
        for id in ["c1", "c2"] {
            let cursor = stores
                .cursors
                .get_conversation_cursor(USER_ID, id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(cursor.last_seq, 1);
        }
        client.disconnect().await.unwrap();
    }
    server.stop().await.unwrap();
}
