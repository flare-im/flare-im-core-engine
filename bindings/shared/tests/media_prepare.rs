use flare_im_core_engine::ErrorCode;
use flare_im_core_engine::client::{IMClient, LoginDbKind, SdkConfigOverlay};
use flare_im_core_engine::serde_json::json;
use flare_im_core_engine::storage::in_memory_im_provider;
use flare_im_core_engine_bindings_runtime::invoke::{InvokeSession, invoke_api_id_json};

struct Session(IMClient);

impl InvokeSession for Session {
    fn client(&self) -> IMClient {
        self.0.clone()
    }
}

#[tokio::test]
async fn canonical_attachment_planner_dispatch_validates_input_and_preserves_wire_fields() {
    let temp = std::env::temp_dir().join(format!("flare-preparation-{}", std::process::id()));
    let session = Session(IMClient::new());
    session
        .0
        .init(
            None,
            Some(SdkConfigOverlay {
                data_url: Some(temp.display().to_string()),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    session
        .0
        .prepare(
            "media-prepare",
            LoginDbKind::provided(in_memory_im_provider()),
        )
        .await
        .unwrap();
    let request = json!({"candidates": [{
        "name": "notes.txt", "sizeBytes": 4, "headerBase64": "bm90ZQ==", "source": "selection"
    }, {
        "name": "oversize.pdf", "sizeBytes": 104857601, "headerBase64": "", "source": "drop"
    }]});
    let plan = invoke_api_id_json(
        &session,
        "flare.media.plan_attachments",
        &request.to_string(),
    )
    .await
    .unwrap();
    assert_eq!(
        plan.payload,
        json!({
            "album": [], "messages": [{"index":0, "kind":"file"}],
            "rejected": [{"index":1, "reasonCode":"flare.media.attachment_too_large", "limit":104857600}]
        })
    );
    let result = invoke_api_id_json(&session, "media.plan_attachments", &request.to_string()).await;
    assert_eq!(
        result.unwrap_err().code(),
        Some(ErrorCode::OperationNotSupported)
    );
    let mut invalid = request;
    invalid["candidates"][0]["source"] = json!("unrecognized");
    let result = invoke_api_id_json(
        &session,
        "flare.media.plan_attachments",
        &invalid.to_string(),
    )
    .await;
    assert_eq!(
        result.unwrap_err().code(),
        Some(ErrorCode::InvalidParameter)
    );
    let result = invoke_api_id_json(
        &session,
        "flare.media.copyable_image",
        r#"{"messageId":"missing"}"#,
    )
    .await;
    assert_eq!(result.unwrap_err().code(), Some(ErrorCode::MessageNotFound));
    session.0.uninit().await.unwrap();
    std::fs::remove_dir_all(temp).unwrap();
}
