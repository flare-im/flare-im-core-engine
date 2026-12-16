//! The server's answers to events the engine waits on, matched by the event's frame id.
//!
//! The gateway answers every EVENT frame with an ACK frame under the same id: an `EventAck` (or a
//! bare ACK) when it took the event, a bare ACK with `error` metadata when it refused it. Writing
//! the frame alone proves nothing: on a dying connection it never reaches the server.

use std::collections::HashMap;
use std::sync::Mutex;

use tokio::sync::oneshot;

/// The server took the event (`Ok`) or refused it with this message (`Err`).
pub(crate) type EventAnswer = std::result::Result<(), String>;

#[derive(Default)]
pub(crate) struct EventAnswers(Mutex<HashMap<String, oneshot::Sender<EventAnswer>>>);

impl EventAnswers {
    pub(crate) fn expect(&self, frame_id: &str) -> oneshot::Receiver<EventAnswer> {
        let (answer, answered) = oneshot::channel();
        self.waiting().insert(frame_id.to_owned(), answer);
        answered
    }

    pub(crate) fn forget(&self, frame_id: &str) {
        self.waiting().remove(frame_id);
    }

    /// An ACK frame arrived. Frames no one waits on (send ACKs, other events) are ignored.
    pub(crate) fn settle(&self, frame_id: &str, metadata: &HashMap<String, Vec<u8>>) {
        let Some(answer) = self.waiting().remove(frame_id) else {
            return;
        };
        let refused = metadata
            .get("error")
            .is_some_and(|flag| flag.as_slice() == b"true");
        let _ = answer.send(if refused {
            Err(metadata
                .get("error_message")
                .map(|text| String::from_utf8_lossy(text).into_owned())
                .unwrap_or_else(|| "the server refused the operation".to_owned()))
        } else {
            Ok(())
        });
    }

    /// The connection ended: nothing written on it will be answered.
    pub(crate) fn abandon_all(&self) {
        self.waiting().clear();
    }

    fn waiting(&self) -> std::sync::MutexGuard<'_, HashMap<String, oneshot::Sender<EventAnswer>>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
