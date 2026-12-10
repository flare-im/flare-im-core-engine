use super::*;

const PAGE: &str = "example.poll.board";

fn declare(f: &Fixture) {
    let mut catalog = f.catalog.lock().unwrap();
    let schema = &mut catalog["plugins"][0]["extensions"]["contributions"][0]["schema"];
    schema["actions"].as_array_mut().unwrap().push(json!({
        "id": "sealed", "label": "Confirm",
        "input": {"label": "/value"},
        "target": {"kind": "operation", "operation": SEALED}
    }));
}

fn press(
    f: &Fixture,
    gesture: bool,
) -> crate::runtime::extension::host::capability::PluginCallFuture<'_> {
    f.api.invoke_plugin_action(json!({
        "page":{"pluginId":PLUGIN, "page":PAGE}, "actionId":"sealed",
        "platform":"web", "locale":"en", "userGesture":gesture, "data":{"value":"one"}
    }))
}

#[tokio::test]
async fn declared_sealed_checks_host_support_connectivity_gesture_and_bound_input_before_prompting()
{
    let (f, bus) = prepared(&[], false, true).await;
    declare(&f);
    let mut events = bus.subscribe();
    assert_eq!(
        press(&f, true).await.unwrap(),
        json!({"kind":"unavailable"})
    );
    assert!(events.try_recv().is_err());
    assert!(f.calls_to(SEALED).is_empty());

    let (f, bus) = prepared(&["password"], false, false).await;
    declare(&f);
    let mut events = bus.subscribe();
    assert_eq!(
        press(&f, false).await.unwrap_err().reason(),
        "sdk.plugin.ui_action_unavailable"
    );
    assert_eq!(
        press(&f, true).await.unwrap_err().reason(),
        "sdk.plugin.offline"
    );
    f.errors.lock().unwrap().insert(
        flare_im_plugin_sdk_protocol::ui::UI_CATALOG_OPERATION.to_owned(),
        (503, String::new()),
    );
    assert_eq!(
        press(&f, true).await.unwrap_err().reason(),
        "sdk.plugin.offline"
    );
    assert!(events.try_recv().is_err());
    assert!(f.calls_to(SEALED).is_empty());

    let (f, bus) = prepared(&["password"], false, true).await;
    declare(&f);
    let mut events = bus.subscribe();
    f.catalog.lock().unwrap()["plugins"][0]["extensions"]["contributions"][0]["schema"]["actions"]
        [2]["input"] = json!({"secretValue":"/value"});
    assert_eq!(
        press(&f, true).await.unwrap_err().code(),
        Some(crate::ErrorCode::InvalidParameter)
    );
    assert!(events.try_recv().is_err());
    assert!(f.calls_to(SEALED).is_empty());
}

#[tokio::test]
async fn declared_sealed_cancel_and_unknown_outcome_never_retry() {
    let (f, bus) = prepared(&["password"], false, true).await;
    declare(&f);
    let mut events = bus.subscribe();
    let (result, ()) = tokio::join!(press(&f, true), async {
        let (id, prompt) = next_host_request(&mut events, "collectSealed").await;
        assert_eq!(
            prompt,
            json!({"pluginId":PLUGIN, "kind":"password", "prompt":"Localized prompt"})
        );
        complete(&f, id, json!({"cancelled":true})).await;
    });
    assert_eq!(result.unwrap(), json!({"kind":"cancelled"}));
    assert!(f.calls_to(SEALED).is_empty());

    f.errors
        .lock()
        .unwrap()
        .insert(SEALED.into(), (0, String::new()));
    let (result, ()) = tokio::join!(press(&f, true), async {
        let (id, _) = next_host_request(&mut events, "collectSealed").await;
        complete(&f, id, json!({"secret":"synthetic-opaque-value"})).await;
    });
    let result = result.unwrap();
    let calls = f.calls_to(SEALED);
    assert_eq!(calls.len(), 1);
    assert!(uuid::Uuid::parse_str(result["commandId"].as_str().unwrap()).is_ok());
    assert_eq!(
        result,
        json!({
            "kind":"outcome_unknown", "commandId":calls[0]["payload"]["commandId"]
        })
    );
    assert!(events.try_recv().is_err());
}

#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn declared_sealed_dispatches_once_and_leaves_the_sqlite_journal_and_storage_empty() {
    use crate::infrastructure::persistence::sqlite::{
        SqlitePluginBundleStorageRepo, SqlitePluginCommandRepo, init_schema,
    };
    let (mut f, bus) = prepared(&["password"], false, true).await;
    declare(&f);
    let mut events = bus.subscribe();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    init_schema(&pool).await.unwrap();
    f.api.plugin_commands = Some(Arc::new(SqlitePluginCommandRepo::new(pool.clone())));
    f.api.plugin_bundle_storage = Arc::new(SqlitePluginBundleStorageRepo::new(pool.clone()));
    f.answer(SEALED, vec![json!({"done":true})]);

    let (result, ()) = tokio::join!(press(&f, true), async {
        let (id, _) = next_host_request(&mut events, "collectSealed").await;
        complete(&f, id, json!({"secret":"synthetic-opaque-value"})).await;
    });
    let result = result.unwrap();
    assert_eq!(result["kind"], "operation");
    assert_eq!(result["response"]["data"], json!({"done":true}));
    assert!(!result.to_string().contains("synthetic-opaque-value"));
    let calls = f.calls_to(SEALED);
    assert_eq!(calls.len(), 1);
    let payload = &calls[0]["payload"];
    assert_eq!(payload["label"], "one");
    assert!(payload["secretValue"] == "synthetic-opaque-value");
    assert!(uuid::Uuid::parse_str(payload["commandId"].as_str().unwrap()).is_ok());
    for query in [
        "SELECT count(*) FROM plugin_commands_v1",
        "SELECT count(*) FROM plugin_bundle_storage",
    ] {
        let count = sqlx::query_scalar::<_, i64>(query)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 0);
    }
}
