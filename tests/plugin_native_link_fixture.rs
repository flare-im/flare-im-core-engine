#![cfg(not(target_arch = "wasm32"))]

use std::{collections::HashMap, io::Write, sync::Arc};

use async_trait::async_trait;
use flare_im_transport::{
    config_types::TransportProtocol,
    device::DeviceDescriptor,
    error::Result,
    server::{AuthResult, Authenticator, FlareServerBuilder, ServerEventHandler},
};

struct Fixture;

#[async_trait]
impl ServerEventHandler for Fixture {}

#[async_trait]
impl Authenticator for Fixture {
    async fn authenticate(
        &self,
        token: &str,
        _: &str,
        _: Option<&DeviceDescriptor>,
        _: Option<&HashMap<String, Vec<u8>>>,
    ) -> Result<AuthResult> {
        match token {
            // Both tokens establish a transport session. Only the first is
            // authorized by the owned HTTP fixture to dispatch capabilities.
            "loopback-plugin-fixture-token" | "loopback-link-only-token" => {
                Ok(AuthResult::success(Some("u1".into())).with_tenant_id("201"))
            }
            _ => Ok(AuthResult::failure("AUTH_FAILED".into())),
        }
    }
}

#[tokio::test]
#[ignore = "managed by the native FFI test runner"]
async fn serve_plugin_native_link_fixture() {
    let socket = std::net::TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    let address = socket.local_addr().expect("loopback address").to_string();
    drop(socket);
    let fixture = Arc::new(Fixture);
    let server = FlareServerBuilder::new(address.clone(), fixture.clone())
        .with_protocols(vec![TransportProtocol::WebSocket])
        .with_protocol_address(TransportProtocol::WebSocket, address.clone())
        .enable_auth()
        .with_authenticator(fixture)
        .build()
        .expect("build the loopback transport");
    server.start().await.expect("start the loopback transport");
    println!("PLUGIN_NATIVE_FIXTURE_URL=ws://{address}");
    std::io::stdout().flush().expect("signal fixture readiness");
    tokio::task::spawn_blocking(|| std::io::stdin().read_line(&mut String::new()))
        .await
        .expect("wait for the FFI test runner")
        .expect("read fixture shutdown signal");
}
