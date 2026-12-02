//! Receive-side typing presence with TTL, shared by all platforms.
//!
//! Pure state + logic (time injected, like the send-side `typing_should_send`), so it is
//! WASM-safe and unit-testable. The dispatcher feeds inbound per-user `Typing` signals in
//! and reads back the current typing-user set per conversation;
//! entries auto-expire after `ttl` with no refresh so a lost "stop" cannot leave the
//! indicator stuck on. The dispatcher re-emits the aggregated set as `TypingAggregate`,
//! which every platform already consumes via `onTypingAggregateChanged`.

use std::collections::HashMap;

const MAX_TYPING_CONVERSATIONS: usize = 512;
const MAX_TYPING_USERS_PER_CONVERSATION: usize = 128;

/// Per-conversation typing presence: conversation id -> (user id -> expiry epoch ms).
#[derive(Default)]
pub struct TypingPresence {
    by_conversation: HashMap<String, HashMap<String, u64>>,
}

impl TypingPresence {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply a per-user typing signal. `typing=true` inserts/renews the user with
    /// `now + ttl_ms` expiry; `typing=false` removes them immediately. Returns the live
    /// typing-user set for the conversation (expired entries pruned), or `None` when the
    /// set did not change (so callers can skip a redundant re-emit).
    pub fn apply_user(
        &mut self,
        conversation_id: &str,
        user_id: &str,
        typing: bool,
        now_ms: u64,
        ttl_ms: u64,
    ) -> Option<Vec<String>> {
        if !self.by_conversation.contains_key(conversation_id)
            && (!typing || self.by_conversation.len() >= MAX_TYPING_CONVERSATIONS)
        {
            return None;
        }
        let users = self
            .by_conversation
            .entry(conversation_id.to_string())
            .or_default();
        // Previously published users may have expired before the sweep runs.
        let mut before: Vec<_> = users.keys().cloned().collect();
        before.sort_unstable();
        users.retain(|_, expiry| *expiry > now_ms);
        if !typing {
            users.remove(user_id);
        } else if users.contains_key(user_id) || users.len() < MAX_TYPING_USERS_PER_CONVERSATION {
            users.insert(user_id.to_string(), now_ms.saturating_add(ttl_ms));
        }
        self.finish(conversation_id, now_ms, before)
    }

    /// Live typing users for a conversation at `now_ms` (expired entries excluded), sorted
    /// for deterministic output.
    pub fn snapshot(&self, conversation_id: &str, now_ms: u64) -> Vec<String> {
        let mut live: Vec<String> = self
            .by_conversation
            .get(conversation_id)
            .into_iter()
            .flat_map(|users| {
                users
                    .iter()
                    .filter(move |&(_, &expiry)| expiry > now_ms)
                    .map(|(id, _)| id.clone())
            })
            .collect();
        live.sort();
        live
    }

    /// Drop expired entries across all conversations. Returns the conversations whose live
    /// set changed, each with its new (possibly empty) set, so the caller can re-emit.
    pub fn prune(&mut self, now_ms: u64) -> Vec<(String, Vec<String>)> {
        let mut changed = Vec::new();
        let conversation_ids: Vec<String> = self.by_conversation.keys().cloned().collect();
        for conversation_id in conversation_ids {
            let mut removed_any = false;
            if let Some(users) = self.by_conversation.get_mut(&conversation_id) {
                let before_len = users.len();
                users.retain(|_, &mut expiry| expiry > now_ms);
                removed_any = users.len() != before_len;
                if users.is_empty() {
                    self.by_conversation.remove(&conversation_id);
                }
            }
            // Report whenever an expired entry is physically dropped, emitting the new live set.
            if removed_any {
                changed.push((
                    conversation_id.clone(),
                    self.snapshot(&conversation_id, now_ms),
                ));
            }
        }
        changed
    }

    fn finish(
        &mut self,
        conversation_id: &str,
        now_ms: u64,
        before: Vec<String>,
    ) -> Option<Vec<String>> {
        if let Some(users) = self.by_conversation.get_mut(conversation_id)
            && users.is_empty()
        {
            self.by_conversation.remove(conversation_id);
        }
        let after = self.snapshot(conversation_id, now_ms);
        if before == after { None } else { Some(after) }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/dispatcher/typing_presence/tests.rs"]
mod tests;
