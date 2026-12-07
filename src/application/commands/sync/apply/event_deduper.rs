use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};

const DEFAULT_DEDUPE_CAPACITY: usize = 4096;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum EventDedupeKey {
    EventId(String),
    Seq {
        conversation_id: String,
        event_type: i32,
        seq: u64,
    },
    RequestId {
        conversation_id: String,
        event_type: i32,
        request_id: String,
    },
}

#[derive(Default)]
struct EventDedupeState {
    order: VecDeque<EventDedupeKey>,
    seen: HashSet<EventDedupeKey>,
    pending: HashSet<EventDedupeKey>,
}

impl EventDedupeState {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            order: VecDeque::with_capacity(capacity),
            seen: HashSet::with_capacity(capacity),
            pending: HashSet::new(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct EventDeduper {
    capacity: usize,
    state: Arc<Mutex<EventDedupeState>>,
}

impl EventDeduper {
    pub(crate) fn new(capacity: Option<usize>) -> Self {
        let capacity = capacity.unwrap_or(DEFAULT_DEDUPE_CAPACITY).max(1);
        Self {
            capacity,
            state: Arc::new(Mutex::new(EventDedupeState::with_capacity(capacity))),
        }
    }

    pub(crate) fn claim(
        &self,
        event: &flare_im_core_protocol_grpc_types::common::Event,
    ) -> EventClaim {
        let key = dedupe_key_for_event(event);
        if let Some(key) = &key {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.seen.contains(key) {
                return EventClaim::Applied;
            }
            if state.pending.len() >= self.capacity || !state.pending.insert(key.clone()) {
                return EventClaim::InFlight;
            }
        }
        EventClaim::New(EventReservation {
            key,
            deduper: self.clone(),
        })
    }
}

pub(crate) enum EventClaim {
    Applied,
    InFlight,
    New(EventReservation),
}

pub(crate) struct EventReservation {
    key: Option<EventDedupeKey>,
    deduper: EventDeduper,
}

impl EventReservation {
    pub(crate) fn complete(mut self) {
        let Some(key) = self.key.take() else { return };
        let mut state = self.deduper.state.lock().unwrap_or_else(|e| e.into_inner());
        state.pending.remove(&key);
        state.seen.insert(key.clone());
        state.order.push_back(key);
        while state.order.len() > self.deduper.capacity {
            if let Some(removed) = state.order.pop_front() {
                state.seen.remove(&removed);
            }
        }
    }
}

impl Drop for EventReservation {
    fn drop(&mut self) {
        if let Some(key) = &self.key {
            // Cancellation and every failed application release ownership without marking success.
            self.deduper
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pending
                .remove(key);
        }
    }
}

fn dedupe_key_for_event(
    event: &flare_im_core_protocol_grpc_types::common::Event,
) -> Option<EventDedupeKey> {
    if !event.event_id.trim().is_empty() {
        return Some(EventDedupeKey::EventId(event.event_id.clone()));
    }
    if event.conversation_seq > 0 {
        return Some(EventDedupeKey::Seq {
            conversation_id: event.conversation_id.clone(),
            event_type: event.r#type,
            seq: event.conversation_seq,
        });
    }
    if let Some(request_id) = &event.request_id
        && !request_id.trim().is_empty()
    {
        return Some(EventDedupeKey::RequestId {
            conversation_id: event.conversation_id.clone(),
            event_type: event.r#type,
            request_id: request_id.clone(),
        });
    }
    None
}

#[cfg(test)]
#[path = "../../../../../tests/unit/application/commands/sync/apply/event_deduper/tests.rs"]
mod tests;
