use anyhow::{Context, Result};
use flare_im_core_engine::model::link::{
    ReachCheck, ReachDiagnosis, ReachDiagnosisRequest, ReachFacts, ReachLevel, ReachPlan,
    WakeRequest, WakeResult,
};
use flare_im_core_engine::model::notification::SetBadgeContributionRequest;
use flare_im_core_engine::model::{
    Conversation, HomeTimelineSnapshot, TimelineSyncState, ViewDelta, ViewUpdate, ViewUpdateKind,
};
use flare_im_core_engine::serde_json::{self, Value, json};
use std::path::Path;

use crate::{emit_errors, fail, load_json, spec_dir};

pub(crate) fn verify_golden_contracts(root: &Path) -> Result<()> {
    let mut errors = Vec::new();
    let golden = spec_dir(root).join("golden");

    let conversation_value = load_json(&golden.join("responses/conversation_get_or_create.json"))?;
    let conversation: Conversation = serde_json::from_value(conversation_value.clone())
        .context("decode golden conversation_get_or_create.json as Rust Conversation")?;
    if conversation.conversation_id != "single-u2" {
        fail(
            &mut errors,
            "conversation_get_or_create.json conversationId drifted",
        );
    }
    let conversation_roundtrip = serde_json::to_value(&conversation)
        .context("encode golden conversation_get_or_create.json from Rust Conversation")?;
    assert_json_field(
        &mut errors,
        &conversation_roundtrip,
        "conversationType",
        json!("single"),
        "Rust Conversation must serialize conversationType as a serde string",
    );

    let home_value = load_json(&golden.join("responses/home_timeline_snapshot.json"))?;
    let home: HomeTimelineSnapshot = serde_json::from_value(home_value.clone())
        .context("decode golden home_timeline_snapshot.json as Rust HomeTimelineSnapshot")?;
    if home.sync_state != TimelineSyncState::Synced {
        fail(
            &mut errors,
            "home_timeline_snapshot.json syncState must decode as synced",
        );
    }
    let home_roundtrip =
        serde_json::to_value(&home).context("encode home_timeline_snapshot.json from Rust")?;
    assert_json_field(
        &mut errors,
        &home_roundtrip,
        "syncState",
        json!("synced"),
        "Rust HomeTimelineSnapshot must serialize syncState as a serde string",
    );
    let first_conversation = home_roundtrip
        .get("conversations")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .unwrap_or(&Value::Null);
    assert_json_field(
        &mut errors,
        first_conversation,
        "conversationType",
        json!("group"),
        "home_timeline_snapshot.json first conversationType must serialize as group",
    );

    verify_view_update_golden(&golden, &mut errors)?;
    verify_wake_golden(&golden, &mut errors)?;
    verify_badge_contribution_golden(&golden, &mut errors)?;
    verify_reach_golden(&golden, &mut errors)?;
    verify_reach_diagnosis_golden(&golden, &mut errors)?;

    emit_errors("golden-contract", errors)
}

/// The timeline delta event decodes into the Rust model and roundtrips exactly.
fn verify_view_update_golden(golden: &Path, errors: &mut Vec<String>) -> Result<()> {
    let view_update_value = load_json(&golden.join("events/view_update_delta.json"))?;
    let view_update: ViewUpdate = serde_json::from_value(view_update_value.clone())
        .context("decode golden view_update_delta.json as Rust ViewUpdate")?;
    if view_update.kind != ViewUpdateKind::Delta {
        fail(errors, "view_update_delta.json kind must decode as delta");
    }
    if view_update.revision != 4 {
        fail(errors, "view_update_delta.json revision must decode as 4");
    }
    match &view_update.delta {
        Some(ViewDelta::Timeline {
            prepend,
            append,
            upsert,
            remove,
            has_older,
            has_newer,
            attached_to_latest,
            ..
        }) => {
            if *has_older || *has_newer || !*attached_to_latest {
                fail(
                    errors,
                    "view_update_delta.json timeline state must decode as hasOlder false, hasNewer false, attachedToLatest true",
                );
            }
            if !prepend.is_empty() || !upsert.is_empty() || !remove.is_empty() || append.len() != 1
            {
                fail(
                    errors,
                    "view_update_delta.json must decode as one appended row",
                );
            }
            let first_item = append
                .first()
                .and_then(|message| serde_json::to_value(message).ok());
            assert_json_field(
                errors,
                first_item.as_ref().unwrap_or(&Value::Null),
                "clientMsgId",
                json!("cm1"),
                "view_update_delta.json appended row clientMsgId (its row key) drifted",
            );
        }
        _ => fail(
            errors,
            "view_update_delta.json must decode as timeline delta",
        ),
    }
    let view_update_roundtrip =
        serde_json::to_value(&view_update).context("encode view_update_delta.json from Rust")?;
    if view_update_roundtrip != view_update_value {
        fail(
            errors,
            "view_update_delta.json must roundtrip exactly through Rust ViewUpdate serde",
        );
    }
    Ok(())
}

/// `notification.set_badge_contribution`: the request is parsed strictly and roundtrips exactly.
fn verify_badge_contribution_golden(golden: &Path, errors: &mut Vec<String>) -> Result<()> {
    let name = "requests/notification_set_badge_contribution.json";
    let value = load_json(&golden.join(name))?;
    let request: SetBadgeContributionRequest = serde_json::from_value(value.clone())
        .with_context(|| format!("decode golden {name} as Rust SetBadgeContributionRequest"))?;
    if (request.key.as_str(), request.count) != ("example.pending", 3) {
        fail(errors, "notification_set_badge_contribution.json drifted");
    }
    if serde_json::to_value(&request)? != value {
        fail(
            errors,
            "notification_set_badge_contribution.json must roundtrip exactly",
        );
    }
    for refused in [
        json!({"key": "k"}),
        json!({"key": "k", "count": 1, "extra": true}),
    ] {
        if serde_json::from_value::<SetBadgeContributionRequest>(refused).is_ok() {
            fail(
                errors,
                "SetBadgeContributionRequest must require count and reject unknown fields",
            );
        }
    }
    Ok(())
}

/// `lifecycle.wake`: the request is parsed strictly and both answers roundtrip exactly, so an
/// absent `nextWakeInMs` stays absent on the wire.
fn verify_wake_golden(golden: &Path, errors: &mut Vec<String>) -> Result<()> {
    let request: WakeRequest =
        serde_json::from_value(load_json(&golden.join("requests/lifecycle_wake.json"))?)
            .context("decode golden requests/lifecycle_wake.json as Rust WakeRequest")?;
    if request.budget_ms != 25_000 {
        fail(errors, "requests/lifecycle_wake.json budgetMs drifted");
    }
    if serde_json::from_value::<WakeRequest>(json!({"budgetMs": 1, "extra": true})).is_ok() {
        fail(errors, "WakeRequest must reject unknown fields");
    }
    for (name, expected) in [
        (
            "responses/lifecycle_wake.json",
            WakeResult {
                online: true,
                next_wake_in_ms: Some(240_000),
            },
        ),
        (
            "responses/lifecycle_wake_no_next.json",
            WakeResult {
                online: false,
                next_wake_in_ms: None,
            },
        ),
    ] {
        let value = load_json(&golden.join(name))?;
        let result: WakeResult = serde_json::from_value(value.clone())
            .with_context(|| format!("decode golden {name} as Rust WakeResult"))?;
        if result != expected {
            fail(
                errors,
                "lifecycle_wake golden decoded to an unexpected WakeResult",
            );
        }
        if serde_json::to_value(result)? != value {
            fail(
                errors,
                "lifecycle_wake golden must roundtrip exactly through Rust WakeResult",
            );
        }
    }
    Ok(())
}

/// `lifecycle.report_reach_facts`: unset facts stay absent on the wire, unknown keys are refused,
/// and the plan roundtrips exactly.
fn verify_reach_golden(golden: &Path, errors: &mut Vec<String>) -> Result<()> {
    let name = "requests/lifecycle_report_reach_facts.json";
    let value = load_json(&golden.join(name))?;
    let facts: ReachFacts = serde_json::from_value(value.clone())
        .with_context(|| format!("decode golden {name} as Rust ReachFacts"))?;
    let expected = ReachFacts {
        resident_switch: Some(true),
        resident_running: Some(false),
        power_saver: None,
    };
    if facts != expected {
        fail(errors, format!("{name} decoded to unexpected ReachFacts"));
    }
    if serde_json::to_value(facts)? != value {
        fail(
            errors,
            format!("{name} must roundtrip exactly (no powerSaver)"),
        );
    }
    if serde_json::from_value::<ReachFacts>(json!({"residentSwitch": true, "extra": 1})).is_ok() {
        fail(errors, "ReachFacts must reject unknown fields");
    }
    let name = "responses/lifecycle_report_reach_facts.json";
    let value = load_json(&golden.join(name))?;
    let plan: ReachPlan = serde_json::from_value(value.clone())
        .with_context(|| format!("decode golden {name} as Rust ReachPlan"))?;
    let expected = ReachPlan {
        level: ReachLevel::Periodic,
        background_link: true,
        periodic_catch_up: true,
    };
    if plan != expected {
        fail(errors, format!("{name} decoded to an unexpected ReachPlan"));
    }
    if serde_json::to_value(plan)? != value {
        fail(errors, format!("{name} must roundtrip exactly"));
    }
    Ok(())
}

/// `diagnostics.reach`: unset facts stay absent on the wire, unknown keys and values outside a
/// field's set are refused, and the diagnosis roundtrips exactly (absent `value` / `action` too).
fn verify_reach_diagnosis_golden(golden: &Path, errors: &mut Vec<String>) -> Result<()> {
    let name = "requests/diagnostics_reach.json";
    let value = load_json(&golden.join(name))?;
    let request: ReachDiagnosisRequest = serde_json::from_value(value.clone())
        .with_context(|| format!("decode golden {name} as Rust ReachDiagnosisRequest"))?;
    let expected = ReachDiagnosisRequest {
        notification_permission: Some("notDetermined".into()),
        battery_exempt: Some(false),
        background_restricted: None,
        auto_start_settings: Some(true),
        standby_bucket: Some("rare".into()),
        last_exit: Some("userRequested".into()),
        last_exit_at_ms: Some(1_765_000_000_000),
    };
    if request != expected {
        fail(errors, format!("{name} decoded to an unexpected request"));
    }
    if serde_json::to_value(&request)? != value {
        fail(
            errors,
            format!("{name} must roundtrip exactly (no backgroundRestricted)"),
        );
    }
    for refused in [
        json!({"batteryExempt": true, "extra": 1}),
        json!({"notificationPermission": "maybe"}),
        json!({"standbyBucket": "never"}),
        json!({"lastExit": "crash"}),
    ] {
        if serde_json::from_value::<ReachDiagnosisRequest>(refused.clone()).is_ok() {
            fail(
                errors,
                format!("ReachDiagnosisRequest must refuse {refused}"),
            );
        }
    }
    let name = "responses/diagnostics_reach.json";
    let value = load_json(&golden.join(name))?;
    let diagnosis: ReachDiagnosis = serde_json::from_value(value.clone())
        .with_context(|| format!("decode golden {name} as Rust ReachDiagnosis"))?;
    let bare = |id: &str| ReachCheck {
        id: id.into(),
        status: "ok".into(),
        value: None,
        action: None,
    };
    if diagnosis.status != "warn"
        || diagnosis.level != ReachLevel::Periodic
        || diagnosis.checks.len() != 8
        || diagnosis.checks[5] != bare("notifications")
        || diagnosis.last_remote_push_at_ms.is_some()
        || diagnosis.catch_up_alerts != 2
    {
        fail(errors, format!("{name} decoded to an unexpected diagnosis"));
    }
    if serde_json::to_value(&diagnosis)? != value {
        fail(errors, format!("{name} must roundtrip exactly"));
    }
    Ok(())
}

fn assert_json_field(
    errors: &mut Vec<String>,
    value: &Value,
    field: &str,
    expected: Value,
    message: &'static str,
) {
    if value.get(field) != Some(&expected) {
        fail(errors, message);
    }
}
