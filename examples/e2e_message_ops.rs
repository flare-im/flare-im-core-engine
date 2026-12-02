#[path = "../tests/support/core_token.rs"]
mod core_token;
use core_token::CoreTokenConfig;

use flare_im_core_engine::model::conversation::ConversationType;
use flare_im_core_engine::prelude::*;

#[path = "common/dev_token.rs"]
mod dev_token;
#[path = "common/diagnose.rs"]
mod diagnose;
#[path = "common/send_confirmation.rs"]
mod send_confirmation;
#[path = "common/smoke_config.rs"]
mod smoke_config;

#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    // 失败时先把「下一步该做什么」打出来，再原样返回错误。
    // 默认冒泡出的是 Debug 结构体，对第一次跑示例的人几乎没有指导意义。
    diagnose::explain(run().await)
}

async fn run() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let secret = dev_token::require()?;
    let client = IMClient::new();
    client
        .init(Some("development".into()), smoke_config::overlay()?)
        .await?;
    let token = core_token::generate_core_token(&CoreTokenConfig {
        secret: secret.clone(),
        issuer: "flare-im-core".to_string(),
        user_id: "message_ops".to_string(),
        ttl_secs: 3600,
        device_id: None,
        tenant_id: Some("0".to_string()),
    })?;
    let apis = client
        .login(
            "message_ops",
            Some(&token),
            flare_im_core_engine_storage_sqlite_im::sqlite(),
            |_, _| {},
        )
        .await?;

    let conversation = apis
        .conversation_api
        .get_or_create("message_peer", &ConversationType::Single)
        .await?;
    let message = apis
        .message_build_api
        .create_text(
            &conversation.conversation_id,
            "hello message ops",
            false,
            &[],
        )
        .await?;
    let confirmation =
        send_confirmation::SendConfirmation::observe(&client, &message.client_msg_id)?;
    apis.message_api.send_no_oss(message).await?;
    println!("persisted: {:?}", confirmation.wait().await?);

    let list = apis
        .message_api
        .list(&conversation.conversation_id, 0, 20)
        .await?
        .value;
    println!("local messages: {}", list.len());
    Ok(())
}
