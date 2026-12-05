use super::*;
use crate::domain::message::model::{
    PLUGIN_SHARED_STATE_JSON_KEY, PLUGIN_SHARED_STATE_VERSION_KEY,
};
use crate::domain::message::port::RemoteMessage;
use crate::domain::{MessageReader, MessageWriter};
use crate::events::EventReceiver;
use crate::infrastructure::persistence::memory_im::MemoryMessageStore;
use flare_im_plugin_protocol::state::SharedState;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::{RwLock, Semaphore};

/// Answers every lookup with `remote` (or an error), counting calls and the most in flight.
struct FakeLookup {
    remote: Mutex<Option<IMMessage>>,
    fail: bool,
    gate: Semaphore,
    calls: AtomicUsize,
    in_flight: AtomicUsize,
    max_in_flight: AtomicUsize,
}
impl FakeLookup {
    fn new(remote: Option<IMMessage>, fail: bool, open: bool) -> Arc<Self> {
        Arc::new(Self {
            remote: Mutex::new(remote),
            fail,
            gate: Semaphore::new(if open { Semaphore::MAX_PERMITS } else { 0 }),
            calls: AtomicUsize::new(0),
            in_flight: AtomicUsize::new(0),
            max_in_flight: AtomicUsize::new(0),
        })
    }
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}
impl RemoteMessageLookup for FakeLookup {
    fn message_at_seq<'a>(&'a self, _conversation_id: &'a str, seq: u64) -> RemoteMessage<'a> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(now, Ordering::SeqCst);
            let _permit = self.gate.acquire().await.unwrap();
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            if self.fail {
                return Err(crate::error::CoreSdkError::system("offline"));
            }
            Ok(self.remote.lock().unwrap().clone().map(|mut remote| {
                remote.conversation_seq = seq;
                remote
            }))
        })
    }
}

fn card(server_id: &str, seq: u64) -> IMMessage {
    let card = IMMessage {
        server_id: server_id.into(),
        client_msg_id: format!("client-{server_id}"),
        conversation_id: "group-1".into(),
        conversation_seq: seq,
        content: Some(crate::domain::Elem::Custom(
            crate::domain::content::model::message_elem::CustomElem {
                r#type: "flare.plugin.message.v1".into(),
                payload: serde_json::to_vec(&serde_json::json!({
                    "pluginId": "example.poll", "contributionId": "example.poll.card",
                    "schemaVersion": 1, "summary": "[Poll] Lunch?",
                    "payload": {"pollId": "poll-1", "counts": [0, 0]}
                }))
                .unwrap(),
                description: String::new(),
                metadata: Default::default(),
            },
        )),
        ..Default::default()
    };
    card
}

/// The card as Reader returns it now: the shared layer on its extra.
fn served(server_id: &str, version: u64) -> IMMessage {
    let mut remote = card(server_id, 7);
    remote.attributes.insert(
        PLUGIN_SHARED_STATE_JSON_KEY.into(),
        r#"{"counts":[2,1],"voterCount":3}"#.into(),
    );
    remote
        .attributes
        .insert(PLUGIN_SHARED_STATE_VERSION_KEY.into(), version.to_string());
    remote
}

struct Fixture {
    refetch: Arc<PluginStateRefetch>,
    store: Arc<MemoryMessageStore>,
    events: EventReceiver,
}
fn fixture(lookup: Arc<FakeLookup>) -> Fixture {
    let store = Arc::new(MemoryMessageStore::new());
    let bus = EventBus::new();
    let events = bus.subscribe();
    let refetch = Arc::new(PluginStateRefetch::new(
        &crate::runtime::executor::PlatformTasks,
        lookup,
        store.clone(),
        bus,
        Arc::new(RwLock::new("u1".into())),
    ));
    Fixture {
        refetch,
        store,
        events,
    }
}
impl Fixture {
    fn state_changes(&mut self) -> Vec<(String, u64)> {
        let mut out = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            if let SdkEvent::Message(MessageEvent::PluginStateChanged {
                message_id,
                version,
                ..
            }) = event
            {
                out.push((message_id, version));
            }
        }
        out
    }
    fn idle(&self) -> bool {
        let queue = self.refetch.queue.lock().unwrap();
        queue.workers == 0 && queue.pending.is_empty()
    }
    async fn settle(&self) {
        for _ in 0..200 {
            if self.idle() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("refetch did not settle");
    }
}

#[tokio::test]
async fn a_card_missing_its_shared_layer_is_refetched_once() {
    let lookup = FakeLookup::new(Some(served("server-1", 4)), false, true);
    let mut f = fixture(lookup.clone());
    let stored = card("server-1", 7);
    f.store.save_one(&stored).await.unwrap();

    f.refetch.on_present(&stored, "poll-1", "u1");
    f.settle().await;
    assert_eq!(lookup.calls(), 1);
    let healed = f.store.get("server-1").await.unwrap().unwrap();
    assert_eq!(healed.plugin_shared_state_version(), 4);
    assert_eq!(
        healed.plugin_shared_state(Some("poll-1")).unwrap().values["voterCount"],
        3
    );
    assert_eq!(f.state_changes(), vec![("server-1".to_string(), 4)]);

    // Presented again from the stale copy a host still holds: never a second read.
    f.refetch.on_present(&stored, "poll-1", "u1");
    f.settle().await;
    assert_eq!(lookup.calls(), 1, "at most once per message and process");
    assert!(f.state_changes().is_empty());
}

#[tokio::test]
async fn a_card_with_a_shared_layer_or_no_server_identity_is_not_refetched() {
    let lookup = FakeLookup::new(Some(served("server-1", 4)), false, true);
    let f = fixture(lookup.clone());
    let mut with_layer = card("server-1", 7);
    f.store.save_one(&with_layer).await.unwrap();
    f.store
        .apply_plugin_shared_state(
            "server-1",
            &SharedState {
                entity: "poll-1".into(),
                version: 2,
                values: serde_json::json!({"counts": [1, 0]})
                    .as_object()
                    .unwrap()
                    .clone(),
            },
        )
        .await
        .unwrap();
    with_layer = f.store.get("server-1").await.unwrap().unwrap();
    f.refetch.on_present(&with_layer, "poll-1", "u1");

    let mut pending = card("", 0);
    pending.client_msg_id = "client-pending".into();
    f.refetch.on_present(&pending, "poll-1", "u1");
    f.refetch.on_present(&card("server-2", 0), "poll-1", "u1");
    f.refetch.on_present(&card("server-3", 9), "poll-1", "");
    f.settle().await;
    assert_eq!(lookup.calls(), 0);
}

#[tokio::test]
async fn a_failed_refetch_is_not_retried_and_in_flight_reads_are_capped() {
    let lookup = FakeLookup::new(None, true, false);
    let mut f = fixture(lookup.clone());
    let cards: Vec<_> = (1..=10).map(|n| card(&format!("server-{n}"), n)).collect();
    for stored in &cards {
        f.store.save_one(stored).await.unwrap();
        f.refetch.on_present(stored, "poll-1", "u1");
    }
    // Hold the reads: only MAX_IN_FLIGHT start, the rest wait their turn.
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(lookup.calls(), MAX_IN_FLIGHT);
    lookup.gate.add_permits(Semaphore::MAX_PERMITS / 2);
    f.settle().await;
    assert_eq!(lookup.calls(), 10);
    assert_eq!(lookup.max_in_flight.load(Ordering::SeqCst), MAX_IN_FLIGHT);

    // Every card failed; presenting them again (a re-render storm) reads nothing more.
    for _ in 0..3 {
        for stored in &cards {
            f.refetch.on_present(stored, "poll-1", "u1");
        }
    }
    f.settle().await;
    assert_eq!(
        lookup.calls(),
        10,
        "a failure is not retried in this process"
    );
    assert!(f.state_changes().is_empty());
    assert_eq!(
        f.store
            .get("server-1")
            .await
            .unwrap()
            .unwrap()
            .plugin_shared_state_version(),
        0
    );
}

#[tokio::test]
async fn the_queue_is_bounded_and_overflow_waits_for_the_next_presentation() {
    let lookup = FakeLookup::new(None, false, false);
    let f = fixture(lookup.clone());
    let cards: Vec<_> = (1..=(MAX_IN_FLIGHT + MAX_PENDING + 5) as u64)
        .map(|n| card(&format!("server-{n}"), n))
        .collect();
    for stored in &cards {
        f.refetch.on_present(stored, "poll-1", "u1");
        // Let the workers take their first card before the queue fills up.
        tokio::task::yield_now().await;
    }
    tokio::time::sleep(Duration::from_millis(20)).await;
    {
        let queue = f.refetch.queue.lock().unwrap();
        assert_eq!(queue.pending.len(), MAX_PENDING);
        assert_eq!(queue.tracked.len(), MAX_IN_FLIGHT + MAX_PENDING);
    }
    lookup.gate.add_permits(Semaphore::MAX_PERMITS / 2);
    f.settle().await;
    let calls = lookup.calls();
    assert_eq!(calls, MAX_IN_FLIGHT + MAX_PENDING);
    // A card left out while the queue was full is read when presented again.
    f.refetch.on_present(cards.last().unwrap(), "poll-1", "u1");
    f.settle().await;
    assert_eq!(lookup.calls(), calls + 1);
}

#[tokio::test]
async fn a_changed_session_writes_nothing() {
    let lookup = FakeLookup::new(Some(served("server-1", 4)), false, true);
    let store = Arc::new(MemoryMessageStore::new());
    let user = Arc::new(RwLock::new("u1".to_string()));
    let refetch = Arc::new(PluginStateRefetch::new(
        &crate::runtime::executor::PlatformTasks,
        lookup.clone(),
        store.clone(),
        EventBus::new(),
        user.clone(),
    ));
    let stored = card("server-1", 7);
    store.save_one(&stored).await.unwrap();
    *user.write().await = "u2".into();
    refetch.on_present(&stored, "poll-1", "u1");
    for _ in 0..50 {
        if refetch.queue.lock().unwrap().workers == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(lookup.calls(), 0);
    assert_eq!(
        store
            .get("server-1")
            .await
            .unwrap()
            .unwrap()
            .plugin_shared_state_version(),
        0
    );
}
