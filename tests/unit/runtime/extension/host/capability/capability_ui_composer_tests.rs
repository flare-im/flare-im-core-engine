use super::*;

fn composer_contribution(
    id: &str,
    title: &str,
    extra: Value,
) -> flare_im_plugin_protocol::manifest::UiContribution {
    let mut raw = json!({
        "id": id, "kind": "composer-action", "schemaVersion": 1, "requiredPermissions": [],
        "schema": {"title": title, "translations": {"en-US": {"title": format!("{title} (en)"), "fields": [], "actions": {}}}}
    });
    for (key, value) in extra.as_object().unwrap() {
        raw[key] = value.clone();
    }
    serde_json::from_value(raw).unwrap()
}
#[tokio::test]
async fn composer_entries_share_query_but_evaluate_their_own_availability_path() {
    use flare_im_plugin_protocol::manifest::ClientPlatform;
    let f = Fixture::new().await;
    {
        let mut catalog = f.catalog.lock().unwrap();
        catalog.plugins[0]
            .operations
            .insert("example.poll.available".into());
        for (id, path) in [("audio", "/audioEnabled"), ("video", "/videoEnabled")] {
            catalog.plugins[0]
                .extensions
                .contributions
                .push(composer_contribution(
                    id,
                    id,
                    json!({"availability": {"operation": "example.poll.available", "path": path}}),
                ));
        }
    }
    for (audio, video) in [(false, true), (true, false), (false, false), (true, true)] {
        *f.availability.lock().unwrap() = json!({"audioEnabled": audio, "videoEnabled": video});
        f.api.invalidate_plugin_catalog().await.unwrap();
        for _ in 0..2 {
            let actions = f
                .api
                .composer_actions(ClientPlatform::Ios, "")
                .await
                .unwrap();
            assert_eq!(actions.iter().any(|a| a.contribution_id == "audio"), audio);
            assert_eq!(actions.iter().any(|a| a.contribution_id == "video"), video);
        }
    }
    assert_eq!(
        f.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c["capabilityId"] == "example.poll.available")
            .count(),
        4
    );
}

#[tokio::test]
async fn composer_entries_with_availability_are_listed_only_when_their_plugin_admits_them() {
    use flare_im_plugin_protocol::manifest::ClientPlatform;
    let f = Fixture::new().await;
    {
        let mut catalog = f.catalog.lock().unwrap();
        catalog.plugins[0]
            .operations
            .insert("example.poll.available".into());
        let contributions = &mut catalog.plugins[0].extensions.contributions;
        contributions.push(composer_contribution(
            "example.poll.create",
            "投票",
            json!({"order": 1}),
        ));
        contributions.push(composer_contribution(
            "example.poll.gated",
            "付费",
            json!({"order": 2, "availability": {"operation": "example.poll.available", "path": "/available"}}),
        ));
        contributions.push(composer_contribution(
            "example.poll.twin",
            "同源",
            json!({"order": 3, "availability": {"operation": "example.poll.available", "path": "/available"}}),
        ));
        // An availability the catalog does not offer cannot be asked: hidden.
        contributions.push(composer_contribution(
            "example.poll.unoffered",
            "未开放",
            json!({"order": 4, "availability": {"operation": "example.poll.close", "path": "/available"}}),
        ));
    }
    let asks = |f: &Fixture| {
        f.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c["capabilityId"] == "example.poll.available")
            .count()
    };
    let ids = |actions: &[crate::extension::capability::ui::PluginComposerAction]| {
        actions
            .iter()
            .map(|a| a.contribution_id.clone())
            .collect::<Vec<_>>()
    };
    let listed = f
        .api
        .composer_actions(ClientPlatform::Ios, "")
        .await
        .unwrap();
    assert_eq!(
        ids(&listed),
        [
            "example.poll.create",
            "example.poll.gated",
            "example.poll.twin"
        ]
    );
    assert_eq!(asks(&f), 1, "one question per plugin operation");
    // The binding form does not expose the declaration.
    let bound = f
        .api
        .plugin_composer_actions(json!({"platform": "ios"}))
        .await
        .unwrap();
    assert!(bound["actions"][1].get("availability").is_none());
    assert_eq!(asks(&f), 1, "a recent answer is reused");
    // A refusal now: the catalog invalidation forgets the old answer.
    *f.availability.lock().unwrap() = json!({"available": false});
    f.api.invalidate_plugin_catalog().await.unwrap();
    let listed = f
        .api
        .composer_actions(ClientPlatform::Ios, "")
        .await
        .unwrap();
    assert_eq!(ids(&listed), ["example.poll.create"]);
    assert_eq!(asks(&f), 2);
    // Only a boolean true admits; errors hide too.
    for answer in [
        json!({"available": "true"}),
        json!({}),
        json!({"available": 1}),
    ] {
        *f.availability.lock().unwrap() = answer.clone();
        f.api.invalidate_plugin_catalog().await.unwrap();
        let listed = f
            .api
            .composer_actions(ClientPlatform::Ios, "")
            .await
            .unwrap();
        assert_eq!(ids(&listed), ["example.poll.create"], "{answer}");
    }
    // The plugin refusing the question hides the entry too.
    *f.availability.lock().unwrap() = json!("refuse");
    f.api.invalidate_plugin_catalog().await.unwrap();
    let listed = f
        .api
        .composer_actions(ClientPlatform::Ios, "")
        .await
        .unwrap();
    assert_eq!(ids(&listed), ["example.poll.create"]);
    // A hidden entry comes back once its plugin admits it again.
    *f.availability.lock().unwrap() = json!({"available": true});
    f.api.invalidate_plugin_catalog().await.unwrap();
    let before = asks(&f);
    let listed = f
        .api
        .composer_actions(ClientPlatform::Ios, "")
        .await
        .unwrap();
    assert_eq!(ids(&listed).len(), 3);
    assert_eq!(asks(&f), before + 1);
    // A slow answer is not waited for: the listing finishes, the entry hides.
    *f.availability.lock().unwrap() = json!("slow");
    f.api.invalidate_plugin_catalog().await.unwrap();
    let started = std::time::Instant::now();
    let listed = f
        .api
        .composer_actions(ClientPlatform::Ios, "")
        .await
        .unwrap();
    assert_eq!(ids(&listed), ["example.poll.create"]);
    assert!(started.elapsed() < std::time::Duration::from_millis(4000));
}
#[tokio::test]
async fn composer_actions_list_authorized_entries_for_the_platform_in_order() {
    use flare_im_plugin_protocol::manifest::ClientPlatform;
    let f = Fixture::new().await;
    {
        let mut catalog = f.catalog.lock().unwrap();
        let contributions = &mut catalog.plugins[0].extensions.contributions;
        contributions.push(composer_contribution(
            "example.poll.later",
            "以后",
            json!({}),
        ));
        contributions.push(composer_contribution(
            "example.poll.create",
            "投票",
            json!({"icon": "poll", "order": 100, "firstScreenRank": 30}),
        ));
        // Older catalogs or a hand-made projection: the bad icon is dropped, not the entry.
        let mut odd = composer_contribution("example.poll.odd", "问卷", json!({"order": 100}));
        odd.icon = Some("Not An Icon".into());
        contributions.push(odd);
        let mut future = composer_contribution("example.poll.v2", "新版", json!({}));
        future.schema_version = 2;
        contributions.push(future);
        let mut web_only = catalog.plugins[0].clone();
        web_only.plugin_id = "example.webonly".into();
        web_only.extensions.platforms = vec![ClientPlatform::Web];
        web_only.extensions.contributions = vec![composer_contribution(
            "example.webonly.open",
            "网页",
            json!({"icon": "globe", "order": 1}),
        )];
        catalog.plugins.push(web_only);
    }
    let ios = f
        .api
        .composer_actions(ClientPlatform::Ios, "zh-CN")
        .await
        .unwrap();
    assert_eq!(ios[0].first_screen_rank, Some(30));
    let listed: Vec<_> = ios
        .iter()
        .map(|a| {
            (
                a.contribution_id.as_str(),
                a.title.as_str(),
                a.icon.as_deref(),
                a.order,
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            ("example.poll.create", "投票", Some("poll"), 100),
            ("example.poll.odd", "问卷", None, 100),
            ("example.poll.later", "以后", None, 1000),
        ],
        "composer actions only, by order then title; message cards and unknown versions are not entries"
    );
    let web = f
        .api
        .composer_actions(ClientPlatform::Web, "en-GB")
        .await
        .unwrap();
    assert_eq!(web[0].plugin_id, "example.webonly");
    assert_eq!(web[1].title, "投票 (en)", "language fallback for the title");

    let bound = f
        .api
        .plugin_composer_actions(json!({"platform": "android", "locale": "en-US"}))
        .await
        .unwrap();
    assert_eq!(
        bound["actions"][0],
        json!({"pluginId":"example.poll","contributionId":"example.poll.create","title":"投票 (en)","icon":"poll","order":100,"firstScreenRank":30})
    );
    assert!(bound["actions"][1].get("icon").is_none());
    for bad in [
        json!({}),
        json!({"platform": "desktop"}),
        json!({"platform": "ios", "tenantId": "202"}),
        json!({"platform": "ios", "locale": "x".repeat(33)}),
    ] {
        assert!(f.api.plugin_composer_actions(bad).await.is_err());
    }
    f.catalog.lock().unwrap().tenant_id = "202".into();
    assert!(
        f.api
            .composer_actions(ClientPlatform::Ios, "")
            .await
            .unwrap()
            .is_empty(),
        "another tenant's catalog lists nothing"
    );
    let calls = f.calls.lock().unwrap();
    assert!(
        calls
            .iter()
            .all(|c| c["capabilityId"] == flare_im_plugin_protocol::ui::UI_CATALOG_OPERATION),
        "listing reads the catalog only"
    );
    assert_eq!(
        calls.len(),
        4,
        "every listing fetches a fresh catalog; bad requests fetch none"
    );
}
/// Core issues the catalog valid for 30 s on its own clock. A device clock
/// minutes ahead of the server must not expire it (no entries, no "+"), nor
/// one minutes behind keep an expired one; the same holds for a catalog the
/// host hands back to evaluate an action.
#[tokio::test]
async fn catalog_validity_is_judged_on_the_server_clock() {
    use flare_im_plugin_protocol::manifest::ClientPlatform;
    for ahead_ms in [5 * 60_000_i64, -5 * 60_000] {
        let mut f = Fixture::new().await;
        let clock =
            crate::runtime::link::server_clock::test_support::clock_with_device_ahead_by(ahead_ms);
        f.api = f.api.clone().with_server_clock(clock.clone());
        f.catalog.lock().unwrap().plugins[0]
            .extensions
            .contributions
            .push(composer_contribution(
                "example.poll.create",
                "投票",
                json!({}),
            ));

        f.catalog.lock().unwrap().valid_until_ms = clock.now_ms() + 30_000;
        let live = f
            .api
            .composer_actions(ClientPlatform::Ios, "")
            .await
            .unwrap();
        assert_eq!(
            live.iter()
                .map(|a| a.contribution_id.as_str())
                .collect::<Vec<_>>(),
            ["example.poll.create"],
            "a live catalog, device clock ahead by {ahead_ms} ms"
        );
        let host_catalog = f.api.plugin_ui_catalog().await.unwrap();
        let action = json!({
            "catalog": host_catalog, "platform": "ios", "pluginId": "example.poll",
            "contributionId": "example.poll.card", "actionId": "vote",
            "userGesture": true, "payload": {"pollId": "poll-1"},
        });
        let evaluated = f.api.plugin_ui_action(action.clone()).await;
        assert!(
            evaluated.is_ok(),
            "a live host catalog, device clock ahead by {ahead_ms} ms: {evaluated:?}"
        );

        f.catalog.lock().unwrap().valid_until_ms = clock.now_ms() - 1_000;
        let expired = f
            .api
            .composer_actions(ClientPlatform::Ios, "")
            .await
            .unwrap();
        assert!(
            expired.is_empty(),
            "an expired catalog, device clock ahead by {ahead_ms} ms"
        );
        let mut stale = action;
        stale["catalog"]["validUntilMs"] = json!(clock.now_ms() - 1_000);
        assert!(
            f.api.plugin_ui_action(stale).await.is_err(),
            "an expired host catalog, device clock ahead by {ahead_ms} ms"
        );
    }
}

#[tokio::test]
async fn composer_priority_comes_from_current_client_visible_plugin_configuration() {
    use flare_im_plugin_protocol::manifest::ClientPlatform;
    let f = Fixture::new().await;
    {
        let mut catalog = f.catalog.lock().unwrap();
        let plugin = &mut catalog.plugins[0];
        plugin.extensions.contributions = vec![composer_contribution(
            "example.poll.create",
            "Poll",
            json!({"order": 0}),
        )];
        plugin
            .configuration
            .insert("composerOrder".into(), json!(500));
        let mut earlier = plugin.clone();
        earlier.plugin_id = "example.other".into();
        earlier.configuration.clear();
        earlier.extensions.contributions = vec![composer_contribution(
            "example.other.open",
            "Other",
            json!({"order": 200}),
        )];
        catalog.plugins.push(earlier);
    }
    let actions = f
        .api
        .composer_actions(ClientPlatform::Web, "en-US")
        .await
        .unwrap();
    assert_eq!(actions[0].contribution_id, "example.other.open");
    assert_eq!(actions[1].order, 500);
    f.catalog.lock().unwrap().plugins[0]
        .configuration
        .insert("composerOrder".into(), json!(-100));
    let reordered = f
        .api
        .composer_actions(ClientPlatform::Web, "en-US")
        .await
        .unwrap();
    assert_eq!(reordered[0].contribution_id, "example.poll.create");
    assert_eq!(reordered[0].order, -100);
    f.catalog.lock().unwrap().plugins[0]
        .configuration
        .insert("composerOrder".into(), json!("invalid"));
    let fallback = f
        .api
        .composer_actions(ClientPlatform::Web, "en-US")
        .await
        .unwrap();
    assert_eq!(fallback[0].order, 0);
}

/// The forward-compatibility guard: `plugin_catalog_newer.json` is a catalog
/// from a server newer than this client, and hosts hand it back raw. What this
/// client cannot read costs only that contribution or plugin, the same through
/// `parse_catalog` and both request APIs: a contribution of an unknown kind is
/// dropped, one with an unknown field is shown as needing an upgrade, a plugin
/// with an unknown field is `incompatible_version`.
#[tokio::test]
async fn a_catalog_from_a_newer_server_costs_only_what_this_client_cannot_read() {
    use crate::extension::capability::ui;
    use flare_im_plugin_protocol::{
        manifest::UiContribution,
        ui::{UiUnavailablePlugin, UiUnavailableReason},
    };
    use serde_json::from_value;

    let raw: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/vectors/plugin_catalog_newer.json"
    )))
    .unwrap();
    // A strict read refuses every plugin here, so nothing below passes by accident.
    for plugin in raw["plugins"].as_array().unwrap() {
        assert!(from_value::<ClientPlugin>(plugin.clone()).is_err());
    }
    let readable: Vec<_> = raw["plugins"][0]["extensions"]["contributions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| from_value::<UiContribution>((*c).clone()).is_ok())
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(readable, ["example.poll.card", "example.poll.tally"]);

    let vocabulary =
        crate::runtime::extension::host::PluginClient::of(None, &Default::default(), false)
            .vocabulary;
    let catalog = ui::parse_catalog(&raw, &vocabulary).unwrap();
    assert_eq!(catalog.plugins.len(), 1);
    assert_eq!(catalog.plugins[0].plugin_id, "example.poll");
    let contributions: Vec<_> = catalog.plugins[0]
        .extensions
        .contributions
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(
        contributions,
        [
            "example.poll.card",
            "example.poll.anchored",
            "example.poll.tally"
        ]
    );
    let anchored = &catalog.plugins[0].extensions.contributions[1];
    assert!(
        anchored.upgrade.is_some(),
        "an unreadable contribution becomes a placeholder"
    );
    assert_eq!(anchored.schema.title, "Anchored");
    assert!(anchored.schema.actions.is_empty());
    assert_eq!(
        catalog.unavailable,
        [
            UiUnavailablePlugin {
                plugin_id: "example.off".into(),
                reason: UiUnavailableReason::Disabled,
            },
            UiUnavailablePlugin {
                plugin_id: "example.newer".into(),
                reason: UiUnavailableReason::IncompatibleVersion,
            },
        ]
    );

    let f = Fixture::new().await;
    let resolve_request = |catalog: &Value, plugin: &str, contribution: &str| {
        json!({
            "catalog": catalog, "platform": "ios",
            "message": {"pluginId": plugin, "contributionId": contribution, "schemaVersion": 1,
                        "summary": "Poll", "payload": {"pollId": "poll-1", "question": "Lunch?"}},
        })
    };
    let action_request = |catalog: &Value, plugin: &str, contribution: &str| {
        json!({
            "catalog": catalog, "platform": "ios", "pluginId": plugin,
            "contributionId": contribution, "actionId": "vote",
            "userGesture": true, "payload": {"pollId": "poll-1"},
        })
    };

    // The contributions around the unreadable ones still work.
    for (contribution, title) in [
        ("example.poll.card", "Poll"),
        ("example.poll.tally", "Tally"),
    ] {
        let view = f
            .api
            .resolve_plugin_message(resolve_request(&raw, "example.poll", contribution))
            .await
            .unwrap();
        assert_eq!(view["available"], true, "{contribution}");
        assert_eq!(view["title"], title, "{contribution}");
        assert_eq!(view["fields"][0]["value"], "Lunch?", "{contribution}");
        let action = f
            .api
            .plugin_ui_action(action_request(&raw, "example.poll", contribution))
            .await
            .unwrap();
        assert_eq!(
            action["target"]["operation"], "example.poll.vote",
            "{contribution}"
        );
        assert_eq!(
            action["payload"],
            json!({"pollId": "poll-1"}),
            "{contribution}"
        );
    }

    // What was dropped or kept as a placeholder is an inert card and an
    // unavailable action, not a failed request.
    for (plugin, contribution, reason) in [
        (
            "example.poll",
            "example.poll.hologram",
            "incompatible_version",
        ),
        ("example.poll", "example.poll.anchored", "upgrade_required"),
        (
            "example.newer",
            "example.newer.card",
            "incompatible_version",
        ),
    ] {
        let view = f
            .api
            .resolve_plugin_message(resolve_request(&raw, plugin, contribution))
            .await
            .unwrap();
        assert_eq!(view["available"], false, "{contribution}");
        assert_eq!(view["unavailableReason"], reason, "{contribution}");
        let error = f
            .api
            .plugin_ui_action(action_request(&raw, plugin, contribution))
            .await
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("sdk.plugin.ui_action_unavailable"),
            "{contribution}: {error}"
        );
    }

    // Only an unreadable envelope refuses the request.
    let unreadable = json!({"tenantId": "201", "plugins": []});
    for refused in [
        f.api
            .resolve_plugin_message(resolve_request(
                &unreadable,
                "example.poll",
                "example.poll.card",
            ))
            .await,
        f.api
            .plugin_ui_action(action_request(
                &unreadable,
                "example.poll",
                "example.poll.card",
            ))
            .await,
    ] {
        let error = refused.unwrap_err();
        assert!(
            error.to_string().contains("sdk.plugin.invalid_ui_request"),
            "{error}"
        );
    }
}

fn native_reauth_request(fixture: &Fixture) -> Value {
    // A native target is read only for a host whose profile allows it.
    host_allows(&fixture.api, &["reauthenticate"]);
    let mut catalog = fixture.catalog.lock().unwrap();
    let plugin = &mut catalog.plugins[0];
    plugin
        .extensions
        .native_capabilities
        .push(NativeCapability::Reauthenticate);
    plugin
        .transient_operations
        .insert("example.poll.vote".into());
    let contribution = &mut plugin.extensions.contributions[0];
    let action = contribution
        .schema
        .actions
        .iter_mut()
        .find(|action| action.id == "vote")
        .unwrap();
    action.target = UiActionTarget::native(NativeCapability::Reauthenticate);
    action.command = None;
    action.continuation = None;
    json!({"pluginId":plugin.plugin_id,"contributionId":contribution.id,"actionId":action.id,"platform":"web","expectedUserId":"u1","conversationId":"conversation-1","_session":{"tenantId":"201","userId":"u1"},"operation":"example.poll.vote","payload":{"pollId":"poll-1"}})
}

#[tokio::test]
async fn native_reauth_dispatch_rechecks_transient_authority_and_never_uses_a_page_command() {
    let f = Fixture::new().await;
    let request = native_reauth_request(&f);
    let response = f.api.plugin_native_invoke(request.clone()).await.unwrap();
    assert_eq!(response["success"], true);
    {
        let calls = f.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[0]["capabilityId"],
            flare_im_plugin_protocol::ui::UI_CATALOG_OPERATION
        );
        assert_eq!(calls[1]["capabilityId"], "example.poll.vote");
        assert_eq!(calls[1]["payload"], request["payload"]);
        assert!(calls[1]["payload"].get("commandId").is_none());
    }
    f.catalog.lock().unwrap().plugins[0]
        .transient_operations
        .clear();
    assert!(f.api.plugin_native_invoke(request).await.is_err());
    assert_eq!(
        f.calls.lock().unwrap().len(),
        3,
        "fresh revoked catalog does not dispatch business input"
    );
}

#[tokio::test]
async fn native_reauth_refuses_cross_identity_command_ids_and_late_logout() {
    let f = Fixture::new().await;
    let request = native_reauth_request(&f);
    let mut invalids = [request.clone(), request.clone(), request.clone()];
    invalids[0]["expectedUserId"] = json!("other");
    invalids[1]["_session"]["userId"] = json!("other");
    invalids[2]["page"] = json!("example.poll.page.other");
    for invalid in invalids {
        assert!(f.api.plugin_native_invoke(invalid).await.is_err());
    }
    let mut bad = request.clone();
    bad["_session"]["tenantId"] = json!("other");
    assert!(f.api.plugin_native_invoke(bad).await.is_err());
    let mut bad = request.clone();
    bad["payload"]["nested"] = json!({"commandId":"must-not-journal"});
    assert!(f.api.plugin_native_invoke(bad).await.is_err());
    assert!(f.calls.lock().unwrap().is_empty());
    let mut other = request.clone();
    other["operation"] = json!("other.provider.set");
    assert!(f.api.plugin_native_invoke(other).await.is_err());
    assert_eq!(f.calls.lock().unwrap().len(), 1);
    f.hold.store(true, Ordering::SeqCst);
    let api = f.api.clone();
    let pending = tokio::spawn(async move { api.plugin_native_invoke(request).await });
    f.entered.notified().await;
    *f.user.write().await = String::new();
    f.release.notify_one();
    assert!(pending.await.unwrap().is_err());
    assert_eq!(
        f.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| call["capabilityId"] == "example.poll.vote")
            .count(),
        0
    );
}

#[tokio::test]
async fn native_authentication_validates_but_never_returns_any_form_secret() {
    let f = Fixture::new().await;
    let _ = native_reauth_request(&f);
    {
        let mut catalog = f.catalog.lock().unwrap();
        let document = &mut catalog.plugins[0].extensions.contributions[0].schema;
        document.inputs.push(serde_json::from_value(json!({"id":"arbitrarySecret","kind":"text","label":"Secret","required":true,"maxLength":64})).unwrap());
        document
            .actions
            .iter_mut()
            .find(|action| action.id == "vote")
            .unwrap()
            .form = vec!["arbitrarySecret".into()];
    }
    let mut request = invoke("web");
    assert_eq!(
        f.api.invoke_plugin_action(request.clone()).await.unwrap()["kind"],
        "formErrors"
    );
    request["formValues"] = json!({"arbitrarySecret":"test-secret-do-not-serialize"});
    let outcome = f.api.invoke_plugin_action(request).await.unwrap();
    assert_eq!(outcome["kind"], "host");
    assert!(outcome["payload"].get("arbitrarySecret").is_none());
    assert!(!outcome.to_string().contains("test-secret-do-not-serialize"));
    assert!(
        f.calls
            .lock()
            .unwrap()
            .iter()
            .all(|call| call["capabilityId"] == flare_im_plugin_protocol::ui::UI_CATALOG_OPERATION)
    );
}

/// The catalog request carries the descriptor of the host profile: without
/// one, vocabulary version 1 and no native capability; with one, the engine
/// vocabulary within the kit's and the allowlist.
#[tokio::test]
async fn the_catalog_read_sends_the_descriptor_of_the_host_profile() {
    let f = Fixture::new().await;
    let last_descriptor = |f: &Fixture| {
        f.calls
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|c| c["capabilityId"] == flare_im_plugin_protocol::ui::UI_CATALOG_OPERATION)
            .map(|c| c["payload"]["descriptor"].clone())
            .unwrap()
    };
    f.api.plugin_ui_catalog().await.unwrap();
    let plain = last_descriptor(&f);
    assert_eq!(
        plain["vocabulary"],
        flare_im_plugin_protocol::ui::UI_VOCABULARY_VERSION
    );
    assert_eq!(plain["native"], json!([]));
    assert_eq!(plain["renderers"], json!([]));
    assert!(
        !plain["blocks"]
            .as_array()
            .unwrap()
            .contains(&json!("chart"))
    );
    assert!(plain.get("bundle").is_none());

    host_allows(&f.api, &["clipboardWrite", "documentCapture"]);
    f.api.plugin_ui_catalog().await.unwrap();
    let declared = last_descriptor(&f);
    assert_eq!(declared["platform"], "ios");
    assert_eq!(
        declared["native"],
        json!(["clipboardWrite", "documentCapture"])
    );
    assert!(
        declared["blocks"]
            .as_array()
            .unwrap()
            .contains(&json!("chart"))
    );
    let parsed: flare_im_plugin_protocol::ui::ClientUiDescriptor =
        serde_json::from_value(declared).unwrap();
    parsed.validate().unwrap();
}

fn hot_delivery_catalog() -> Value {
    let chart = json!({"kind": "chart", "chartKind": "bar", "seriesPath": "/days",
                       "labelPath": "/label", "valuePath": "/value"});
    let mut required_chart = chart.clone();
    required_chart["required"] = json!(true);
    json!({
        "tenantId": "201", "version": 1, "validUntilMs": 4_102_444_800_000_i64,
        "plugins": [{
            "pluginId": "example.poll", "version": "1.0.0",
            "manifestDigest": format!("sha256:{}", "a".repeat(64)),
            "grantRevision": 1, "operations": ["example.poll.vote"],
            "extensions": {"platforms": ["ios"], "contributions": [
                {"id": "example.poll.chart", "kind": "message-content", "schemaVersion": 1,
                 "requiredPermissions": [],
                 "schema": {"title": "Chart", "blocks": [chart, {"kind": "text", "text": "Fallback"}]}},
                {"id": "example.poll.required", "kind": "message-content", "schemaVersion": 1,
                 "requiredPermissions": [],
                 "schema": {"title": "Needs a chart", "blocks": [required_chart]}},
                {"id": "example.poll.core", "kind": "message-content", "schemaVersion": 1,
                 "requiredPermissions": [],
                 "schema": {"title": "From Core"}, "upgrade": {"minBuild": 41020}},
                {"id": "example.poll.unsupported", "kind": "message-content", "schemaVersion": 1,
                 "requiredPermissions": [],
                 "schema": {"title": "Copy only"}, "upgrade": {"unsupported": true}}
            ]}
        }]
    })
}

/// A block the host does not render falls back (the rest of the card shows);
/// a `required` one, and Core's own placeholder, give the upgrade view.
#[tokio::test]
async fn unknown_blocks_fall_back_and_unreadable_cards_ask_for_an_upgrade() {
    let f = Fixture::new().await;
    let catalog = hot_delivery_catalog();
    let resolve = |contribution: &str| {
        json!({
            "catalog": catalog, "platform": "ios",
            "message": {"pluginId": "example.poll", "contributionId": contribution,
                        "schemaVersion": 1, "summary": "Poll",
                        "payload": {"days": [{"label": "Mon", "value": 3}]}},
        })
    };

    // No profile: vocabulary version 1, no chart.
    let fallback = f
        .api
        .resolve_plugin_message(resolve("example.poll.chart"))
        .await
        .unwrap();
    assert_eq!(fallback["available"], true);
    let kinds: Vec<_> = fallback["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["kind"].clone())
        .collect();
    assert_eq!(kinds, [json!("text")]);

    let required = f
        .api
        .resolve_plugin_message(resolve("example.poll.required"))
        .await
        .unwrap();
    assert_eq!(required["available"], false);
    assert_eq!(required["unavailableReason"], "upgrade_required");
    assert!(required.get("minBuild").is_none());

    let core = f
        .api
        .resolve_plugin_message(resolve("example.poll.core"))
        .await
        .unwrap();
    assert_eq!(core["available"], false);
    assert_eq!(core["unavailableReason"], "upgrade_required");
    assert_eq!(core["minBuild"], 41020);

    // Only a capability this host withholds stands in the way: no update offer.
    let unsupported = f
        .api
        .resolve_plugin_message(resolve("example.poll.unsupported"))
        .await
        .unwrap();
    assert_eq!(unsupported["available"], false);
    assert_eq!(unsupported["unavailableReason"], "unsupported_platform");
    assert!(unsupported.get("minBuild").is_none());

    // A kit that draws charts reads both.
    host_allows(&f.api, &[]);
    let full = f
        .api
        .resolve_plugin_message(resolve("example.poll.chart"))
        .await
        .unwrap();
    assert_eq!(full["available"], true);
    assert_eq!(full["blocks"][0]["kind"], "chart");
    let required = f
        .api
        .resolve_plugin_message(resolve("example.poll.required"))
        .await
        .unwrap();
    assert_eq!(required["available"], true);
}

/// "+" and "Me" list a placeholder with `upgrade`, so hosts mark it.
#[tokio::test]
async fn composer_and_account_placeholders_are_listed_with_their_upgrade() {
    use flare_im_plugin_protocol::manifest::ClientPlatform;
    let f = Fixture::new().await;
    {
        let mut catalog = f.catalog.lock().unwrap();
        let plugin = &mut catalog.plugins[0];
        for (id, kind, upgrade) in [
            (
                "example.poll.compose-next",
                "composer-action",
                json!({"minBuild": 7}),
            ),
            (
                "example.poll.me-next",
                "account-entry",
                json!({"minBuild": 7}),
            ),
            (
                "example.poll.compose-never",
                "composer-action",
                json!({"unsupported": true}),
            ),
            (
                "example.poll.me-never",
                "account-entry",
                json!({"unsupported": true}),
            ),
        ] {
            plugin.extensions.contributions.push(
                serde_json::from_value(json!({
                    "id": id, "kind": kind, "schemaVersion": 1, "requiredPermissions": [],
                    "schema": {"title": "Next"}, "upgrade": upgrade
                }))
                .unwrap(),
            );
        }
    }
    let composer = f
        .api
        .composer_actions(ClientPlatform::Ios, "")
        .await
        .unwrap();
    let placeholder = composer
        .iter()
        .find(|a| a.contribution_id == "example.poll.compose-next")
        .unwrap();
    assert_eq!(placeholder.upgrade.as_ref().unwrap().min_build, Some(7));
    assert!(
        composer
            .iter()
            .filter(|a| a.contribution_id != "example.poll.compose-next")
            .all(|a| a.upgrade.is_none())
    );
    let entries = f
        .api
        .account_entries(ClientPlatform::Ios, "")
        .await
        .unwrap();
    let entry = entries
        .iter()
        .find(|e| e.contribution_id == "example.poll.me-next")
        .unwrap();
    assert_eq!(entry.page, "");
    assert_eq!(entry.upgrade.as_ref().unwrap().min_build, Some(7));
    // An unsupported placeholder is never listed: no build of this client offers it.
    assert!(
        !composer
            .iter()
            .any(|a| a.contribution_id == "example.poll.compose-never")
    );
    assert!(
        !entries
            .iter()
            .any(|e| e.contribution_id == "example.poll.me-never")
    );
}
