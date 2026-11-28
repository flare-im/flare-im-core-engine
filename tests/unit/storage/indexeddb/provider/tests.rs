use super::*;
use wasm_bindgen_test::wasm_bindgen_test;

fn install_regression_host() -> wasm_bindgen::JsValue {
    let host = js_sys::eval(r#"
        globalThis.eventStorage = {messages: [], conversations: [], pendingSends: [], cursors: {}, fail: false, readFail: false, conversationFail: false, writes: 0};
        ({
            loadSnapshot: () => eventStorage.readFail ? Promise.reject('read unavailable') : JSON.stringify(eventStorage),
            saveMessage: ({message}) => {
                if (eventStorage.fail) return Promise.reject('disk full');
                eventStorage.writes++;
                eventStorage.messages = eventStorage.messages.filter(m => m.serverId !== message.serverId);
                eventStorage.messages.push(message); return Promise.resolve();
            },
            commitOutgoing: () => Promise.reject("unused by this test"),
            savePendingSend: ({entry}) => {eventStorage.pendingSends = [entry]; return Promise.resolve()},
            saveCursor: ({key, value}) => {eventStorage.cursors[key] = value; return Promise.resolve()},
            saveConversation: ({conversation}) => {
                if (eventStorage.conversationFail) return Promise.reject('conversation disk full');
                eventStorage.conversations = eventStorage.conversations.filter(c => c.conversationId !== conversation.conversationId);
                eventStorage.conversations.push(conversation); return Promise.resolve();
            }, deleteMessage: ({id}) => {
                if (eventStorage.fail) return Promise.reject('disk full');
                eventStorage.messages = eventStorage.messages.filter(m => m.serverId !== id);
                return Promise.resolve();
            },
            deleteConversation: () => Promise.resolve(), deletePendingSend: () => Promise.resolve()
        })
    "#).unwrap();
    super::super::host::set_storage_host(&host).unwrap();
    host
}

fn regression_message(id: &str, seq: u64) -> IMMessage {
    let mut message = IMMessage::new(Default::default());
    message.server_id = id.into();
    message.client_msg_id = format!("local-{id}");
    message.conversation_id = "c".into();
    message.sender_id = "u".into();
    message.conversation_seq = seq;
    message.status = 2;
    message.encoded_content = flare_im_core_engine::content::ContentBuilder::text("original")
        .build()
        .encode();
    message
}

#[wasm_bindgen_test]
async fn message_batch_uses_one_host_write_and_restores_all_rows() {
    let host = install_regression_host();
    let batch_write = js_sys::eval(
        r#"(({messages}) => {
            eventStorage.writes++;
            eventStorage.messages.push(...messages);
            return Promise.resolve();
        })"#,
    )
    .unwrap();
    js_sys::Reflect::set(&host, &"saveMessages".into(), &batch_write).unwrap();
    super::super::host::set_storage_host(&host).unwrap();

    let store = build_web_store_provider("core", "a", "u").await.unwrap();
    store
        .messages
        .save_batch(&[
            regression_message("first", 1),
            regression_message("second", 2),
        ])
        .await
        .unwrap();
    assert_eq!(
        js_sys::eval("eventStorage.writes").unwrap().as_f64(),
        Some(1.0)
    );
    let reopened = build_web_store_provider("core", "a", "u").await.unwrap();
    assert!(reopened.messages.get("first").await.unwrap().is_some());
    assert!(reopened.messages.get("second").await.unwrap().is_some());
}

#[wasm_bindgen_test]
async fn lazy_boot_reads_only_metadata_and_fetches_windows_and_unloaded_edits() {
    let host = install_regression_host();
    let seeded = build_web_store_provider("core", "a", "u").await.unwrap();
    seeded
        .conversations
        .save_one(&Conversation::from_conversation_id("c".into()))
        .await
        .unwrap();
    let rows = (1..=10)
        .map(|seq| regression_message(&format!("message-{seq}"), seq))
        .collect::<Vec<_>>();
    seeded.messages.save_batch(&rows).await.unwrap();

    let configure = js_sys::eval(
        r#"((host) => {
            globalThis.messageReads = [];
            host.loadSnapshot = ({ metadataOnly }) => {
                if (!metadataOnly) throw Error('startup must not load message bodies');
                return JSON.stringify({conversations: eventStorage.conversations});
            };
            host.readMessages = (query) => {
                messageReads.push(query);
                const rows = eventStorage.messages.filter(row => {
                    if (query.kind === 'ids') return query.ids.includes(row.serverId) || query.ids.includes(row.clientMsgId);
                    if (query.kind !== 'timeline') throw Error('unexpected full scan');
                    return row.conversationId === query.conversationId
                        && (query.beforeSeq === undefined || row.conversationSeq < query.beforeSeq)
                        && (query.afterSeq === undefined || row.conversationSeq > query.afterSeq);
                });
                const sign = query.afterSeq === undefined ? -1 : 1;
                rows.sort((left, right) => sign * (left.conversationSeq - right.conversationSeq));
                return JSON.stringify(rows.slice(0, query.limit ?? rows.length));
            };
        })"#,
    )
    .unwrap();
    let configure = js_sys::Function::from(configure);
    configure
        .call1(&wasm_bindgen::JsValue::NULL, &host)
        .unwrap();
    super::super::host::set_storage_host(&host).unwrap();

    let store = build_web_store_provider("core", "a", "u").await.unwrap();
    assert_eq!(store.conversations.list().await.unwrap().len(), 1);
    assert_eq!(
        js_sys::eval("messageReads.length").unwrap().as_f64(),
        Some(0.0)
    );
    let latest = store.messages.get_by_conversation("c", 0, 2).await.unwrap();
    assert_eq!(latest[0].conversation_seq, 10);
    assert_eq!(latest[1].conversation_seq, 9);
    let older = store.messages.get_by_conversation("c", 9, 2).await.unwrap();
    assert_eq!(older[0].conversation_seq, 8);
    assert_eq!(older[1].conversation_seq, 7);
    assert_eq!(
        store
            .messages
            .get_by_conversation("c", i64::MAX as u64 - 1, 1)
            .await
            .unwrap()[0]
            .conversation_seq,
        10
    );
    assert_eq!(
        store.messages.oldest_conversation_seq("c").await.unwrap(),
        Some(1)
    );
    let content = flare_im_core_engine::content::ContentBuilder::text("edited while unloaded")
        .build()
        .encode();
    assert_eq!(
        store
            .messages
            .apply_edit_event("message-2", content, Some(50))
            .await
            .unwrap(),
        EditApplyResult::Applied
    );
    let edited = store.messages.get("message-2").await.unwrap().unwrap();
    assert!(edited.is_edited);
    assert_eq!(
        js_sys::eval("messageReads.map(r => r.kind).join(',')")
            .unwrap()
            .as_string()
            .as_deref(),
        Some("timeline,timeline,timeline,timeline,ids")
    );
}

#[wasm_bindgen_test]
async fn authoritative_reaction_removal_and_ambiguous_aliases_survive_restart() {
    install_regression_host();
    let store = build_web_store_provider("core", "a", "u").await.unwrap();
    let original = regression_message("reaction", 1);
    store.messages.save_one(&original).await.unwrap();
    store
        .messages
        .apply_reaction_event("c", "reaction", "u", "👍", 1, Some(10))
        .await
        .unwrap();
    let mut snapshot = original.to_proto();
    snapshot.reaction_states.push(Default::default());
    snapshot.reaction_states[0].user_id = "u".into();
    snapshot.reaction_states[0].emoji = "👍".into();
    snapshot.reaction_states[0].event_seq = 20;
    store
        .messages
        .save_one(&IMMessage::new(snapshot))
        .await
        .unwrap();
    let mut other = regression_message("other", 2);
    other.client_msg_id = original.client_msg_id.clone();
    other.conversation_id = "other".into();
    store.messages.save_one(&other).await.unwrap();
    drop(store);
    let store = build_web_store_provider("core", "a", "u").await.unwrap();
    let message = store.messages.get("reaction").await.unwrap().unwrap();
    assert!(message.reactions.is_empty());
    assert_eq!(message.attributes["lastReactionEventSeq:u:👍"], "20");
    assert_eq!(message.attributes["reactionsJson"], "[]");
    assert_eq!(
        store
            .messages
            .apply_reaction_event("c", "reaction", "u", "👍", 1, Some(10))
            .await
            .unwrap(),
        OperationApplyResult::IgnoredStale
    );
    assert!(
        store
            .messages
            .get_by_client_msg_id(&original.client_msg_id)
            .await
            .unwrap()
            .is_none()
    );
}

#[wasm_bindgen_test]
async fn authoritative_snapshots_and_scoped_operations_survive_restart() {
    install_regression_host();
    let store = build_web_store_provider("core", "a", "u").await.unwrap();
    let original = regression_message("edit", 1);
    store.messages.save_one(&original).await.unwrap();
    store
        .messages
        .apply_edit_event("edit", original.encoded_content.clone(), Some(10))
        .await
        .unwrap();
    let mut newer = original.clone();
    newer.encoded_content.clear();
    newer.content = Some(flare_im_core_engine::json::from_value(flare_im_core_engine::serde_json::json!({"contentType":"text","text":"latest","mentions":[]})).unwrap());
    newer.materialize_encoded_content_from_elem();
    let mut wire = newer.to_proto();
    wire.last_edit_seq = 20;
    let latest = IMMessage::new(wire);
    store.messages.save_one(&latest).await.unwrap();
    store.messages.save_one(&original).await.unwrap();
    assert_eq!(
        store
            .messages
            .apply_reaction_event("other", "edit", "u", "👍", 1, Some(30))
            .await
            .unwrap(),
        OperationApplyResult::NotFound
    );
    assert_eq!(
        store
            .messages
            .apply_reaction_event("c", "edit", "u", "👍", 1, Some(30))
            .await
            .unwrap(),
        OperationApplyResult::Applied
    );
    let mut pending = regression_message("local", 0);
    pending.local_state.is_local = true;
    pending.local_state.sending = true;
    store.messages.save_one(&pending).await.unwrap();
    let mut remote = regression_message("remote", 2);
    remote.client_msg_id = pending.client_msg_id.clone();
    remote.conversation_id = "other".into();
    remote.sender_id = "other".into();
    store.messages.save_one(&remote).await.unwrap();
    let reopened = build_web_store_provider("core", "a", "u").await.unwrap();
    assert!(reopened.messages.get("local").await.unwrap().is_some());
    let actual = reopened.messages.get("edit").await.unwrap().unwrap();
    assert_eq!(actual.encoded_content, latest.encoded_content);
    assert_eq!(actual.attributes["lastEditEventSeq"], "20");
    assert_eq!(actual.reactions[0].count, 1);
    super::super::host::clear_storage_host();
}

#[wasm_bindgen_test]
async fn terminal_snapshots_clear_all_copies_and_retry_conversation_persistence() {
    install_regression_host();
    let store = build_web_store_provider("core", "a", "u").await.unwrap();
    let mut original = regression_message("m", 1);
    original.content = Some(flare_im_core_engine::json::from_value(flare_im_core_engine::serde_json::json!({"contentType":"text","text":"private","mentions":[]})).unwrap());
    original
        .extensions
        .insert("preview".into(), b"private".to_vec());
    store.messages.save_one(&original).await.unwrap();
    store
        .conversations
        .save_one(&Conversation {
            conversation_id: "c".into(),
            last_message_id: Some("m".into()),
            last_message_preview: Some("private".into()),
            max_seq: 1,
            ..Default::default()
        })
        .await
        .unwrap();
    store
        .messages
        .apply_retention_scheduled_event(
            "m",
            &MessageRetentionPolicy::default(),
            &MessageRetentionState {
                lifecycle: 3,
                content_visibility: 1,
                ..Default::default()
            },
            10,
            Some(10),
        )
        .await
        .unwrap();
    store
        .messages
        .apply_edit_event("m", original.encoded_content.clone(), Some(20))
        .await
        .unwrap();
    let mut snapshot = original.clone();
    snapshot.content = None;
    snapshot.encoded_content.clear();
    snapshot.retention_state = Some(MessageRetentionState {
        lifecycle: 4,
        content_visibility: 3,
        ..Default::default()
    });
    store.messages.save_one(&snapshot).await.unwrap();
    let actual = store.messages.get("m").await.unwrap().unwrap();
    assert_eq!(actual.retention_state, snapshot.retention_state);
    assert!(actual.encoded_content.is_empty());
    assert!(actual.extensions.is_empty());
    let purged = MessageRetentionState {
        lifecycle: 5,
        content_visibility: 4,
        ..Default::default()
    };
    js_sys::eval("eventStorage.conversationFail = true").unwrap();
    assert!(
        store
            .messages
            .apply_retention_purged_event("m", &purged, 30, Some(30))
            .await
            .is_err()
    );
    js_sys::eval("eventStorage.conversationFail = false").unwrap();
    assert_eq!(
        store
            .messages
            .apply_retention_purged_event("m", &purged, 30, Some(30))
            .await
            .unwrap(),
        OperationApplyResult::IgnoredStale
    );
    store
        .messages
        .update_after_ack("local-m", &original)
        .await
        .unwrap();
    let reopened = build_web_store_provider("core", "a", "u").await.unwrap();
    let actual = reopened.messages.get("m").await.unwrap().unwrap();
    assert_eq!(actual.retention_state, Some(purged));
    assert!(actual.encoded_content.is_empty());
    assert!(actual.extensions.is_empty());
    let conversation = reopened.conversations.get("c").await.unwrap().unwrap();
    assert!(
        conversation
            .last_message_preview
            .as_deref()
            .unwrap_or_default()
            .is_empty()
    );
    assert!(
        conversation
            .last_message
            .as_ref()
            .is_none_or(|preview| preview.text.is_empty())
    );
    let mut stale = conversation.clone();
    stale.last_message_preview = Some("private".into());
    reopened.conversations.save_one(&stale).await.unwrap();
    let reloaded = build_web_store_provider("core", "a", "u").await.unwrap();
    assert!(
        reloaded
            .conversations
            .get("c")
            .await
            .unwrap()
            .unwrap()
            .last_message_preview
            .as_deref()
            .unwrap_or_default()
            .is_empty()
    );
    super::super::host::clear_storage_host();
}

#[wasm_bindgen_test]
async fn scoped_message_partitions_keep_real_plugin_account_identity() {
    use flare_im_core_engine::spi::{PluginCommandScope, PluginConsentScope};
    use flare_im_core_engine::storage::PluginBundleStorageScope;
    for configured in [false, true] {
        super::super::host::clear_storage_host();
        if configured {
            install_regression_host();
        }
        let a = build_web_store_provider("core", "a", "u").await.unwrap();
        let b = build_web_store_provider("core", "b", "u").await.unwrap();
        assert!(
            a.plugin_commands
                .as_ref()
                .unwrap()
                .pending(&PluginCommandScope {
                    tenant_id: "a".into(),
                    user_id: "u".into(),
                    slot: "test".into(),
                })
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            a.plugin_consents
                .as_ref()
                .unwrap()
                .get(
                    &PluginConsentScope {
                        tenant_id: "a".into(),
                        user_id: "u".into(),
                    },
                    "test.plugin",
                    "send"
                )
                .await
                .unwrap()
                .is_none()
        );
        let scope_a = PluginBundleStorageScope {
            tenant_id: "a".into(),
            user_id: "u".into(),
            plugin_id: "test.plugin".into(),
        };
        let scope_b = PluginBundleStorageScope {
            tenant_id: "b".into(),
            user_id: "u".into(),
            plugin_id: "test.plugin".into(),
        };
        let store_a = a.plugin_bundle_storage.as_ref().unwrap();
        let store_b = b.plugin_bundle_storage.as_ref().unwrap();
        store_a
            .set(&scope_a, "key", &serde_json::json!("a"))
            .await
            .unwrap();
        store_b
            .set(&scope_b, "key", &serde_json::json!("b"))
            .await
            .unwrap();
        assert_eq!(
            store_a.get(&scope_a, "key").await.unwrap(),
            Some(serde_json::json!("a"))
        );
        assert_eq!(
            store_b.get(&scope_b, "key").await.unwrap(),
            Some(serde_json::json!("b"))
        );
        store_a.clear_user("a", "u").await.unwrap();
        assert_eq!(
            store_b.get(&scope_b, "key").await.unwrap(),
            Some(serde_json::json!("b"))
        );
        store_b.clear_user("b", "u").await.unwrap();
    }
    super::super::host::clear_storage_host();
}

#[wasm_bindgen_test]
async fn alias_repair_waits_for_storage_and_can_retry_without_changing_hot_identity() {
    install_regression_host();
    let store = build_web_store_provider("core", "a", "u").await.unwrap();
    let mut message = regression_message("alias", 1);
    message.conversation_id = "peer".into();
    message.channel_id = "peer".into();
    message.conversation_type = 1;
    store.messages.save_one(&message).await.unwrap();
    store
        .conversations
        .save_one(&Conversation {
            conversation_id: "canonical".into(),
            channel_id: "peer".into(),
            conversation_type: flare_im_core_engine::model::conversation::ConversationType::Single,
            ..Default::default()
        })
        .await
        .unwrap();
    js_sys::eval("eventStorage.fail = true").unwrap();
    assert!(
        store
            .messages
            .get_by_conversation("canonical", 0, 10)
            .await
            .is_err()
    );
    assert_eq!(
        store
            .messages
            .get("alias")
            .await
            .unwrap()
            .unwrap()
            .conversation_id,
        "peer"
    );
    js_sys::eval("eventStorage.fail = false").unwrap();
    let repaired = store
        .messages
        .get_by_conversation("canonical", 0, 10)
        .await
        .unwrap();
    assert_eq!(repaired.len(), 1);
    assert_eq!(repaired[0].conversation_id, "canonical");
    assert_eq!(repaired[0].encoded_content, message.encoded_content);
    super::super::host::clear_storage_host();
}

#[wasm_bindgen_test]
async fn id_aliases_cannot_cross_messages_after_ack_delete_and_restart() {
    install_regression_host();
    let store = build_web_store_provider("core", "a", "u").await.unwrap();
    let first = regression_message("11111111-1111-4111-8111-111111111111", 1);
    let mut other = regression_message("22222222-2222-4222-8222-222222222222", 1);
    other.client_msg_id = first.server_id.clone();
    other.conversation_id = "other-conversation".into();
    store
        .messages
        .save_batch(&[first.clone(), other.clone()])
        .await
        .unwrap();
    let replacement = flare_im_core_engine::content::ContentBuilder::text("edited first")
        .build()
        .encode();
    store
        .messages
        .apply_edit_event(&first.server_id, replacement, Some(20))
        .await
        .unwrap();
    store
        .messages
        .update_after_ack(&other.client_msg_id, &other)
        .await
        .unwrap();
    js_sys::eval("eventStorage.fail = true").unwrap();
    assert!(store.messages.delete(&first.server_id).await.is_err());
    assert!(
        store
            .messages
            .get(&first.server_id)
            .await
            .unwrap()
            .is_some()
    );
    js_sys::eval("eventStorage.fail = false").unwrap();
    store.messages.delete(&first.server_id).await.unwrap();
    store.messages.delete(&first.server_id).await.unwrap();
    let reopened = build_web_store_provider("core", "a", "u").await.unwrap();
    let actual = reopened
        .messages
        .get(&other.server_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(actual.encoded_content, other.encoded_content);
    assert_eq!(
        reopened
            .messages
            .apply_edit_event(&first.server_id, other.encoded_content.clone(), Some(30))
            .await
            .unwrap(),
        EditApplyResult::NotFound
    );
    super::super::host::clear_storage_host();
}

#[wasm_bindgen_test]
async fn reaction_snapshots_and_cross_type_marks_keep_their_effects_after_restart() {
    install_regression_host();
    let store = build_web_store_provider("core", "a", "u").await.unwrap();
    store
        .messages
        .save_one(&regression_message("ops", 1))
        .await
        .unwrap();
    store
        .messages
        .apply_reaction_event("c", "ops", "u", "👍", 1, Some(10))
        .await
        .unwrap();
    let mut old = store.messages.get("ops").await.unwrap().unwrap();
    old.attributes.remove("lastReactionEventSeq:u:👍");
    old.apply_reaction_change("other", "👍", 1);
    store
        .messages
        .apply_reaction_event("c", "ops", "u", "👍", 2, Some(20))
        .await
        .unwrap();
    store
        .messages
        .apply_mark_event("ops", 2, None, true, Some(10))
        .await
        .unwrap();
    store
        .messages
        .apply_mark_event("ops", 3, Some("green"), true, Some(30))
        .await
        .unwrap();
    assert_eq!(
        store
            .messages
            .apply_mark_event("ops", 2, None, false, Some(20))
            .await
            .unwrap(),
        OperationApplyResult::IgnoredStale
    );
    store.messages.save_one(&old).await.unwrap();
    let reopened = build_web_store_provider("core", "a", "u").await.unwrap();
    assert_eq!(
        reopened
            .messages
            .list_reactions(&["ops".into()])
            .await
            .unwrap()["ops"][0]
            .user_ids,
        vec!["other"]
    );
    assert_eq!(
        reopened
            .messages
            .apply_reaction_event("c", "ops", "u", "👍", 2, Some(20))
            .await
            .unwrap(),
        OperationApplyResult::IgnoredStale
    );
    let actual = reopened.messages.get("ops").await.unwrap().unwrap();
    assert_eq!(
        actual.attributes.get("markType").map(String::as_str),
        Some("3")
    );
    assert_eq!(
        actual.attributes.get("markColor").map(String::as_str),
        Some("green")
    );
    super::super::host::clear_storage_host();
}

#[wasm_bindgen_test]
async fn rejected_snapshot_is_an_error_and_retry_restores_pending() {
    install_regression_host();
    let stores = build_web_store_provider("core", "a", "u").await.unwrap();
    stores
        .pending_send_writer
        .as_ref()
        .unwrap()
        .push(PendingSendVo {
            client_msg_id: "local-m".into(),
            conversation_id: "c".into(),
            message: regression_message("m", 1),
            enqueued_at_ms: 1,
        })
        .await
        .unwrap();
    js_sys::eval("eventStorage.readFail = true").unwrap();
    assert!(build_web_store_provider("core", "a", "u").await.is_err());
    js_sys::eval("eventStorage.readFail = false").unwrap();
    let stores = build_web_store_provider("core", "a", "u").await.unwrap();
    assert_eq!(
        stores
            .pending_send_reader
            .as_ref()
            .unwrap()
            .list()
            .await
            .unwrap()
            .len(),
        1
    );
    super::super::host::clear_storage_host();
}

#[wasm_bindgen_test]
async fn ordered_edits_marks_and_reactions_persist_after_failure_and_restart() {
    use flare_im_core_engine::content::ContentBuilder;
    install_regression_host();
    let stores = build_web_store_provider("core", "a", "u").await.unwrap();
    stores
        .messages
        .save_one(&regression_message("m", 1))
        .await
        .unwrap();
    let newer = ContentBuilder::text("newer").build().encode();
    js_sys::eval("eventStorage.fail = true").unwrap();
    assert!(
        stores
            .messages
            .apply_edit_event("m", newer.clone(), Some(20))
            .await
            .is_err()
    );
    js_sys::eval("eventStorage.fail = false").unwrap();
    assert_eq!(
        stores
            .messages
            .apply_edit_event(
                "m",
                ContentBuilder::text("older").build().encode(),
                Some(10)
            )
            .await
            .unwrap(),
        EditApplyResult::IgnoredStale
    );
    stores
        .messages
        .apply_mark_event("m", 1, Some("red"), true, Some(20))
        .await
        .unwrap();
    stores
        .messages
        .apply_reaction_event("c", "m", "u", "👍", 2, Some(20))
        .await
        .unwrap();
    assert_eq!(
        stores
            .messages
            .apply_reaction_event("c", "m", "u", "👍", 1, Some(10))
            .await
            .unwrap(),
        OperationApplyResult::IgnoredStale
    );
    let stores = build_web_store_provider("core", "a", "u").await.unwrap();
    let m = stores.messages.get("m").await.unwrap().unwrap();
    assert_eq!(m.encoded_content, newer);
    assert_eq!(m.attributes.get("markType").map(String::as_str), Some("1"));
    assert!(m.reactions.is_empty());
    js_sys::eval("eventStorage.fail = true").unwrap();
    assert!(
        stores
            .messages
            .apply_mark_event("m", 1, None, false, Some(30))
            .await
            .is_err()
    );
    js_sys::eval("eventStorage.fail = false").unwrap();
    assert_eq!(
        stores
            .messages
            .apply_mark_event("m", 1, None, false, Some(30))
            .await
            .unwrap(),
        OperationApplyResult::IgnoredStale
    );
    stores
        .messages
        .apply_reaction_event("c", "m", "u", "👍", 1, Some(30))
        .await
        .unwrap();
    let stores = build_web_store_provider("core", "a", "u").await.unwrap();
    let m = stores.messages.get("m").await.unwrap().unwrap();
    assert!(!m.attributes.contains_key("markType"));
    assert_eq!(m.reactions.len(), 1);
    super::super::host::clear_storage_host();
}

#[wasm_bindgen_test]
async fn receipts_write_only_changes_and_retry_without_losing_read_state() {
    install_regression_host();
    let stores = build_web_store_provider("core", "a", "u").await.unwrap();
    let messages = (1..=50)
        .map(|seq| regression_message(&format!("m{seq}"), seq))
        .collect::<Vec<_>>();
    stores.messages.save_batch(&messages).await.unwrap();
    js_sys::eval("eventStorage.writes = 0").unwrap();
    stores
        .messages
        .mark_outgoing_read_upto_seq("c", "u", 1)
        .await
        .unwrap();
    assert_eq!(
        js_sys::eval("eventStorage.writes").unwrap().as_f64(),
        Some(1.0)
    );
    stores
        .messages
        .mark_outgoing_read_upto_seq("c", "u", 1)
        .await
        .unwrap();
    assert_eq!(
        js_sys::eval("eventStorage.writes").unwrap().as_f64(),
        Some(1.0)
    );
    js_sys::eval("eventStorage.fail = true").unwrap();
    assert!(
        stores
            .messages
            .mark_outgoing_read_upto_seq("c", "u", 2)
            .await
            .is_err()
    );
    assert!(!stores.messages.get("m2").await.unwrap().unwrap().is_read);
    js_sys::eval("eventStorage.fail = false").unwrap();
    stores
        .messages
        .mark_outgoing_read_upto_seq("c", "u", 2)
        .await
        .unwrap();
    stores
        .messages
        .reconcile_outgoing_read_by_peer_seq("c", "u", 0)
        .await
        .unwrap();
    assert_eq!(
        js_sys::eval("eventStorage.writes").unwrap().as_f64(),
        Some(2.0)
    );
    let stores = build_web_store_provider("core", "a", "u").await.unwrap();
    assert!(stores.messages.get("m2").await.unwrap().unwrap().is_read);
    assert!(!stores.messages.get("m3").await.unwrap().unwrap().is_read);
    super::super::host::clear_storage_host();
}

#[wasm_bindgen_test]
async fn scoped_retention_and_pending_survive_restart_and_rejected_writes() {
    let host = js_sys::eval(r#"
        globalThis.scopedStorage = { owners: {u: {messages: [], pendingSends: [{client_msg_id: 'legacy'}]}}, fail: false };
        ({
            loadSnapshot: ({userId}) => JSON.stringify(scopedStorage.owners[userId] || {}),
            saveMessage: ({userId, message}) => {
                if (scopedStorage.fail) return Promise.reject('disk full');
                const owner = scopedStorage.owners[userId] ||= {};
                owner.messages = [message]; return Promise.resolve();
            },
            commitOutgoing: () => Promise.reject("unused by this test"),
            savePendingSend: ({userId, entry}) => {
                (scopedStorage.owners[userId] ||= {}).pendingSends = [entry]; return Promise.resolve();
            },
            saveConversation: () => Promise.resolve(), saveCursor: () => Promise.resolve(),
            deleteMessage: () => Promise.resolve(), deleteConversation: () => Promise.resolve(), deletePendingSend: () => Promise.resolve()
        })
    "#).unwrap();
    super::super::host::set_storage_host(&host).unwrap();
    let a = build_web_store_provider("core", "a", "u").await.unwrap();
    assert!(
        a.pending_send_reader
            .as_ref()
            .unwrap()
            .list()
            .await
            .unwrap()
            .is_empty()
    );
    let mut message = IMMessage::new(Default::default());
    message.server_id = "m".into();
    message.client_msg_id = "local".into();
    message.conversation_id = "c".into();
    message.encoded_content = flare_im_core_engine::content::ContentBuilder::text("private")
        .build()
        .encode();
    a.messages.save_one(&message).await.unwrap();
    a.pending_send_writer
        .as_ref()
        .unwrap()
        .push(PendingSendVo {
            client_msg_id: "local".into(),
            conversation_id: "c".into(),
            message,
            enqueued_at_ms: 1,
        })
        .await
        .unwrap();
    let b = build_web_store_provider("core", "b", "u").await.unwrap();
    assert!(b.messages.get("m").await.unwrap().is_none());
    assert!(
        b.pending_send_reader
            .as_ref()
            .unwrap()
            .list()
            .await
            .unwrap()
            .is_empty()
    );
    let mut state = MessageRetentionState::default();
    state.lifecycle = 4;
    state.content_visibility = 2;
    js_sys::eval("scopedStorage.fail = true").unwrap();
    assert!(
        a.messages
            .apply_retention_expired_event("m", &state, 100, Some(20))
            .await
            .is_err()
    );
    js_sys::eval("scopedStorage.fail = false").unwrap();
    assert_eq!(
        a.messages
            .apply_retention_expired_event("m", &state, 100, Some(20))
            .await
            .unwrap(),
        OperationApplyResult::IgnoredStale
    );
    a.messages
        .apply_edit_event("m", regression_message("m", 1).encoded_content, Some(15))
        .await
        .unwrap();
    let a = build_web_store_provider("core", "a", "u").await.unwrap();
    assert!(
        a.messages
            .get("m")
            .await
            .unwrap()
            .unwrap()
            .encoded_content
            .is_empty()
    );
    state.lifecycle = 5;
    state.content_visibility = 4;
    a.messages
        .apply_retention_purged_event("m", &state, 200, Some(30))
        .await
        .unwrap();
    assert_eq!(
        a.messages
            .apply_retention_scheduled_event(
                "m",
                &MessageRetentionPolicy::default(),
                &MessageRetentionState::default(),
                1,
                Some(10)
            )
            .await
            .unwrap(),
        OperationApplyResult::IgnoredStale
    );
    let a = build_web_store_provider("core", "a", "u").await.unwrap();
    assert_eq!(
        a.messages.get("m").await.unwrap().unwrap().retention_state,
        Some(state)
    );
    assert_eq!(
        a.pending_send_reader
            .as_ref()
            .unwrap()
            .list()
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        js_sys::eval("scopedStorage.owners.u.pendingSends.length")
            .unwrap()
            .as_f64(),
        Some(1.0)
    );
    super::super::host::clear_storage_host();
}

#[wasm_bindgen_test]
async fn rejected_host_writes_retry_and_rehydrate_without_advancing_cursors() {
    let host = js_sys::eval(r#"
        globalThis.storageTest = { fail: true, messages: [], pendingSends: [], cursors: {} };
        ({
            loadSnapshot: () => JSON.stringify(globalThis.storageTest),
            saveMessage: ({message}) => {
                if (storageTest.fail) return Promise.reject('disk full');
                storageTest.messages = [message];
                return Promise.resolve();
            },
            commitOutgoing: () => Promise.reject("unused by this test"),
            savePendingSend: ({entry}) => {
                if (storageTest.fail) return Promise.reject('disk full');
                storageTest.pendingSends = [entry];
                return Promise.resolve();
            },
            saveCursor: ({key, value}) => {
                if (storageTest.fail) return Promise.reject('disk full');
                storageTest.cursors[key] = value;
                return Promise.resolve();
            },
            saveConversation: () => Promise.resolve(),
            deleteMessage: () => Promise.resolve(),
            deleteConversation: () => Promise.resolve(),
            deletePendingSend: () => storageTest.fail ? Promise.reject('disk full') : Promise.resolve()
        })
    "#).unwrap();
    super::super::host::set_storage_host(&host).unwrap();
    let cache = in_memory_cache();
    let inner = cache.messages;
    let mut message = IMMessage::new(Default::default());
    message.server_id = "m".into();
    message.client_msg_id = "local".into();
    message.conversation_id = "c".into();
    inner.save_one(&message).await.unwrap();
    let store = PersistingMessageStore::new(
        "u".into(),
        inner,
        cache.conversations,
        Arc::new(tokio::sync::Semaphore::new(1)),
    );
    let pending = PersistingPendingSendStore {
        user_id: "u".into(),
        inner_reader: cache.pending_reader,
        inner_writer: cache.pending_writer,
        writes: Arc::new(tokio::sync::Semaphore::new(1)),
    };
    let cursors = PersistingSyncCursorStore::new("u".into(), cache.cursors);
    let entry = PendingSendVo {
        client_msg_id: "local".into(),
        conversation_id: "c".into(),
        message,
        enqueued_at_ms: 1,
    };
    assert!(store.apply_pin_event("m", true, Some(10)).await.is_err());
    let plugin_state = PluginMessageState {
        version: 2,
        based_on_version: None,
        values: Default::default(),
    };
    assert!(
        store
            .apply_plugin_message_state("m", &plugin_state)
            .await
            .is_err()
    );
    assert!(pending.push(entry.clone()).await.is_err());
    assert!(pending.list().await.unwrap().is_empty());
    assert!(cursors.save_raw("event", "10").await.is_err());
    assert!(cursors.get_raw("event").await.unwrap().is_none());
    js_sys::eval("storageTest.fail = false").unwrap();
    // The hot store remembers version 10; the retry must still persist it.
    assert_eq!(
        store.apply_pin_event("m", false, Some(9)).await.unwrap(),
        OperationApplyResult::IgnoredStale
    );
    assert_eq!(
        store
            .apply_plugin_message_state("m", &plugin_state)
            .await
            .unwrap(),
        OperationApplyResult::Applied
    );
    pending.push(entry).await.unwrap();
    cursors.save_raw("event", "10").await.unwrap();
    let snapshot = load_snapshot("u").await.unwrap();
    assert_eq!(snapshot.messages.len(), 1);
    assert_eq!(snapshot.pending_sends.len(), 1);
    assert_eq!(
        snapshot.cursors.get("event").map(String::as_str),
        Some("10")
    );
    js_sys::eval("storageTest.fail = true").unwrap();
    assert!(pending.pop("local").await.is_err());
    assert_eq!(pending.list().await.unwrap().len(), 1);
    super::super::host::clear_storage_host();
}

#[wasm_bindgen_test]
async fn cancelled_caller_keeps_write_ownership_until_host_completion() {
    let writes = Arc::new(tokio::sync::Semaphore::new(1));
    let ownership = reserve_write(&writes).await.unwrap();
    let (finish, wait) = tokio::sync::oneshot::channel::<()>();
    let (done, completed) = tokio::sync::oneshot::channel();
    let future = await_storage_write(
        async move {
            wait.await.unwrap();
            done.send(()).unwrap();
            Ok(())
        },
        Some(ownership),
    );
    drop(future);
    assert!(writes.clone().try_acquire_owned().is_err());
    finish.send(()).unwrap();
    completed.await.unwrap();
    assert!(writes.try_acquire_owned().is_ok());
}
