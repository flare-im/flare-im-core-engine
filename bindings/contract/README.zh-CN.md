# Flare IM Bindings Contract

[English](README.md) · 中文

**唯一配置目录**：日常扩展 bindings 只改本目录下的 JSON，然后执行：

```bash
cargo xtask core-codegen
cargo xtask core-codegen-check
```

Rust `cargo xtask core-codegen` 是唯一 bindings 生成入口（类似 protoc），不是业务配置源。新增 API / 事件时优先改 JSON 契约；不要恢复或新增 Python 生成脚本。

## 配置文件

| 文件 | 用途 |
|------|------|
| `manifest.json` | 契约版本、平台映射、产物路径 |
| `apis.json` |  canonical API id、C 符号、Tauri 命令名、core 方法 |
| `dispatch.json` | JSON dispatch 操作表（message / conversation / media / capability / message_build） |
| `direct_invoke.json` | `IMClient` 直调路由（sync / presence / connection / diagnostics） |
| `c_typed_abi.json` | 保留稳定 C 符号的 typed shim（参数解析 → `invoke_api_id_json`） |
| `client_config.json` | init / `SdkConfigOverlay` 字段说明与示例（含传输与协议竞速） |
| `generated/model_schemas/*.schema.json` | 由 Rust DTO `JsonSchema` 生成的 SDK wire model schema |
| `events.json` | 事件 id、C code、`im://*` 名称、C JSON 形状说明 |
| `errors.json` | 稳定错误码 |

## 初始化与接入配置

所有平台的 init 使用同一 JSON 形状（camelCase）：

- 裸 [`SdkConfigOverlay`](../../src/api/lifecycle.rs)（C `flare_sdk_init` 传统用法）
- 或 `{ "environment": "...", "sdkConfig": { ... } }`（推荐，与 `client.init` / `sdk.init` 一致）

关键字段：

| 字段 | 说明 |
|------|------|
| `endpoints` | 自建 Core 的地址组。`baseUrl`、`websocketUrl` 必填，可选 `quicUrl`、`mediaBaseUrl` |
| `access` | 旧接入配置，与 `endpoints` 互斥 |
| `app` | `version` / `build` / `distribution` / `channel` / `buildId` / `target` / `locale`；宿主没给的键由平台包补 |
| `auth` | 出现（空对象也算）即 SDK 托管令牌，在 Core API 上签发；`tokenEndpoint` 是可选的相对路径 |
| `connectTimeoutSecs` | 单次握手的本机覆盖，夹紧到 2–30 |

示例见 `client_config.json`；codegen 产出 `CLIENT_INIT_REQUEST_EXAMPLE_JSON` 与各平台 `flare_client_*` / `FLARE_SDK_CONFIG_EXAMPLE_JSON`。

统一 invoke：`client.init` → `sdk.init`（`direct_invoke.json`），Tauri 仍保留 `sdk_init` 命令透传同一结构。

## 新增能力 checklist

### JSON 类 API（`sdk_invoke_json` / `flare_*_dispatch_json`）

1. 在 `apis.json` 增加 method（`id`、`core`、`c`、`tauri` 等）
2. 若走 dispatch：在 `dispatch.json` 对应 `group.operations` 增加 `op` 定义
3. `cargo xtask core-codegen`

Rust DTO schema 通过 `cargo xtask schema` 生成，`cargo xtask schema-check` 校验新鲜度；不要手写 `generated/model_schemas/*.schema.json`。

### IMClient 直调（sync / presence / 连接态等）

1. 在 `apis.json` 增加 method
2. 在 `direct_invoke.json` 的 `routes` 增加一条（`route` 与 `operation.normalize` 后的名字一致）
3. `cargo xtask core-codegen`

### 媒体上传/下载（`flare_media_*`）

1. 在 `apis.json` 增加 method
2. 路径类上传 / 删文件：在 `dispatch.json` → `media.operations` 增加 `op`（可用 `optional_upload_options`、`bytes_vec`）
3. 下载到用户目录 / 同步取消：在 `direct_invoke.json` 增加 `route`（native 用 `cfg: not(target_arch = "wasm32")`）
4. 稳定 C 符号：在 `c_typed_abi.json` 增加 export（`upload_options` / `bytes_view` / `request_json` / `sync_bool_invoke`）
5. `cargo xtask core-codegen`

其余媒体控制（URL、缓存、子目录等）继续走 `flare_media_dispatch_json`。

### 稳定 C 符号（`flare_sdk_sync_*` / `flare_message_*` 等）

1. 在 `apis.json` 增加 method（含 `c` 符号名）
2. 在 `c_typed_abi.json` 的 `exports` 增加一条：`symbol`、`api_id`（与 apis id 一致）、`kind`（`invoke_unit` / `invoke_json` / `invoke_send_ack`）、`args`
3. 若 `api_id` 尚未在 `direct_invoke.json` 或 `dispatch.json` 中实现，先补对应路由
4. `cargo xtask core-codegen` → 生成 `c/src/generated/typed_abi.rs`

### 事件

1. 在 `events.json` 的 `events` 数组增加一条（`id`、`cCode`、`cCodeName`、`tauri`、`cJson`）
2. 在 core 增加对应 `SdkEvent` 变体（Rust 侧仍是真相源）
3. `cargo xtask core-codegen` — 自动生成：
   - `shared/.../event_registry.rs`
   - `tauri/.../event_emit.rs`（转发入口）
   - `wasm/.../events.rs`、`uniffi/.../events.rs`（契约表）
4. 若 payload 形状全新：在当前启用的 binding runtime/平台 adapter 中补序列化；不要恢复旧 event bridge / Tauri `convert.rs` 事件链。

## 平台 crate 职责（保持瘦）

| 平台 | 手写保留 | 自动生成 |
|------|----------|----------|
| **c** | 句柄、内存、共享 JSON runtime 调用 | `typed_abi`、`json_dispatch`、`invoke`、`events` |
| **tauri** | `sdk_init` / `sdk_invoke_json` IPC adapter | `handler`、`event_emit` |
| **wasm** | `FlareImClient` wasm-bindgen facade | `contract`、`bindings`、`events` |
| **uniffi** | 后续 session adapter | `contract`、`types`、`events`、`invoke` 占位 |

## 统一调用入口

- **C**：`flare_sdk_invoke_json(api_id, params_json, …)` + 生成的 legacy dispatch 符号
- **Tauri**：`sdk_invoke_json(api_id, request_json)` + `sdk_init` / `sdk_login` / `sdk_logout`。生成的注册表注册 `commands::sdk_invoke_json`。
- **Wasm（smoke）**：`flareInvoke(runtime, api_id, request_json)`

契约 `api_id` 与 `apis.json` 中 `id` 字段一致（如 `message.list`、`conversation.list`、`sync.conversation`）。

## 本地时间线读结果

首页快照、会话时间线快照、会话列表视图和显式时间线视图读返回 `freshness`。它描述当前账号对应读范围最近一次成功落库的同步检查点。

- `localVersion` 是本地确认的同步版本。首页使用摘要水位，会话使用消息序号。两个范围的版本不可相互比较。
- `lastSyncedAt` 是最近一次成功完成同步的 Unix 毫秒时间。实时推送、未完成的分页和历史回填不会更新它。
- `firstSyncComplete` 表示当前账号和读范围已有成功同步的记录。首次同步完成前两个可空字段为 `null`，该标志为 `false`。权威空结果同步成功时版本可以是 `0`。

视图的 `revision` 用于按顺序应用视图事件。显式时间线快照始终返回 `freshness`。首次同步完成后，更新事件里的完整快照也携带检查点。同步检查点变化时会发布新版本，即使消息行没有变化。使用 `view.timeline.snapshot` 可以重新读取当前本地时间线同步检查点。

`view.timeline.open` 立即返回本地最新或锚点窗口，本机没有相关记录时可返回空窗口。链接可用时后台按需补拉，并通过 `view.updated` 发布后续版本。若锚点稍后落库，更新快照会带上 `anchorKey`。只有消息 ID 且本地无法解析序号时，仍返回 `sdk.view.anchor_not_found`。

普通读取也返回同一套检查点。消息 `list`、`get_by_key`、`get_raw`，以及会话列表、批量、分页和未读总数的 JSON 对象都有 `freshness`，空列表同样包含它。命中的 `message.get` 和 `conversation.get` 在记录对象上附带该字段，缺失记录延用已发布的 `null` 形状。Rust 的 `*_with_freshness` 查询返回 `ReadResult`，即使没有记录也可读取检查点。会话读取使用会话摘要同步水位，消息读取使用对应会话的消息水位。仅凭消息 ID 且本机查无记录时，新鲜度未知。

消息搜索也在 `messages` 旁返回 `freshness`。`conversationId` 指定单个会话时使用该会话的同步检查点，即使搜索没有命中。跨会话搜索只读取本地索引，完整度未知。
