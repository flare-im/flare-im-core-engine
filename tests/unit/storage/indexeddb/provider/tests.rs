use super::*;
use flare_im_core_engine::model::MessageStatus;
use flare_im_core_engine::model::conversation::ConversationType;
use wasm_bindgen_test::wasm_bindgen_test;

#[path = "pending_uploads.rs"]
mod pending_uploads;

fn install_regression_host(storage: &StorageHost) -> wasm_bindgen::JsValue {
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
    storage.set(&host).unwrap();
    host
}

fn regression_message(id: &str, seq: u64) -> IMMessage {
    let mut message = IMMessage::default();
    message.server_id = id.into();
    message.client_msg_id = format!("local-{id}");
    message.conversation_id = "c".into();
    message.sender_id = "u".into();
    message.conversation_seq = seq;
    message.status = MessageStatus::Sent;
    message.encoded_content = flare_im_core_engine::content::ContentBuilder::text("original")
        .build()
        .encode();
    message
}

#[wasm_bindgen_test]
async fn large_durable_pages_are_returned_in_full_and_evicted_rows_reload() {
    let storage = Arc::new(StorageHost::default());
    let host = install_regression_host(&storage);
    js_sys::eval("eventStorage.messageReads = 0").unwrap();
    let read = js_sys::eval(r#"((query) => {
        eventStorage.messageReads++;
        const messages = eventStorage.messages;
        return JSON.stringify(query.kind === 'ids'
            ? messages.filter(row => query.ids.includes(row.serverId) || query.ids.includes(row.clientMsgId))
            : messages.filter(row => row.conversationId === query.conversationId));
    })"#).unwrap();
    let save = js_sys::eval(
        r#"(({messages}) => {
        eventStorage.messages.push(...messages);
        return Promise.resolve();
    })"#,
    )
    .unwrap();
    js_sys::Reflect::set(&host, &"readMessages".into(), &read).unwrap();
    js_sys::Reflect::set(&host, &"saveMessages".into(), &save).unwrap();
    storage.set(&host).unwrap();

    let store = build_web_store_provider(storage, "core", "a", "u")
        .await
        .unwrap();
    let count = PERSISTED_MESSAGE_CACHE_LIMIT as u32 + 5;
    let rows: Vec<_> = (1..=count)
        .map(|seq| regression_message(&format!("s{seq}"), seq.into()))
        .collect();
    store.messages.save_batch(&rows).await.unwrap();
    let reads = || {
        js_sys::eval("eventStorage.messageReads")
            .unwrap()
            .as_f64()
            .unwrap()
    };
    let before = reads();
    assert_eq!(
        store
            .messages
            .get("s1")
            .await
            .unwrap()
            .unwrap()
            .conversation_seq,
        1
    );
    assert_eq!(reads(), before + 1.0);
    assert_eq!(
        store
            .messages
            .get("s1")
            .await
            .unwrap()
            .unwrap()
            .conversation_seq,
        1
    );
    assert_eq!(reads(), before + 1.0);
    let window = store
        .messages
        .get_by_conversation("c", 0, count)
        .await
        .unwrap();
    assert_eq!(window.len(), count as usize);
}

#[wasm_bindgen_test]
async fn message_batch_uses_one_host_write_and_restores_all_rows() {
    let storage = Arc::new(StorageHost::default());
    let host = install_regression_host(&storage);
    let batch_write = js_sys::eval(
        r#"(({messages}) => {
            eventStorage.writes++;
            eventStorage.messages.push(...messages);
            return Promise.resolve();
        })"#,
    )
    .unwrap();
    js_sys::Reflect::set(&host, &"saveMessages".into(), &batch_write).unwrap();
    storage.set(&host).unwrap();

    let store = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    let reopened = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
    assert!(reopened.messages.get("first").await.unwrap().is_some());
    assert!(reopened.messages.get("second").await.unwrap().is_some());
}

#[wasm_bindgen_test]
async fn lazy_boot_reads_only_metadata_and_fetches_windows_and_unloaded_edits() {
    let storage = Arc::new(StorageHost::default());
    let host = install_regression_host(&storage);
    let seeded = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    storage.set(&host).unwrap();

    let store = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
async fn scoped_search_pages_history_without_warming_the_timeline_cache() {
    use flare_im_core_engine::model::MessageSearchQuery;
    use flare_im_core_engine::storage::StoredMessage;

    let storage = Arc::new(StorageHost::default());
    let host = install_regression_host(&storage);
    let mut conversation = Conversation::from_conversation_id("c".into());
    conversation.visible_after_seq = 1;
    let mut other = Conversation::from_conversation_id("other".into());
    other.visible_after_seq = 2;
    let mut rows = (1..=520)
        .map(|seq| regression_message(&format!("row-{seq}"), seq))
        .collect::<Vec<_>>();
    // Creation time is independent of sequence. The best visible match is on the last page.
    rows[0].created_at = 9_000;
    rows[1].created_at = 8_000;
    rows[519].created_at = 7_000;
    let mut tied = regression_message("sequence-tie", 265);
    tied.created_at = 7_500;
    rows.push(tied);
    let mut pending = regression_message("pending", 0);
    pending.created_at = 7_250;
    rows.push(pending);
    let mut cleared = regression_message("cleared-other", 2);
    cleared.conversation_id = "other".into();
    cleared.created_at = 10_000;
    rows.push(cleared);

    let messages = rows
        .into_iter()
        .map(StoredMessage::from)
        .collect::<Vec<_>>();
    let seed = js_sys::Function::from(js_sys::eval(r#"((host, snapshot) => {
        const { messages, conversations } = JSON.parse(snapshot);
        globalThis.searchReads = [];
        globalThis.invalidSearchTail = false;
        globalThis.repeatedSearchCursor = false;
        host.loadSnapshot = ({ metadataOnly }) => {
            if (!metadataOnly) throw Error('search fixture must be read on demand');
            return JSON.stringify({ conversations });
        };
        host.readMessages = (query) => {
            searchReads.push(query);
            if (query.kind === 'search') {
                const rows = invalidSearchTail ? [...messages, null] : messages;
                const offset = Number(query.afterKey ?? 0);
                const end = offset + query.limit;
                return JSON.stringify({
                    messages: rows.slice(offset, end),
                    nextCursor: repeatedSearchCursor && offset > 0 ? query.afterKey
                        : end < rows.length ? String(end) : undefined,
                });
            }
            if (query.kind === 'ids') return JSON.stringify(messages.filter(row => query.ids.includes(row.serverId)));
            const confirmed = messages.filter(row => row.conversationId === query.conversationId
                && row.conversationSeq > 0
                && (query.beforeSeq === undefined || row.conversationSeq < query.beforeSeq));
            confirmed.sort((left, right) => right.conversationSeq - left.conversationSeq);
            const cutoff = confirmed[query.limit - 1]?.conversationSeq ?? 0;
            const page = confirmed.filter(row => row.conversationSeq >= cutoff);
            if (query.beforeSeq === undefined) page.push(...messages.filter(row => !row.conversationSeq));
            return JSON.stringify(page);
        };
    })"#).unwrap());
    let snapshot = serde_json::to_string(&serde_json::json!({
        "messages": messages, "conversations": [conversation, other],
    }))
    .unwrap();
    seed.call2(&wasm_bindgen::JsValue::NULL, &host, &snapshot.into())
        .unwrap();
    storage.set(&host).unwrap();
    let store = build_web_store_provider(storage, "core", "a", "u")
        .await
        .unwrap();

    let query = MessageSearchQuery::in_conversation("c", "original", 3);
    let scoped = store.messages.search_by_query(&query).await.unwrap();
    let ids = |rows: Vec<IMMessage>| {
        rows.into_iter()
            .map(|row| row.server_id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(scoped), ["row-2", "sequence-tie", "pending"]);
    assert_eq!(
        js_sys::eval(
            "searchReads.map(r => [r.kind, r.beforeSeq ?? 0, r.limit].join(':')).join(',')"
        )
        .unwrap()
        .as_string()
        .unwrap(),
        "timeline:0:256,timeline:265:256,timeline:9:256"
    );
    assert!(store.messages.get("row-2").await.unwrap().is_some());
    assert_eq!(
        js_sys::eval("searchReads.at(-1).kind")
            .unwrap()
            .as_string()
            .as_deref(),
        Some("ids")
    );
    let global = store
        .messages
        .search_by_query(&MessageSearchQuery::text("original", 3))
        .await
        .unwrap();
    assert_eq!(ids(global), ["row-2", "sequence-tie", "pending"]);
    assert_eq!(
        js_sys::eval("searchReads.filter(r => r.kind === 'search').map(r => [r.afterKey ?? 0, r.limit].join(':')).join(',')")
            .unwrap()
            .as_string()
            .as_deref(),
        Some("0:256,256:256,512:256")
    );
    js_sys::eval("globalThis.invalidSearchTail = true").unwrap();
    let error = store
        .messages
        .search_by_query(&MessageSearchQuery::text("original", 3))
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("decode stored message rows failed")
    );
    js_sys::eval("globalThis.invalidSearchTail = false; globalThis.repeatedSearchCursor = true")
        .unwrap();
    let error = store
        .messages
        .search_by_query(&MessageSearchQuery::text("original", 3))
        .await
        .unwrap_err();
    assert_eq!(
        error.code(),
        Some(flare_im_core_engine::ErrorCode::DatabaseError)
    );
    assert!(store.messages.get("sequence-tie").await.unwrap().is_some());
    assert_eq!(
        js_sys::eval("searchReads.at(-1).kind")
            .unwrap()
            .as_string()
            .as_deref(),
        Some("ids")
    );
}

#[wasm_bindgen_test]
async fn authoritative_reaction_removal_and_ambiguous_aliases_survive_restart() {
    let storage = Arc::new(StorageHost::default());
    install_regression_host(&storage);
    let store = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
        .save_one(&IMMessage::try_from(snapshot).unwrap())
        .await
        .unwrap();
    let mut other = regression_message("other", 2);
    other.client_msg_id = original.client_msg_id.clone();
    other.conversation_id = "other".into();
    store.messages.save_one(&other).await.unwrap();
    drop(store);
    let store = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    let storage = Arc::new(StorageHost::default());
    install_regression_host(&storage);
    let store = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    let latest = IMMessage::try_from(wire).unwrap();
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
    let reopened = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
    assert!(reopened.messages.get("local").await.unwrap().is_some());
    let actual = reopened.messages.get("edit").await.unwrap().unwrap();
    assert_eq!(actual.encoded_content, latest.encoded_content);
    assert_eq!(actual.attributes["lastEditEventSeq"], "20");
    assert_eq!(actual.reactions[0].count, 1);
    storage.clear();
}

#[wasm_bindgen_test]
async fn terminal_snapshots_clear_all_copies_and_retry_conversation_persistence() {
    let storage = Arc::new(StorageHost::default());
    install_regression_host(&storage);
    let store = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    let reopened = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    let reloaded = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    storage.clear();
}

#[wasm_bindgen_test]
async fn scoped_message_partitions_keep_real_plugin_account_identity() {
    let storage = Arc::new(StorageHost::default());
    use flare_im_core_engine::spi::{PluginCommandScope, PluginConsentScope};
    use flare_im_core_engine::storage::PluginBundleStorageScope;
    for configured in [false, true] {
        storage.clear();
        if configured {
            install_regression_host(&storage);
        }
        let a = build_web_store_provider(storage.clone(), "core", "a", "u")
            .await
            .unwrap();
        let b = build_web_store_provider(storage.clone(), "core", "b", "u")
            .await
            .unwrap();
        assert!(
            a.plugin_commands
                .as_ref()
                .unwrap()
                .pending(&PluginCommandScope {
                    app_id: "a".into(),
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
                        app_id: "a".into(),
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
            app_id: "a".into(),
            user_id: "u".into(),
            plugin_id: "test.plugin".into(),
        };
        let scope_b = PluginBundleStorageScope {
            app_id: "b".into(),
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
    storage.clear();
}

#[wasm_bindgen_test]
async fn identity_write_retries_alias_migration_without_making_reads_write() {
    let storage = Arc::new(StorageHost::default());
    install_regression_host(&storage);
    let store = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
    let mut message = regression_message("alias", 1);
    message.conversation_id = "peer".into();
    message.channel_id = "peer".into();
    message.conversation_type = ConversationType::Single;
    store.messages.save_one(&message).await.unwrap();
    let canonical = Conversation {
        conversation_id: "canonical".into(),
        channel_id: "peer".into(),
        conversation_type: flare_im_core_engine::model::conversation::ConversationType::Single,
        ..Default::default()
    };
    js_sys::eval("eventStorage.fail = true").unwrap();
    assert!(store.conversations.save_one(&canonical).await.is_err());
    assert!(
        store
            .messages
            .get_by_conversation("canonical", 0, 10)
            .await
            .unwrap()
            .is_empty()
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
    store.conversations.save_one(&canonical).await.unwrap();
    js_sys::eval("eventStorage.fail = true").unwrap();
    let repaired = store
        .messages
        .get_by_conversation("canonical", 0, 10)
        .await
        .unwrap();
    assert_eq!(repaired.len(), 1);
    assert_eq!(repaired[0].conversation_id, "canonical");
    assert_eq!(repaired[0].encoded_content, message.encoded_content);
    storage.clear();
}

#[wasm_bindgen_test]
async fn on_demand_account_open_migrates_legacy_rows_once() {
    use flare_im_core_engine::model::conversation::ConversationType;
    use flare_im_core_engine::storage::StoredMessage;

    let storage = Arc::new(StorageHost::default());
    let host = install_regression_host(&storage);
    let mut legacy = regression_message("legacy", 4);
    legacy.conversation_id = "peer".to_owned();
    let canonical = Conversation {
        conversation_id: "canonical".to_owned(),
        channel_id: "peer".to_owned(),
        conversation_type: ConversationType::Single,
        ..Default::default()
    };
    let seed = js_sys::Function::from(js_sys::eval(r#"((host, snapshot) => {
        Object.assign(eventStorage, JSON.parse(snapshot));
        globalThis.migrationReads = [];
        host.loadSnapshot = ({metadataOnly}) => {
            if (!metadataOnly) throw Error('expected metadata-only startup');
            return JSON.stringify({conversations: eventStorage.conversations, cursors: eventStorage.cursors});
        };
        host.readMessages = ({kind, conversationId, limit}) => {
            if (kind !== 'timeline') throw Error('expected an indexed conversation lookup');
            migrationReads.push(conversationId);
            const rows = eventStorage.messages.filter(row => row.conversationId === conversationId);
            return JSON.stringify(rows.slice(0, limit ?? rows.length));
        };
    })"#).unwrap());
    let snapshot = serde_json::to_string(&serde_json::json!({
        "messages": [StoredMessage::from(legacy)], "conversations": [canonical],
    }))
    .unwrap();
    seed.call2(&wasm_bindgen::JsValue::NULL, &host, &snapshot.into())
        .unwrap();
    storage.set(&host).unwrap();

    let first = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
    assert_eq!(
        js_sys::eval("migrationReads.join(',')")
            .unwrap()
            .as_string()
            .as_deref(),
        Some("peer,peer")
    );
    assert_eq!(
        js_sys::eval("eventStorage.messages[0].conversationId")
            .unwrap()
            .as_string()
            .as_deref(),
        Some("canonical")
    );
    drop(first);
    js_sys::eval("eventStorage.fail = true; migrationReads.length = 0").unwrap();
    let reopened = build_web_store_provider(storage, "core", "a", "u")
        .await
        .unwrap();
    assert_eq!(
        js_sys::eval("migrationReads.length").unwrap().as_f64(),
        Some(0.0)
    );
    let rows = reopened
        .messages
        .get_by_conversation("canonical", 0, 10)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].server_id, "legacy");
    assert_eq!(
        js_sys::eval("eventStorage.writes").unwrap().as_f64(),
        Some(1.0)
    );
}

#[wasm_bindgen_test]
async fn id_aliases_cannot_cross_messages_after_ack_delete_and_restart() {
    let storage = Arc::new(StorageHost::default());
    install_regression_host(&storage);
    let store = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    let reopened = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    storage.clear();
}

#[wasm_bindgen_test]
async fn reaction_snapshots_and_cross_type_marks_keep_their_effects_after_restart() {
    let storage = Arc::new(StorageHost::default());
    install_regression_host(&storage);
    let store = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    let reopened = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    storage.clear();
}

#[wasm_bindgen_test]
async fn rejected_snapshot_is_an_error_and_retry_restores_pending() {
    let storage = Arc::new(StorageHost::default());
    install_regression_host(&storage);
    let stores = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    assert!(
        build_web_store_provider(storage.clone(), "core", "a", "u")
            .await
            .is_err()
    );
    js_sys::eval("eventStorage.readFail = false").unwrap();
    let stores = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    storage.clear();
}

#[wasm_bindgen_test]
async fn ordered_edits_marks_and_reactions_persist_after_failure_and_restart() {
    let storage = Arc::new(StorageHost::default());
    use flare_im_core_engine::content::ContentBuilder;
    install_regression_host(&storage);
    let stores = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    let stores = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    let stores = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
    let m = stores.messages.get("m").await.unwrap().unwrap();
    assert!(!m.attributes.contains_key("markType"));
    assert_eq!(m.reactions.len(), 1);
    storage.clear();
}

#[wasm_bindgen_test]
async fn receipts_write_only_changes_and_retry_without_losing_read_state() {
    let storage = Arc::new(StorageHost::default());
    install_regression_host(&storage);
    let stores = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    let stores = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
    assert!(stores.messages.get("m2").await.unwrap().unwrap().is_read);
    assert!(!stores.messages.get("m3").await.unwrap().unwrap().is_read);
    storage.clear();
}

#[wasm_bindgen_test]
async fn scoped_retention_and_pending_survive_restart_and_rejected_writes() {
    let storage = Arc::new(StorageHost::default());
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
    storage.set(&host).unwrap();
    let a = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
    assert!(
        a.pending_send_reader
            .as_ref()
            .unwrap()
            .list()
            .await
            .unwrap()
            .is_empty()
    );
    let mut message = IMMessage::default();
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
    let b = build_web_store_provider(storage.clone(), "core", "b", "u")
        .await
        .unwrap();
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
    let a = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    let a = build_web_store_provider(storage.clone(), "core", "a", "u")
        .await
        .unwrap();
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
    storage.clear();
}

#[wasm_bindgen_test]
async fn rejected_host_writes_retry_and_rehydrate_without_advancing_cursors() {
    let storage = Arc::new(StorageHost::default());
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
    storage.set(&host).unwrap();
    let cache = in_memory_cache();
    let inner = cache.messages;
    let mut message = IMMessage::default();
    message.server_id = "m".into();
    message.client_msg_id = "local".into();
    message.conversation_id = "c".into();
    inner.save_one(&message).await.unwrap();
    let account = StorageAccount::new(storage.clone(), "u".into());
    let store = PersistingMessageStore::new(
        account.clone(),
        inner,
        cache.conversations,
        Arc::new(tokio::sync::Semaphore::new(1)),
    );
    let pending = PersistingPendingSendStore {
        account: account.clone(),
        inner_reader: cache.pending_reader,
        inner_writer: cache.pending_writer,
        writes: Arc::new(tokio::sync::Semaphore::new(1)),
    };
    let cursors = PersistingSyncCursorStore::new(account.clone(), cache.cursors);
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
    let snapshot = load_snapshot(&account).await.unwrap();
    assert_eq!(snapshot.messages.len(), 1);
    assert_eq!(snapshot.pending_sends.len(), 1);
    assert_eq!(
        snapshot.cursors.get("event").map(String::as_str),
        Some("10")
    );
    js_sys::eval("storageTest.fail = true").unwrap();
    assert!(pending.pop("local").await.is_err());
    assert_eq!(pending.list().await.unwrap().len(), 1);
    storage.clear();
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

#[wasm_bindgen_test]
async fn deleting_a_conversation_with_coverage_releases_storage() {
    let storage = Arc::new(StorageHost::default());
    install_regression_host(&storage);
    let store = build_web_store_provider(storage, "core", "a", "u")
        .await
        .unwrap();
    store
        .conversations
        .save_one(&Conversation {
            conversation_id: "c".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let range = flare_im_core_engine::storage::SeqRange::new(1, 10).unwrap();
    store.timeline_coverage.add("c", range).await.unwrap();

    // The delete clears coverage through the cursor store; it must not wait on its own write permit.
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let (conversations, finished) = (store.conversations.clone(), done.clone());
    wasm_bindgen_futures::spawn_local(async move {
        conversations.delete("c").await.unwrap();
        finished.set(true);
    });
    let tick = js_sys::eval("new Promise((resolve) => setTimeout(resolve, 500))").unwrap();
    wasm_bindgen_futures::JsFuture::from(js_sys::Promise::from(tick))
        .await
        .unwrap();
    assert!(done.get(), "conversation delete never finished");
    assert!(
        store
            .timeline_coverage
            .coverage("c")
            .await
            .unwrap()
            .ranges()
            .is_empty()
    );
    assert!(store.conversations.list().await.unwrap().is_empty());
}
