use std::collections::{BTreeSet, HashMap};

use serde_json::json;

use super::*;
use crate::infrastructure::transport::http::{HttpClient, http_client::HttpRequestContext};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
struct Profiles;

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[async_trait::async_trait]
impl crate::domain::UserReader for Profiles {
    async fn get(&self, id: &str) -> Result<Option<crate::domain::UserProfile>> {
        let mut profile =
            crate::domain::UserProfile::new(id).with_nickname(format!("{id} profile"));
        profile.alias = "Private remark".into();
        Ok(Some(profile))
    }
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
async fn roster_with_partial_cache(api: CapabilityApi) -> CapabilityApi {
    use crate::domain::ConversationParticipantStore as _;
    use crate::infrastructure::persistence::sqlite::{
        SqliteConversationParticipantRepo, init_schema,
    };
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    init_schema(&pool).await.unwrap();
    let members = Arc::new(SqliteConversationParticipantRepo::new(pool));
    members
        .save_page(
            "group",
            &[crate::domain::ConversationParticipant {
                user_id: "local".into(),
                nickname: "Local member".into(),
                ..Default::default()
            }],
            1,
            false,
        )
        .await
        .unwrap();
    api.with_bundle_people(Arc::new(Profiles), Some(members))
}

#[tokio::test]
async fn roster_fallback_follows_pages_and_returns_only_requested_members() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for (cursor, next, member) in [
            (
                "",
                "next",
                json!({"user_id":"unrequested","attributes":{"nickname":"Ignored"}}),
            ),
            (
                "next",
                "",
                json!({"user_id":"member","attributes":{"nickname":"Member","remark":"Private"}}),
            ),
        ] {
            let (socket, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(socket);
            let mut start = String::new();
            reader.read_line(&mut start).await.unwrap();
            let target = start.split_ascii_whitespace().nth(1).unwrap();
            assert!(target.starts_with("/api/v1/conversations/participants?"));
            assert!(target.contains("conversation_id=group"));
            assert!(
                target
                    .split(['?', '&'])
                    .any(|part| part == format!("cursor={cursor}"))
            );
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                if line.trim().is_empty() {
                    break;
                }
            }
            // As the gateway writes it: the last page has no next_cursor or has_more.
            let mut data = json!({"conversation_id":"group", "participants":[member]});
            if !next.is_empty() {
                data["next_cursor"] = json!(next);
                data["has_more"] = json!(true);
            }
            let body = json!({"code":0, "data": data});
            let body = body.to_string();
            let mut socket = reader.into_inner();
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        }
    });
    let api = CapabilityApi::new(
        "http://127.0.0.1:1",
        Arc::new(tokio::sync::RwLock::new("viewer".into())),
        "201",
        Arc::new(HttpRequestContext::new()),
    )
    .with_http_transport(HttpClient::new(base));
    let context = SessionContext {
        app_id: "201".into(),
        viewer: "viewer".into(),
        plugin_id: "example.schedule".into(),
        plugin_version: "0.1.0".into(),
        contribution_id: "example.schedule.compose".into(),
        route: "/compose".into(),
        bundle_id: "user-ui".into(),
        sha256: "digest".into(),
        conversation_id: Some("group".into()),
        message_id: None,
    };
    let member = "member".to_owned();
    let stranger = "stranger".to_owned();
    let wanted = BTreeSet::from([&member, &stranger]);
    let people = api
        .bundles()
        .bundle_roster_names(&context, "group", &wanted)
        .await
        .unwrap();
    assert_eq!(people, HashMap::from([(member, "Member".to_owned())]));
    server.await.unwrap();
}

#[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
#[tokio::test]
async fn roster_cache_miss_filters_profiles_and_preserves_authorization_failures() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        // One page, as the gateway writes it: default fields (the end of the
        // roster, an empty attribute map) are left out.
        let body = json!({"code":0, "data": {
            "conversation_id":"group", "participants":[
                {"user_id":"member","attributes":{"nickname":"Remote member","remark":"Private"}},
                {"user_id":"profile"},
                {"user_id":"unrequested","attributes":{"nickname":"Unrequested name"}}
            ]
        }});
        for (status, body) in [
            ("200 OK", body.to_string()),
            ("403 Forbidden", "{}".into()),
            (
                "500 Internal Server Error",
                r#"{"code":500,"reason":"CONVERSATION_PARTICIPANTS_FAILED"}"#.into(),
            ),
            ("503 Service Unavailable", "{}".into()),
        ] {
            let (socket, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(socket);
            let mut start = String::new();
            reader.read_line(&mut start).await.unwrap();
            assert!(start.starts_with("GET /api/v1/conversations/participants?"));
            assert!(start.contains("conversation_id=group"));
            let mut authenticated = false;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                if line.trim().is_empty() {
                    break;
                }
                authenticated |= line
                    .trim()
                    .eq_ignore_ascii_case("authorization: Bearer roster-token");
            }
            assert!(authenticated);
            let mut socket = reader.into_inner();
            socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        }
    });
    let http_context = Arc::new(HttpRequestContext::new());
    http_context
        .set_auth_context("roster-token".into(), None)
        .await;
    let api = roster_with_partial_cache(
        CapabilityApi::new(
            "http://127.0.0.1:1",
            Arc::new(tokio::sync::RwLock::new("viewer".into())),
            "201",
            Arc::clone(&http_context),
        )
        .with_http_transport(HttpClient::with_context(base, http_context)),
    )
    .await;
    let mut context = SessionContext {
        app_id: "201".into(),
        viewer: "viewer".into(),
        plugin_id: "example.schedule".into(),
        plugin_version: "0.1.0".into(),
        contribution_id: "example.schedule.details".into(),
        route: "/detail".into(),
        bundle_id: "user-ui".into(),
        sha256: "digest".into(),
        conversation_id: Some("group".into()),
        message_id: None,
    };
    let ids = ["local", "member", "profile", "stranger"].map(str::to_owned);
    let local = json!({"userId":"local","displayName":"Local member"});
    assert_eq!(
        api.bundles()
            .bundle_people(&context, &ids[..1])
            .await
            .unwrap(),
        json!({"people":[local.clone()]})
    );
    context.app_id = "202".into();
    assert!(api.bundles().bundle_people(&context, &ids).await.is_err());
    context.app_id = "201".into();
    context.viewer = "different-viewer".into();
    assert!(api.bundles().bundle_people(&context, &ids).await.is_err());
    context.viewer = "viewer".into();
    assert_eq!(
        api.bundles().bundle_people(&context, &ids).await.unwrap(),
        json!({"people":[local.clone(),
            {"userId":"member","displayName":"Remote member"},
            {"userId":"profile","displayName":"profile profile"}
        ]})
    );
    assert_eq!(
        api.bundles()
            .bundle_people(&context, &ids)
            .await
            .unwrap_err()
            .code,
        BridgeErrorCode::PermissionDenied
    );
    assert_eq!(
        api.bundles()
            .bundle_people(&context, &ids)
            .await
            .unwrap_err()
            .code,
        BridgeErrorCode::Internal
    );
    assert_eq!(
        api.bundles().bundle_people(&context, &ids).await.unwrap(),
        json!({"people":[local]})
    );
    server.await.unwrap();
}
