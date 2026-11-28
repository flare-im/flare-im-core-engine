use std::collections::HashMap;

use crate::domain::MediaProgressiveStage;

use crate::domain::sync::model::{AttentionState, ConvergencePriority, ConvergenceTarget};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaWarmupCandidate {
    pub conversation_id: String,
    pub file_id: String,
    pub message_seq: u64,
    pub desired_stage: MediaProgressiveStage,
    pub estimated_bytes: u64,
}

impl MediaWarmupCandidate {
    pub fn new(
        conversation_id: impl Into<String>,
        file_id: impl Into<String>,
        message_seq: u64,
        desired_stage: MediaProgressiveStage,
        estimated_bytes: u64,
    ) -> Self {
        Self {
            conversation_id: conversation_id.into(),
            file_id: file_id.into(),
            message_seq,
            desired_stage,
            estimated_bytes,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaWarmupItem {
    pub conversation_id: String,
    pub file_id: String,
    pub message_seq: u64,
    pub desired_stage: MediaProgressiveStage,
    pub estimated_bytes: u64,
    pub priority: ConvergencePriority,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaWarmupPlan {
    pub items: Vec<MediaWarmupItem>,
}

impl MediaWarmupPlan {
    pub fn from_candidates(
        attention: &AttentionState,
        candidates: impl IntoIterator<Item = MediaWarmupCandidate>,
        max_items: usize,
    ) -> Self {
        if max_items == 0 {
            return Self::default();
        }

        let mut best_by_file: HashMap<String, MediaWarmupItem> = HashMap::new();
        for candidate in candidates {
            let priority = attention.priority_for(&ConvergenceTarget::Conversation(
                candidate.conversation_id.clone(),
            ));
            let item = MediaWarmupItem {
                conversation_id: candidate.conversation_id,
                file_id: candidate.file_id,
                message_seq: candidate.message_seq,
                desired_stage: candidate
                    .desired_stage
                    .min(MediaProgressiveStage::LowResolution),
                estimated_bytes: candidate.estimated_bytes,
                priority,
            };

            best_by_file
                .entry(item.file_id.clone())
                .and_modify(|existing| {
                    if Self::is_better(&item, existing) {
                        *existing = item.clone();
                    }
                })
                .or_insert(item);
        }

        let mut items: Vec<_> = best_by_file.into_values().collect();
        items.sort_by(|a, b| {
            a.priority
                .cmp(&b.priority)
                .then_with(|| b.message_seq.cmp(&a.message_seq))
                .then_with(|| a.file_id.cmp(&b.file_id))
        });
        items.truncate(max_items);

        Self { items }
    }

    fn is_better(next: &MediaWarmupItem, current: &MediaWarmupItem) -> bool {
        next.priority < current.priority
            || (next.priority == current.priority && next.message_seq > current.message_seq)
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/application/commands/media/media_warmup/tests.rs"]
mod tests;
