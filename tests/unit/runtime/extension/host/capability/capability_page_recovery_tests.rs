use super::{CoreSdkError, Result, page_tests::Fixture};
use crate::extension::capability::port::{PluginCommand, PluginCommandScope, PluginCommandStore};
use crate::infrastructure::persistence::sqlite::{SqlitePluginCommandRepo, init_schema};
use serde_json::{Value, json};
use std::sync::Arc;

#[tokio::test]
async fn stale_recovery_page_cannot_retry_or_acknowledge_a_replacement_command() {
    const PAGE: &str = "example.poll.recovery";
    const SLOT: &str = "example.poll.workflow";
    const OP: &str = "example.poll.hide";
    let mut f = Fixture::new().await;
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    init_schema(&pool).await.unwrap();
    let store = Arc::new(SqlitePluginCommandRepo::new(pool));
    f.api = f.api.clone().with_plugin_command_store(Some(store.clone()));
    f.catalog.lock().unwrap()["plugins"][0]["extensions"]["contributions"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "kind":"page","id":PAGE,"schemaVersion":1,"requiredPermissions":[],
            "source":{"operation":"example.poll.demo","commandSlot":SLOT},
            "schema":{"title":"Recovery","actions":[
                {"id":"retry","label":"Retry original","target":{"kind":"operation","operation":OP},
                 "command":{"slot":SLOT,"mode":"retry"}},
                {"id":"ack","label":"Acknowledge result","target":{"kind":"operation","operation":OP},
                 "command":{"slot":SLOT,"mode":"acknowledge"}}
            ]}
        }));

    let scope = PluginCommandScope {
        app_id: "201".into(),
        user_id: "u1".into(),
        slot: SLOT.into(),
    };
    let command = |id, item| {
        serde_json::from_value::<PluginCommand>(json!({
            "commandId":id,"capabilityId":OP,"payload":{"commandId":id,"item":item}
        }))
        .unwrap()
    };
    let old = command("old-command", "first");
    let replacement = command("new-command", "second");
    let open = || {
        f.api
            .plugin_page(json!({"pluginId":"example.poll","page":PAGE,"platform":"web"}))
    };
    let click = |action, data: Value| {
        f.api.invoke_plugin_action(json!({
            "page":{"pluginId":"example.poll","page":PAGE},"platform":"web",
            "actionId":action,"userGesture":true,"data":data
        }))
    };
    let done = json!({"requestId":"known","success":true,"pluginId":"example.poll",
        "capabilityId":OP,"data":{},"error":null});

    store.prepare(&scope, &old).await.unwrap();
    let window_a = open().await.unwrap();
    assert_eq!(window_a["data"]["journal"]["commandId"], "old-command");
    assert_eq!(window_a["data"]["journal"]["known"], false);

    store.complete(&scope, &old, done).await.unwrap();
    let window_b = open().await.unwrap();
    assert!(click("ack", window_b["data"].clone()).await.unwrap()["response"]["success"] == true);
    store.prepare(&scope, &replacement).await.unwrap();

    let assert_changed = |result: Result<Value>| {
        let error = result.expect_err("a stale action must leave the replacement alone");
        assert!(
            matches!(error, CoreSdkError::Localized { ref reason, .. }
            if reason == "sdk.plugin_command.command_changed"),
            "{error:?}"
        );
    };
    assert_changed(click("retry", window_a["data"].clone()).await);
    assert!(f.calls_to(OP).is_empty());
    assert!(
        store
            .pending(&scope)
            .await
            .unwrap()
            .unwrap()
            .response
            .is_none()
    );

    let current = open().await.unwrap();
    assert_eq!(current["data"]["journal"]["commandId"], "new-command");
    let mut missing = current["data"].clone();
    missing.as_object_mut().unwrap().remove("journal");
    assert_changed(click("retry", missing).await);
    assert_eq!(
        click("retry", current["data"].clone()).await.unwrap()["response"]["success"],
        true
    );
    assert_eq!(f.calls_to(OP)[0]["payload"], replacement.payload);

    assert_changed(click("ack", window_a["data"].clone()).await);
    assert_eq!(
        store.pending(&scope).await.unwrap().unwrap().command,
        replacement
    );
    assert_eq!(
        click("ack", current["data"].clone()).await.unwrap()["response"]["success"],
        true
    );
    assert!(store.pending(&scope).await.unwrap().is_none());
}
