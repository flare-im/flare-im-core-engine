# Flare IM Core SDK

[English](README.md) · 简体中文

**[English](README.md)** · 中文

> ## ⚠ 请与同级仓库一起 clone

本 crate 通过**路径依赖**引用 `../flare-im-transport`、`../flare-im-core-protocol`、`../flare-im-core-protocol-grpc`。
单独 clone 这一个仓是编译不过的——失败发生在 `cargo metadata`，还没读到你的代码，
所以报错指向一个内部工作区成员，完全看不出真正的原因。

```bash
mkdir flare && cd flare
git clone https://github.com/flare-im/flare-im-transport.git
git clone https://github.com/flare-im/flare-im-core-protocol.git
git clone https://github.com/flare-im/flare-im-core-protocol-grpc.git
git clone https://github.com/flare-im/flare-im-plugin-sdk.git
git clone https://github.com/flare-im/flare-im-notify-rules.git
git clone https://github.com/flare-im/flare-im-core-engine.git
cd flare-im-core-engine && cargo check
```

> ## ℹ 这是通信基础设施，不是开箱即用的 IM 产品
>
> 说在前面，免得你 clone 完才发现登不上去：**开源部分不含账号体系**
> （没有注册登录、好友关系、群角色/审批/禁言、朋友圈）。
>
> 业务后端校验用户会话并交换 Core 应用令牌。客户端使用同一令牌建立连接和调用 Core API。
>
> 业务规则同理：`flare-im-core-server/crates/flare-im-hooks` 提供 9 个扩展点
> （PreSend / PostSend / Delivery / Recall / MessageRead / MessageReaction /
> ConversationLifecycle / ConversationMember / GetConversationParticipants）。
>
> 要上生产，你需要自行实现用户体系并按上述契约接入 —— 与 Sendbird /
> Twilio Conversations 的「自带身份」模型一致，区别是 Flare 可自托管、
> 协议与核心可审计。
>
> 边界详情见 [GOVERNANCE.md](.github/GOVERNANCE.md)。


[![Rust](https://img.shields.io/badge/rust-1.94+-orange.svg)](https://www.rust-lang.org/)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

`flare-im-core-engine` 是 Flare IM 的统一客户端核心。Rust core 负责 SDK 生命周期、消息/会话本地投影、同步任务入口、事件体系、媒体记录、能力包与扩展事件；C、Tauri、UniFFI、Wasm bindings 只做 ABI/IPC/语言边界转换。

## 核心边界

| 层 | 职责 |
| --- | --- |
| `flare-im-transport` | 传输、连接、帧、协商、心跳等基础通信能力 |
| `flare-im-core-protocol` | 唯一 wire contract，包含 `DataPacket`、`Message`、`SyncRes`、`CapabilityPacket` 等 |
| `flare-im-core-engine` | 客户端 IM 行为、离线本地状态、投影、outbound queue、事件路由、扩展能力入口 |
| bindings | C/Tauri/UniFFI/Wasm 的边界适配，不复制核心语义 |

### 目标引擎边界

![目标引擎边界：调用方经稳定 API、扩展契约与生成契约进入；Engine 在共享运行时之上持有 Message、Conversation、Media 与 Extension；存储适配与绑定依附端口](docs/assets/engine-boundary.zh-CN.png)

Flare IM SDK、插件宿主、商业 runtime 与应用都在 Engine 之外，不持有 repository、全量 EventBus 发布权或 transport 凭证。Engine 负责本地接受、离线处理和可恢复收敛，成员资格、可见性与最终顺序以服务端为准。

对 Engine 的每一处改动都遵守下面的规则：

- **不含业务名词**：好友、群角色、业务事件类型、通知文案、同步域都不进 Engine 源码，由业务扩展包经扩展点注册。
- **扩展只经授权上下文写入**：`extension_context_for(namespace)` 是唯一写入途径；namespace 不得互为前缀，生命周期、迁移与 codec 落在自己的 namespace 下。
- **每个应用各只有一个**：一个 `IMClient`、一条连接、一个账号库、一条事件总线。扩展不开连接、不建私有表，状态放在扩展记录分区。
- **绑定只做翻译**：每个 API 变更从 `bindings/contract` 开始，再为 C、WASM、Tauri 与各平台包重新生成。
- **HTTP 是 Core 能力，按 namespace 路由（contracts §6 H1）**：Engine 提供命名服务路由、凭据作用域与拦截器。`HttpRouter` 服务 `CoreApi`、`Media`，以及宿主或扩展按 namespace 注册的服务；扩展只经 `extension_context_for(namespace)` 拿到自己的路由。业务 SDK、模块与平台包不自建 HTTP 栈。Engine 只认识 namespace 和路由 id，不知道路由背后是什么服务。
- **服务地址随接入点下发（H2、D17）**：接入点模型在 Core API、WebSocket、QUIC 与媒体地址旁，带一张按 namespace 的通用服务地址表。这样下发的服务地址与 Core 自己的地址一样换点、走 `ipHints`、保持钉扎；宿主配置的固定地址（业务 SDK 的 `imBaseUrl`）继续支持。
- **路由归调用方，保留路径归 Engine（H5）**：namespace 路由可以带所有者需要的任何路径，只有会话登录、刷新、登出与续期接口由 SDK 独占。经通用 HTTP 改动的数据靠事件或同步收敛；请求可以点名要增量重同步的模块。

建在这些扩展点上的业务层见 [Flare IM SDK 目标边界](https://github.com/flare-im/flare-im-sdk/blob/dev/docs/TARGET-BOUNDARY.md)。

## 当前生产模块

`src/lib.rs` 公开 `client`、`content`、`model`、`spi`、`event`、`plugin`、`storage` 和 `prelude` 门面。引擎遵循工作区规范 layout §4.3 的固定形状。独立检出 Core Engine 时，架构测试仍检查子域封闭名单和依赖方向。

| 模块 | 职责 |
| --- | --- |
| `api/` | 设备与账号会话入口、构建参数、各项能力的调用门面。 |
| `domain/` | 固定子域的模型、策略、事件和端口。`transaction.rs` 定义跨子域原子提交契约。 |
| `application/commands/` | 按子域组织写用例，包含可靠发送提交和入站同步应用。 |
| `application/queries/` | 会话、消息、时间线、人员与在线状态的读取模型和投影。 |
| `runtime/` | 装配、账号与链路生命周期、任务执行、可靠发送、同步调度、实时视图、通知和事件分发。 |
| `infrastructure/` | 协议编解码与 wire 转换、Socket 和 HTTP 传输、持久化及平台 I/O 适配。 |
| `extension/` | 中间件、内容、实时包、同步、存储、加密和指标的宿主及插件契约。 |
| `events/` | 公共事件类型、筛选规则和发布订阅契约。分发实现位于 `runtime/event_bus/`。 |

## 安装

```toml
[dependencies]
flare-im-core-engine = "1.0"
tokio = { version = "1", features = ["full"] }
```

构建前置：`protoc`。依赖链上的 crate 在构建期要编译 `.proto`。

```bash
# Debian / Ubuntu
sudo apt-get install -y protobuf-compiler
# macOS
brew install protobuf
```

## 快速开始

将后端为 `user_a` 取得的应用令牌写入 `FLARE_CORE_ACCESS_TOKEN`。样例把账号数据放在内存里；要在重启后保留历史，改用 [SQLite 适配器](storage/README.md) 打开账号库。

```rust
use flare_im_core_engine::prelude::*;
use flare_im_core_engine::storage::in_memory_im_provider;

#[tokio::main]
async fn main() -> Result<()> {
    let token = std::env::var("FLARE_CORE_ACCESS_TOKEN")
        .expect("set FLARE_CORE_ACCESS_TOKEN to a token issued for user_a");
    let client = IMClient::new();
    client
        .init(None, Some(SdkConfigOverlay {
            endpoints: Some(CoreEndpoints {
                base_url: "https://im.example.com".into(),
                websocket_url: "wss://im.example.com/ws".into(),
                quic_url: None,
                media_base_url: None,
                service_base_urls: Default::default(),
            }),
            ..Default::default()
        }))
        .await?;

    let apis = client
        .login("user_a", Some(&token), LoginDbKind::provided(in_memory_im_provider()), |_, _| {})
        .await?;

    let conversation = apis
        .conversation_api
        .get_or_create("peer_b", &flare_im_core_engine::model::conversation::ConversationType::Single)
        .await?;
    let message = apis
        .message_build_api
        .create_text(&conversation.conversation_id, "hello", false, &[])
        .await?;
    let ack = apis.message_api.send_no_oss(message).await?;
    println!("sent: {:?}", ack);
    Ok(())
}
```

`baseUrl` 和 `websocketUrl` 必填。`mediaBaseUrl` 缺省时走 `baseUrl`。原生可提供 `quicUrl`，默认与 WebSocket 错峰尝试，浏览器走 WebSocket。生产环境使用 HTTPS 和 WSS。开发环境显式传 `environment: "development"` 后可用本地 HTTP 和 WS。

宿主选定同一部署的新地址后，调用 `client.replace_endpoints`。接口一次接收整组地址并返回 `revision` 与 `changed`。只修改 HTTP 或媒体地址时复用当前长连接。修改长连接地址时，SDK 关闭旧连接、采纳新地址并恢复同步和发件箱。宿主通过 `connection://status` 里的 `endpointRevision` 和 `phase` 确认恢复进度。跨应用或部署时重新初始化会话。

Web IndexedDB 用初始部署地址组、固定受信会话路由、应用和账号确定本地分区。准备第一个账号前注册固定受信会话路由。账号开始准备后，改动或移除固定受信会话路由会返回配置错误。需要通过 `replace_endpoints` 换线的服务从地址组取路由。切换部署时先登出，再使用新部署的地址组和受信路由初始化。重启同一部署时继续使用原来的初始配置。

公开构建提供消息、会话、媒体、长连接和插件宿主。商用构建另外装配托管接入、应用更新及远程 Bundle 交付。
两种构建共用绑定契约。缺少提供方时，相应调用返回可识别的不可用错误。

旧的显式 `access` 配置仍可供现有接入迁移使用。公开构建按配置顺序和优先级处理这些地址，延迟打分、加权选点和自动切回由商用 `connectivity` 提供。

## Binding Runtime

Bindings 统一通过 `bindings/shared` crate 的 `BindingRequest` 进入当前 typed SDK。这个 shared runtime 只接入已经明确迁移到 vNext 的 route；旧 prototype JSON route 不会被兼容复活。

```rust
let response = flare_im_core_engine_bindings_runtime::invoke_json(
    &client,
    r#"{"route":"sdk.state","params":{}}"#,
).await;
```

Contract 源在 `bindings/contract/*.json`；修改后运行 `rtk cargo xtask codegen` 更新生成表。

从 JSON 读消息走 `IMMessage::from_json_str` / `IMMessage::from_json_value`，单独读消息内容走 `Elem::from_json_value`，不要自己调 `serde_json`。它们的读法与 `serde_json` 完全一致；因为只在本 crate 编译一次，链接多个 crate 的产物（例如浏览器包）里消息读取器（递归结构）只保留一份。

## 事件体系

事件统一使用 `SdkEvent`：

- `EventBus::subscribe()` 提供 typed Rust 事件流。
- message mutation 事件来自 `event.proto` oneof payload；typing/presence 不占用 `conversation_seq`，走 DATA realtime。
- 插件实时包（`DataPacket.capability`，`im.realtime.deliver`）以 `SdkEvent::Plugin(PluginEvent::Realtime)` 给出，过期包与 payload 不是 JSON 对象的包直接丢弃。应用的 `flare.plugin.catalog` / `changed` 通知先使进行中的目录读取失效，再经随机延迟触发后台刷新。入口列表读取账号本地目录，目录内容或入口可用性变化时发出 `PluginEvent::CatalogChanged`。绑定层事件为 `plugin.realtime`（7001，`im://plugin_realtime`）和 `plugin.catalog_changed`（7002，`im://plugin_catalog_changed`）。
- `bindings/contract/events.json` 维护跨平台 event id、C code 和 `im://*` 名称。
- 自定义业务事件走 `ExtensionEvent` 或 `MessageEvent::Custom`，payload bytes 对 core 不透明。

## Outbox 和同步

- 发送时先写入 bounded pending outbox；离线时只入队，`Ready` 且 transport 已连接时才即时发送。
- `SendAck` accepted/error 都会收敛本地消息状态并移除 pending。
- realtime 下行消息发现 `conversation_seq` 缺口时记录 gap，并通过单会话 sync 请求补拉。
- 会话列表分页 cursor 使用服务端 string cursor；本地 adapter 只在需要时解析数值水位。
- `SyncRes` / `EventEnvelope` 当前字段以 `max_conversation_seq`、`next_cursor` 和 oneof payload 为准。

### 断线时不经 outbox 的操作

只有发消息走 outbox。撤回、编辑、删除、表情回应、置顶与标记、已读回执（`mark_read`、`mark_read_and_burn`）、同步请求与自定义数据都是直发：不排队、不重试。长连接断开期间（包括重连监视器还在退避时）它们立即失败，不会自己重连；重连只走重连监视器一条路径。请按错误码分支，不要解析错误文本：

| 错误码 | 含义 | 应用侧建议 |
| --- | --- | --- |
| `NOT_CONNECTED`（C ABI `FLARE_ERR_NOT_CONNECTED`） | 没有可用的连接：已断开、正在重连，或服务端结束了会话（`DEVICE_CONFLICT` / `APP_UNAVAILABLE`，同时报 `KickedOff`） | 提示「未连接」，等状态回到 `Ready` 后再试 |
| `OPERATION_TIMEOUT`（C ABI `FLARE_ERR_OPERATION_TIMEOUT`） | 发送没有在时限内完成 | 提示超时；服务端可能已经生效，先刷新再决定是否重试 |
| `CONNECTION_FAILED`（同步请求为 `GENERAL_ERROR`；C ABI 目前都报 `FLARE_ERR_INTERNAL`） | 写入失败，例如发送途中连接断开 | 按暂时性失败处理，回到 `Ready` 后重试 |

输入状态是有损信令：断线时直接丢弃，调用照样返回 `Ok`。

### 网络恢复

平台适配器通过 `connection.notify_network_change` 上报网络，由共享链路状态机恢复。真实不可用→可用边沿到来时，有活动会话但没有存活连接的客户端可以让冷却中的接入点进入半开，各放一次试探；已有试探归属与冷却历史不重置，试探失败照常重新熔断。重复可用通知不跳过冷却，终态认证仍按原有动作恢复。仍存活的连接先验活再恢复发件箱。应用观察连接状态、保留草稿，不另建重试循环。

## Bindings

| Binding | 目录 | 验证 |
| --- | --- | --- |
| C ABI | `bindings/c` | `cargo check -p flare-im-core-engine-ffi --all-targets` |
| Tauri | `bindings/tauri` | `cargo check -p flare-im-core-engine-tauri` |
| UniFFI | `bindings/uniffi` | `cargo check --manifest-path bindings/uniffi/Cargo.toml`; `cargo test --manifest-path bindings/uniffi/Cargo.toml` |
| Wasm | `bindings/wasm` | `cargo check -p flare-im-core-engine-wasm --target wasm32-unknown-unknown` |

## 开发验证

```bash
rtk cargo fmt --all -- --check
rtk cargo check --workspace --all-features --all-targets
rtk cargo test --workspace --all-features
rtk cargo check --manifest-path bindings/uniffi/Cargo.toml --all-features --tests
rtk cargo test --manifest-path bindings/uniffi/Cargo.toml --all-features
rtk cargo check -p flare-im-core-engine-wasm --target wasm32-unknown-unknown --all-features
rtk cargo clippy --workspace --all-targets --all-features -- -D warnings
```

## 服务端联调

本地服务端全栈由 `../flare-im-core-server/scripts/start_server.sh` 启动，并可用 `../flare-im-core-server/scripts/check_services.sh` 检查。当前 live gateway E2E 需要按 `SocketTransport` / `PacketSender` / typed API 重建；不要恢复旧 `memory://local` route facade 测试。

```bash
rtk bash ../flare-im-core-server/scripts/check_services.sh
```

## 许可

Apache License 2.0，与底层 `flare-im-transport` 一致，见对应仓库许可文件。

---

## 下一步

| 想做什么 | 去哪里 |
|---|---|
| **五分钟跑起来** | [QUICKSTART](https://github.com/flare-im/flare-im-core-server/blob/main/docs/QUICKSTART.zh-CN.md) —— 起服务、交换应用令牌、调通接口，**不需要自建用户体系** |
| 接入自己的用户系统 | 后端校验用户会话并交换 Core 应用令牌 |
| 加自己的业务规则 | `flare-im-hooks` 的 9 个扩展点：PreSend / PostSend / Delivery / Recall / MessageRead / MessageReaction / ConversationLifecycle / ConversationMember / GetConversationParticipants |
| 做界面 | [`@flareim/design-vue`](https://www.npmjs.com/package/@flareim/design-vue) —— 107 个组件，四端一致的契约 |
| 报安全问题 | [SECURITY.md](.github/SECURITY.md)，**请勿开公开 issue** |

## 需要账号体系与 IM 业务能力时

开源部分是**通信基础设施**。如果你需要的是现成的账号、好友关系、群治理（角色 / 入群审批 / 禁言）、朋友圈，
这些在商业模块里 —— 自研这一层通常要数月，且都是与通信无关的重复劳动。

企业场景另有 SSO / 组织架构 / 审计导出 / 数据驻留 / SLA 支持。

咨询：`flare1522@163.com`

> 边界划分与不变承诺见 [GOVERNANCE](https://github.com/flare-im/flare-im-core-server/blob/main/.github/GOVERNANCE.md)。
> 简言之：**已开源的不会被收回，鉴权与 hooks 契约永远开源、不会为逼迫付费而阉割。**

## 变更归属

发送、存储、排序和同步行为由 Rust 引擎统一维护。平台包与集成验证分别见 [flare-im-core-sdk](https://github.com/flare-im/flare-im-core-sdk) 和示例应用([Web](https://github.com/flare-im/flare-core-web-demo)、[Tauri](https://github.com/flare-im/flare-core-tauri-demo)、[Flutter](https://github.com/flare-im/flare-core-flutter-demo)、[Android](https://github.com/flare-im/flare-core-android-demo)、[iOS](https://github.com/flare-im/flare-core-ios-demo))。
