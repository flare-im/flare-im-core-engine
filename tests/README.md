# Flare IM Core Engine 测试说明

当前测试以生产 Rust core contract 为中心，验证 builder、typed API、事件总线、协议映射、存储投影等共享行为。

`tests/unit/` 保存需要访问私有实现的根 crate 单测，目录与 `src/` 对应。源模块通过仅在测试构建启用的声明接入原模块。顶层 Rust 测试使用公开接口，`external-consumer/` 检查独立消费者及自定义存储，`storage_parity/` 验证 SQLite 和浏览器 IndexedDB 同一合同。

## 本地确定性测试

```bash
rtk cargo test -p flare-im-core-engine
rtk cargo test --workspace
```

覆盖范围：

- `core_sdk_contract_test.rs`：当前 `IMClient::builder()` 装配合同、未登录写侧拒绝语义、内存 message/conversation store 对当前 `IMMessage` / `Conversation` 模型的保存与查询。
- `core_endpoints.rs`：用本地 WebSocket 服务验证地址组替换、版本更新、会话保持和发件箱恢复。
- `link_lifecycle.rs`：验证当前地址的连接与重连、网络状态变化、网关排空、临时拒绝以及终止性会话错误。
- 签名目录、商用探活和故障切换由 `flare-im-client-runtime` 的测试覆盖。
- `transient_send_rejection_retry.rs`：同样的回环服务端按脚本回 SendAck：暂时性拒绝（`UNAVAILABLE`）时 SDK 退避后用同一个 `client_msg_id` 重发直到接收，本地只有一条消息；次数以 `ack_max_retries` 为界；`TENANT_UNAVAILABLE` 立即判失败、不重发。
- `unit/`：消息内容、分发、同步应用、可靠发件箱、会话代际及本地投影的单测。运行根 crate 单测用 `rtk cargo test -p flare-im-core-engine --features lifecycle-sqlite,e2ee --lib`。
- `bindings/shared` crate test：binding contract route discovery 覆盖生成 API ids 与 vNext runtime routes。
- `bindings/uniffi` crate test：UniFFI object facade 通过共享 JSON runtime 调用 `sdk.state`，并验证旧 snapshot/restore JSON 入口明确返回 unsupported。

## Binding 和目标平台验证

```bash
rtk cargo check -p flare-im-core-engine --target wasm32-unknown-unknown
rtk cargo check -p flare-im-core-engine-wasm --target wasm32-unknown-unknown
rtk cargo check -p flare-im-core-engine-tauri
rtk cargo check -p flare-im-core-engine-ffi --all-targets
rtk cargo check --manifest-path bindings/uniffi/Cargo.toml
rtk cargo test -p flare-im-core-engine-bindings-runtime
rtk cargo test --manifest-path bindings/uniffi/Cargo.toml
rtk make core-codegen-check
```

## 服务端验证状态

`cross_client_interop_test.rs` 和 `tauri_desktop_remote_test.rs` 默认忽略。实际联调使用 `-- --ignored --nocapture`，按文件说明配置网关、测试账号和消息标记。显式运行时缺前置条件会失败。

`scripts/live_stack.py` 使用独立端口、数据库和消息队列启动本地服务。换址验收先在接收端打开时间线，再切换发送端的 WebSocket 网关，检查会话世代、接收端消息序号和时间线更新版本。

```bash
rtk proxy python3 scripts/live_stack.py up
eval "$(rtk proxy python3 scripts/live_stack.py env)"
rtk cargo test --test reachability_acceptance direct_endpoint_refresh_preserves_session_and_message_order -- --ignored --nocapture
rtk proxy python3 scripts/live_stack.py down
```
