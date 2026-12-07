//! Local availability answers for composer entries, scoped to one catalog generation.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;

use super::{CapabilityApi, catalog_projection::CatalogSnapshot};
use crate::extension::capability::ui::{PluginComposerAction, admitted_composer_paths};
use crate::runtime::executor::{now_millis, spawn_background, timeout};

const AVAILABILITY_TIME_LIMIT: Duration = Duration::from_secs(2);
const AVAILABILITY_TTL_MS: u64 = 10_000;

type Question = (String, String);

#[derive(Default)]
struct Answer {
    admitted_paths: BTreeSet<String>,
    checked_at_ms: Option<u64>,
    checking: bool,
}

impl Answer {
    fn read(&mut self, path: &str, now: u64) -> (bool, bool) {
        let recheck = !self.checking
            && self
                .checked_at_ms
                .is_none_or(|at| now.saturating_sub(at) >= AVAILABILITY_TTL_MS);
        self.checking |= recheck;
        (self.admitted_paths.contains(path), recheck)
    }
}

/// One slot per offered query, containing only admitted paths from the catalog.
/// Replacing the snapshot drops every answer from the previous generation.
#[derive(Default)]
pub(super) struct EntryAvailability {
    answers: Mutex<HashMap<Question, Answer>>,
}

impl EntryAvailability {
    fn complete(&self, question: Question, admitted_paths: BTreeSet<String>) -> bool {
        let mut answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        let answer = answers.entry(question).or_default();
        answer.checked_at_ms = Some(now_millis());
        answer.checking = false;
        std::mem::replace(&mut answer.admitted_paths, admitted_paths) != answer.admitted_paths
    }
}

impl CapabilityApi {
    pub(super) fn admitted_composer_actions(
        &self,
        user: &str,
        snapshot: Arc<CatalogSnapshot>,
        mut actions: Vec<PluginComposerAction>,
    ) -> Vec<PluginComposerAction> {
        let now = now_millis();
        let mut questions = Vec::new();
        {
            let mut answers = snapshot
                .availability
                .answers
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            actions.retain(|action| {
                let Some(availability) = &action.availability else {
                    return true;
                };
                let question = (action.plugin_id.clone(), availability.operation.clone());
                let (admitted, recheck) = answers
                    .entry(question.clone())
                    .or_default()
                    .read(&availability.path, now);
                if recheck {
                    questions.push(question);
                }
                admitted
            });
        }
        if !questions.is_empty() {
            let api = self.clone();
            let user = user.to_owned();
            spawn_background(async move {
                let check = futures::future::join_all(
                    questions
                        .into_iter()
                        .map(|question| api.check_entry_availability(&user, &snapshot, question)),
                );
                if let Some(bus) = &api.bus {
                    bus.lifetime().until_retired(check).await;
                } else {
                    check.await;
                }
            });
        }
        actions
    }

    async fn check_entry_availability(
        &self,
        user: &str,
        snapshot: &Arc<CatalogSnapshot>,
        question: Question,
    ) {
        if !self.current_catalog(snapshot) {
            return;
        }
        let result = timeout(
            AVAILABILITY_TIME_LIMIT,
            self.dispatch(
                &question.1,
                Value::Object(Default::default()),
                None,
                None,
                Some(user),
            ),
        )
        .await;
        if self
            .session_guard
            .ensure_unchanged(Some(user))
            .await
            .is_err()
        {
            return;
        }
        let paths = match result {
            Ok(Ok(result)) if result.success => {
                admitted_composer_paths(&snapshot.catalog, &question.0, &question.1, &result.data)
            }
            Ok(Ok(_)) => BTreeSet::new(),
            Ok(Err(error)) => {
                tracing::debug!(target: "flare_sdk.plugin", operation = %question.1, %error, "composer entry availability unavailable");
                BTreeSet::new()
            }
            Err(_) => {
                tracing::debug!(target: "flare_sdk.plugin", operation = %question.1, "composer entry availability timed out");
                BTreeSet::new()
            }
        };
        if snapshot.availability.complete(question, paths) && self.current_catalog(snapshot) {
            self.publish_catalog_changed(snapshot.catalog.version);
        }
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/runtime/extension/host/capability/capability_entry_availability/tests.rs"]
mod tests;
