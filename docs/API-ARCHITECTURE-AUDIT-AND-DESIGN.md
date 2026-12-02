# Flare IM Core Engine API 架构审计与重构设计

审计日期 2026-11-28 · Engine `dev` 工作树，基线 `5f9be26d9fbdf77e2e0dc8400c18c4b9aa801bad` · 供评审

## 1. 结论与决策

**API 已过重。** `IMClient` 组装和替换账号会话并持有凭据与任务状态。入口还编排启动和补拉，`CapabilityApi` 执行完整的插件宿主流程。消息和会话的大部分领域规则、可靠发送 actor、同步覆盖证明、连接 supervisor、媒体传输和视图窗口已经有合适的实现。保留它们，先明确谁拥有状态、谁提交事实、谁把能力交给 SDK。 [Builder](../src/api/builder.rs#L516) · [IMClient 状态](../src/api/im_client.rs#L107) · [启动与补拉](../src/api/im_client/sync_api.rs#L65) · [插件能力](../src/api/modules/capability.rs#L84)

**推荐保留单个 Engine crate 和七个源码目录。** 将 API 收敛为一个设备级入口和按账号世代绑定的能力句柄。可变会话与任务归 runtime，写入和读投影归 application，约束归 domain，IO 归 infrastructure。插件目录、页面、命令恢复、宿主能力与支付流程迁入插件宿主和商业组合层。核心保留命名空间、数据分区、自定义内容、已提交订阅和受控 HTTP 等原语。平台仍通过同一套 L1 契约生成绑定。

**第一批工作锁定三个行为合同。** `prepare` 要么完整发布可用会话，要么失败且无可用候选。发送以本地持久化回执和服务端确认分别建模。入站消费者要能区分低延迟预览、已提交事实与丢事件后的查询恢复。对于已经触达远端或已提交的数据，用状态查询确认结果。断开链路只改变连通性，登出才退休账号世代。

### 1.1 范围、方法与证据等级

- 对根 crate 七层及 `lib.rs`、`error.rs`、存储、绑定、契约、代码生成、示例、测试和 CI 做全仓源码与清单索引，对主要入口和关键读写、故障、恢复调用链逐段核对。索引读取 846 个工作树文件（含未跟踪的 `AGENTS.md`）、811 个文本项，`src/` 含 408 个 Rust 文件。`src/api` 原始 51 文件、25,366 行，按工作区门禁剔除测试、注释和空行后为 **11,718 / 78,841（14.86%）**。依赖扫描含被 cfg 选通的路径，作为定位手段，以下结论以源码和调用链为准。生成文件按真源、生成器及代表性输出验证。 [门禁实现](../../scripts/check-standards-arch.mjs#L180) · [历史审计](CORE-SDK-ENGINE-ARCHITECTURE-AUDIT.md)
- 相邻仓按实际消费点抽样。Core SDK `2502cf0`、IM SDK `1a8100d`、客户端运行时 `c1964f9`、插件 SDK `2845a70`、协议 `3621eeb`、传输 `6e80fb4`。设计以本地当前 checkout 为准，历史文档仅提供检索线索。发布包、真实设备、生产流量和任意第三方消费者未纳入证据。
- **已确认**表示源码足以证明某种行为、依赖或分配。**静态风险**给出触发条件，需定向试验确认结果。**待 Benchmark**表示成本大小、设备差异或方案收益未测。P0 表示应在重构骨架迁移前关闭的本地提交或会话正确性风险，P1 为主要契约和边界问题，P2 为收敛或测量项。每条依据指向当前文件位置，结论不以目录名或行数判定。
- 基本负载假设是每个 app 实例一个活动账号会话，移动端弱网、Web 单线程、桌面多监听器，服务端仍是成员资格、可见性和最终顺序的权威。不同账号或应用数据必须隔离。多标签页写同一 IndexedDB scope 属于显式支持决策，需要验证其事务与缓存一致性。 [仓库目标边界](../README.md#L66) · [客户端规范](../../docs/standards/layout.md#41-入口层与目录客户端)

## 2. 当前整体架构

```mermaid
flowchart LR
  SDK["平台 Core SDK / IM SDK / 客户端组合"]
  L1["C ABI / WASM / Tauri → shared + generated"]
  F["lib.rs 门面 → IMClient / 各 Facade"]
  A["application · commands / queries"]
  R["runtime · Engine / Link / Outbox / Dispatcher / View"]
  D["domain · 状态机 / 内容 / 标识 / 仓储端口"]
  I["infrastructure · Socket / HTTP / Codec / 持久化"]
  E["extension · Registry / Records / Plugin / Hooks"]
  B["events · EventBus"]
  S["SQLite / IndexedDB / Memory"]
  SDK --> L1 --> F
  SDK -->|"Rust"| F
  F --> A & R & E & I & B
  R --> A & E & B & I
  A --> D & I & B
  E --> A & R & I
  I --> D & A
  S -->|"实现仓储端口"| D
```

图中的连线表示可定位的源码依赖。对象持有关系与调用流另见第 8 节。以下实现构成当前运行主干。

| 层 / 成员 | 实际职责及需要保留的能力 |
| --- | --- |
| API / 导出 | `lib.rs` 对外提供 `client/content/model/spi/event/plugin/storage/prelude`，根又重导出 `client::*`。Builder 选存储和传输、组中间件、队列、通知、同步、各 Facade。账号准备重用 Builder 重装一份 engine。 [导出](../src/lib.rs#L40) · [装配](../src/api/builder.rs#L543) · [账号装配](../src/api/im_client/session_lifecycle.rs#L377) |
| Domain | 消息标识、编辑策略、发送状态、会话拓扑与读位点、可见性、覆盖区间、纯内容构建和投影规则有可复用实现。部分领域类型同时负责协议映射、存储字段和公开 JSON。 [消息模型](../src/domain/message/model.rs#L157) · [草稿规则](../src/domain/message/draft.rs#L6) · [会话模型](../src/domain/conversation/model.rs#L408) · [时间线覆盖](../src/domain/timeline/coverage.rs) |
| Application | 发消息、消息操作、会话命令、去重、入站合并、事件重放有既有用例。会话与消息读模型、时间线读状态和名称投影已单独实现。同步调度部分在 application，编解码、分页及部分 checkpoint 在 runtime。 [发送](../src/application/commands/message/send.rs#L38) · [会话命令](../src/application/commands/conversation/command.rs#L17) · [入站合并](../src/application/commands/incoming_message_converger.rs) · [同步调度](../src/application/commands/sync_engine/orchestrator.rs#L23) · [消息读模型](../src/application/queries/message_view.rs#L23) |
| Runtime | `SdkEngine` 汇合连接、入站 dispatch、发送队列及同步。Link supervisor 维护链路状态和 epoch，包含重连、探活、停车和切换。队列与持久化 worker 有界，View runtime 持有窗口。 [Engine](../src/runtime/engine.rs#L57) · [Supervisor](../src/runtime/link/supervisor.rs) · [发件箱](../src/runtime/reliable_queue/actor.rs#L325) · [View](../src/runtime/view/mod.rs) |
| Infrastructure / Storage | 协议 `downlink/codec/PacketSender`、Socket、原生/Browser HTTP、Scoped credentials 和媒体适配器。SQLite 基础设施与 IM 仓储拆在现有两个适配 crate，IndexedDB 使用宿主事务与 Rust 内存投影，内存适配适用于测试和显式易失模式。 [协议](../src/infrastructure/protocol/downlink.rs) · [HTTP](../src/infrastructure/transport/http/credential_scope.rs) · [仓储集合](../src/infrastructure/persistence/db.rs#L9) · [SQLite adapter](../storage/sqlite-im/src/provider.rs#L72) · [IndexedDB host](../storage/indexeddb/src/host.rs#L290) |
| Events / Extension | EventBus 有类型化与 raw 订阅、过滤、lag 标记、已提交消息 tap 与会话寿命。扩展有 namespace、partition、迁移、provider、middleware、codec 和插件 bundle broker。两组职责从入口到 runtime 均有实现。 [EventBus](../src/events/event_bus.rs#L321) · [Committed tap](../src/events/event_bus.rs#L706) · [ExtensionContext](../src/extension/mod.rs#L631) · [Bundle broker](../src/extension/capability/bundle/broker.rs) |
| L1 / 构建 | Cargo workspace 共 10 个成员，UniFFI 排除在外。C、WASM、Tauri 复用 shared dispatch 和会话缓存。契约真源 `bindings/contract` 与 `xtask` 生成 Rust/L1 及平台适配所需产物，`tests/external-consumer` 模拟仓外使用。 [Cargo](../Cargo.toml#L1) · [L1 契约](../bindings/contract/README.md) · [共享入口](../bindings/shared/src/invoke.rs#L38) · [消费者测试](../tests/external-consumer/src/lib.rs) |

### 2.1 API 职责分布

按门禁口径，插件执行文件 4,788 行（40.86%），客户端、设备与会话控制 3,429 行（29.26%），消息/会话/媒体/Presence/View 等核心 facade 2,041 行（17.42%），根装配入口、事件与类型 1,460 行（12.46%）。文件族用于定位审计成本，职责归属以第 3 节的调用链确定。粗查显式 crate 路径时，API 有 22 个文件直接引用 runtime、19 个引用 infrastructure，application 也有 26 个文件引用 infrastructure（含端口和测试段中的引用）。A05、A08、A09 展示了其中的生产调用，并说明为何移动文件本身不足以修复边界。

### 2.2 SDK 如何真正使用 Engine

| 消费者 | 调用链与迁移影响 |
| --- | --- |
| Rust 应用 / IM SDK | Core 暴露 `builder/init` 与 `prepare/login/connect`，调用方从 `ConnectedApis` 取 facade。IM SDK 组合层真实注入 `HttpRequestContext` 与 stores，既用 `extension_context_for` 也调用 `im.bus()`。因此缩公开面需同步迁移 SDK 的事件订阅、路由和投影集成。 [Rust SDK 契约测试](../tests/core_sdk_contract_test.rs#L12) · [IM SDK 装配](../../flare-im-sdk/src/runtime/app/assembler.rs#L122) · [IM SDK 会话](../../flare-im-sdk/src/runtime/app/session.rs#L184) |
| Android、iOS、Flutter、HarmonyOS | 平台层通过各自的 ABI 适配与生成方法进入 C shared invoke。Flutter 可定位到 `flare_sdk_invoke_json`，媒体字节及部分高频入口已有专用通道。保留 C panic 边界、回调隔离、内存释放和线程所有权。交付验收覆盖各原生包，HarmonyOS 专门检查目标和胶水。 [C](../bindings/c/src/lib.rs) · [FFI runtime](../bindings/c/src/ffi_runtime.rs#L30) · [Flutter bridge](../../flare-im-core-sdk/packages/flare-core-flutter-sdk/lib/src/bridge/ffi_native_bridge.dart#L109) · [平台生成器](../xtask/src/codegen/platform_adapter.rs) |
| Web / Tauri | Web production runtime 以 `IndexedDbAccountStore` 准备/登录，并复用 shared session。smoke runtime 单独跑内存与模拟行为。Tauri 的 `SdkState` 复用 shared，lifecycle 选择 native SQLite opener，IPC 调 `sdk_invoke_json`。 [WASM production](../bindings/wasm/src/production/runtime.rs#L243) · [WASM smoke](../bindings/wasm/src/smoke/runtime.rs#L106) · [Tauri 状态](../bindings/tauri/src/state.rs#L19) · [Tauri lifecycle](../bindings/tauri/src/commands/lifecycle.rs#L137) |
| 客户端运行时 / 插件 | 商业组合层已经安装 bundle delivery 和确认 driver，并转发 app 状态。完整插件执行迁移应复用这一装配点。插件能力移除需要替换真实消费者，包含已有的宿主授权、文件及命令恢复。 [商业组合](../../flare-im-client-runtime/rust/composition/src/lib.rs#L60) · [插件宿主](../src/runtime/plugin_host/mod.rs) · [Bundle bridge](../src/runtime/bundle_bridge/mod.rs) |

## 3. 分级发现

| ID / 等级 | 源码、实际触发与影响 | 根因与修复落点 |
| --- | --- | --- |
| A01 · P0 · 已确认发布顺序 | `prepare_session` 在锁内替换 inner、发布 facades、绑定 push inbox，随后执行可失败的身份修复和发件箱恢复，错误直接返回且该路径无撤回。持久化修复失败或 API 并发访问时，准备失败与可见会话可能同时成立。 [先发布](../src/api/im_client/session_lifecycle.rs#L524) · [后修复](../src/api/im_client/session_lifecycle.rs#L535) · [读取快照](../src/api/im_client.rs#L504) | 初始化完成条件分散。runtime 构建私有候选、完成必要恢复，再校验操作令牌并一次提交指针。候选取消时关闭自身任务，其他调用只看已提交会话。建立 failpoint 回归。 |
| A02 · P1 · 已确认锁跨 await，尾延迟待测 | `logout_session` 在 inner 写锁内 await 安全存储删除，prepare 和令牌刷新也在同一把锁下 await host/HTTP context。`replace_endpoints` 在读锁范围调用异步 link。`try_read` 会直接返回忙，异步访问等待。宿主存储慢会扩大读写排队窗口。 [登出](../src/api/im_client/session_lifecycle.rs#L174) · [准备](../src/api/im_client/session_lifecycle.rs#L487) · [续期](../src/api/im_client/session_watchers.rs#L430) · [换址](../src/api/im_client/link_api.rs#L16) · [读锁](../src/api/im_client.rs#L470) | 账号、设备、凭据和 facade 都放进全局锁。会话转换只串行化状态更新，凭据写回使用 scope + generation，I/O 移出锁。 |
| A03 · P1 · 静态风险 | `bootstrap_startup_home` 先读 facade A，冷分支 await 摘要同步后重新取当前 facade，若期间换号，响应有机会混用旧请求参数和新 scope。后台任务以设备级 bool 单飞，旧世代未退出可压住新会话启动。普通 Facade 已有 `SessionEndWatch`，其余仍有 user 读取与退役检查。 [冷启动](../src/api/im_client/sync_api.rs#L65) · [后台单飞](../src/api/im_client/sync_api.rs#L118) · [前台同步分次读](../src/api/im_client/session_watchers.rs#L109) · [Guard](../src/runtime/session_guard.rs#L14) | 用例多次寻找“当前账号”，生命周期与链接代际混杂。入口捕获一次账号 lease，跨 await 传原 lease。单飞键按世代和同步目标，故障试验覆盖同用户重登。 |
| A04 · P1 · 已确认事件先于提交 | 实时 MessagePush 深拷贝 durable 子批，先执行通知流水线和 `ReceivedBatch`，再进持久化 worker。若写失败，查询可读不到已发出的事件所含消息，设备送达确认受持久化保护，也有 seq repair。通知 presenter await 在 worker 入队之前。 [实时分支](../src/runtime/dispatcher/dispatch.rs#L93) · [通知发布](../src/application/commands/notification/inbound.rs#L147) · [持久化与 ACK](../src/runtime/dispatcher/mod.rs#L295) · [故障修复](../src/runtime/dispatcher/seq_repair.rs#L46) | 同一种公开事件承载预览与已提交事实。单独标明预览，正式读模型通知在事务提交后发出。保留独立的已提交扩展 tap，验证写失败和无第二帧触发时的恢复。 |
| A05 · P1 · 已确认越层及模型/能力混用 | Builder 手工联接队列、sync、HTTP 和约十类句柄，`prepare` 又重建。IMClient 还补发件箱、修会话身份、直接写资料及成员投影并发事件。 [Builder](../src/api/builder.rs#L516) · [发件箱与资料](../src/api/im_client.rs#L747) · [成员投影](../src/api/im_client.rs#L919) | 缺少设备组装、账号装配和会话用例三个清晰入口。把 wiring 和生命周期下沉，将资料提交归单一应用入口，Facade 只转发。 |
| A06 · P1 · 已确认插件平台执行越界 | `CapabilityApi` 做目录发现、缓存、HTTP/gRPC、卡片状态写本地消息及推 UI。`plugin_page`、`plugin_command`、Bundle 运行授权、审查动作、续接及宿主调用。支付识别 order、取 provider、收 host proof、用一次性 ticket 执行后续动作。变更插件平台会动到核心消息/API 及相关绑定。 [卡片写入](../src/api/modules/capability.rs#L675) · [页面续接](../src/api/modules/capability_page.rs#L441) · [命令账本](../src/api/modules/plugin_command.rs#L141) · [支付执行](../src/api/modules/capability_native.rs#L684) · [Bundle](../src/api/modules/plugin_bundle.rs#L208) | 将插件协议适配误当通用 Capability。整体迁至插件客户端运行时，商业流程交给组合层。保留授权、来源限制、ABI、命令幂等和版本规则，并以通用扩展分区及提交 API 替换核心仓储写入。 |
| A07 · P1 · 已确认业务语义在 Core | 会话入口 `get_or_create` 在参数声明为查询式命名时可创建本地会话。`get_or_create_group_by_user_ids` 触达按用户集合建会话、默认 owner/member、HTTP/协议 ensure，失败后遗留消息携 roster 的建群策略。消息构建有投票、任务、日程工厂。 [会话入口](../src/api/modules/conversation.rs#L74) · [角色、回退规则](../src/application/commands/conversation/command.rs#L255) · [构建工厂](../src/api/modules/message_build.rs#L443) · [发送路由](../src/application/commands/message/draft_routing.rs) | 基本会话拓扑与业务建群共享入口，产品模板用 Core 消息工厂发布。Core 保留 direct/channel 等身份、成员快照和通用发件规则，产品 SDK 执行建群、角色、超大 roster 策略与产品内容渲染。 |
| A08 · P1 · 已确认公开面绕过用例 | `stores()/stores_async()` 暴露读写仓储，`bus()` 暴露可 publish 的同一个总线，`http_client()` / `http_request_context()`、`connection_runtime` 与 prelude 多个实现类型可到达。直接写库或 publish 绕过世代与投影合同。SQLite/IndexedDB 适配器确实需要端口，普通宿主无需同等权限。 [存储](../src/api/im_client.rs#L868) · [事件](../src/api/im_client/facades.rs#L239) · [HTTP / 连通性](../src/api/im_client/link_api.rs#L135) · [导出](../src/lib.rs#L240) | 公开 facade 同时承担应用入口、扩展 SDK 和适配器开发入口。三种权限分开，规范扩展 context 的写入和 HTTP 租约，适配端口进入 opt-in 模块。 |
| A09 · P1 · 已确认 CQRS 执行边界不完整 | MessageMutationUseCase 持 `PacketSender` 并构造 wire 操作。同步应用的解码直接使用 wire 类型。`application` 有 `StoreProvider`，反过来 provider 调用 application 的资料/成员投影。EventBus 又依赖 sync 上下文、middleware，形成模块组的相互依赖。 [消息 mutation](../src/application/commands/message/mutation.rs#L17) · [同步解码](../src/application/commands/sync/decoding.rs) · [存储反向](../src/infrastructure/persistence/db.rs#L75) · [事件上下文](../src/events/types.rs#L6) | 具体实现、行为端口、标量类型位置混杂。抽只用于真实变化点的 typed port，投影调用由 application 组织，`SyncNotice` 携公开状态字段，wire 转换落到协议 adapter。 |
| A10 · P1 · 已确认状态语义重叠 | `send/send_with_media_progress/send_no_oss/send_bound` 均返回 `SendAck`，可靠队列成功时 `result: None` 仅表示提交本地。等待确认使用事件+本地行，协议还有快速接收和持久接收。调用方直接判 Ack 易得出错误的送达结论。 [Facade 文档](../src/api/modules/message.rs#L157) · [等待](../src/application/commands/message/send.rs#L79) · [协议判断](../src/infrastructure/protocol/send_ack.rs#L26) · [终态提交](../src/runtime/reliable_queue/actor.rs#L1619) | wire DTO 被用作 API 收据。统一为本地 `SendReceipt`，观察服务端确认采用 typed `DeliveryState`。保留持久化、重试、合并算法。 |
| A11 · P1 · 已确认查询/命令易用性分裂 | Home 同时从 `IMClient`、`ConversationApi` 进入，分别可能请求网络和组合本地视图。会话同时有 list/raw/page/View，消息同时有 key/id/raw/search，字段和新鲜度难预测。已读命令先 CAS 写入意图，之后仍 await 发回执。加远端延迟可扩大命令返回时间。 [Home](../src/api/im_client/sync_api.rs#L65) · [会话入口](../src/api/modules/conversation.rs#L109) · [消息查询](../src/api/modules/message.rs#L554) · [已读提交](../src/application/commands/conversation/command.rs#L332) | 产品便捷接口、投影接口和维护后台任务混在一组。以本地 list/get + 带 revision 的 view 为主，将预取、回执发送、历史补拉和 freshness 放应用/调度策略。 |
| A12 · P2 · 已确认复制和排队，影响待测 | typed EventBus 对匹配接收者调用 `event.clone()`，raw 则懒构建一份 Arc。native callback 共用进程级队列，慢监听器占用同一 worker，满时丢并做恢复标记。WASM 回调路径使用 `spawn_background`。大批、序列化并发或慢回调会改变 p99。 [typed/raw fanout](../src/events/event_bus.rs#L321) · [native/wasm 队列](../src/events/event_bus/dispatch.rs#L26) | 先优化批对象共享和消费隔离，保留有界与恢复机制。外部消费者只拿共享只读 envelope 或绑定序列化结果。 |
| A13 · P2 · 已确认存储 fallback 语义差异，跨标签风险待证 | `StoreProvider::user_profiles_or_memory` 与 writer fallback 各自新建空内存库，缺少任一端口的自定义 provider 不保证资料读写一致。IndexedDB 支持 optional `commitProjection`，还需核对 host 缺失分支、外部更新和缓存刷新。 [资料 fallback](../src/infrastructure/persistence/db.rs#L56) · [IndexedDB 投影](../storage/indexeddb/src/provider.rs#L1279) · [宿主事务](../storage/indexeddb/src/host.rs#L373) | 启动未统一协商存储能力。装配时确定唯一资料读写对，事务能力作为耐久模式必需合同。记录易失/限额，测试两页并发和事务拒绝。 |
| A14 · P2 · 已确认边界与分派冗余 | 同一账号能力列表在 inner、Core `ArcSwapOption<ConnectedApis>`、shared `SessionSlot` 多份表示。同步 accessor 有 `try_read` 路径，async 有 fallback。消息 builder、RichDoc、RTC 个别绑定请求经过 Value 规范化后再转 JSON。 [Core 快照](../src/api/im_client.rs#L153) · [绑定缓存](../bindings/shared/src/session.rs#L158) · [绑定规范化](../bindings/shared/src/invoke.rs#L67) | 同一会话证书和同一操作在多层重建。绑定保留 ABI 与自有资源状态，直接从 Core 获取一次 lease。契约生成 typed decode，二进制保持专用流。 |
| A15 · P2 · 已确认检查盲区 | 当前门禁 94 个报告命中，51 个入口纯度、17 个公开面、8 个 wire-leak。边界测试检查目录和若干路径，脚本按字面模式扫描，0 个 layering 命中仍可观察到 A09。`api-ratio` 仅描述体量，当前 14.86% 无命中。 [入口规则](../../scripts/check-standards-arch.mjs#L172) · [层结构测试](../tests/architecture_boundary_test.rs#L431) · [插件依赖测试](../tests/architecture_boundary_test.rs#L568) | 以命名和文本作为结构代理。对导出图、生产 Cargo 依赖、真实调用与事务顺序增加机器可验证的反例。 |
| A16 · P1 · 已确认写入分段，故障结果待验证 | 撤回、编辑先发送远端操作，再更新本地行和会话摘要，最后发布。远端若已经应用而本地写或摘要更新失败，调用者收到错误，老读模型可暂留旧内容。当前项目明确让此类操作绕开发件箱。 [撤回和编辑](../src/application/commands/message/mutation.rs#L143) · [发送 adapter](../src/infrastructure/protocol/packet_sender.rs#L164) · [当前语义](../README.md#L245) | 传输提交、应用确认和本地投影各有故障窗口。按操作定义 accepted/timeout/unknown，使用稳定 operation key 和目标版本查证。优先保留在线命令合同与同步收敛，具备服务端幂等后才支持离线可重试编辑。 |
| A17 · P1 · 已执行的基线失败 | 两项 send failure 测试的期望值缺少实际输出的 `kind: rejected`，timeline golden 的 `unreadState.maxSeq` 与当前投影不一致。架构测试使用旧包名，并用 `bus.publish(` 文本判定 watcher 存活行为。 [ACK 测试](../src/infrastructure/protocol/send_ack.rs#L257) · [Timeline 测试](../src/runtime/view/window_tests.rs#L581) · [Watch 与包名测试](../tests/architecture_boundary_test.rs#L1164) | 契约 fixture 与实现需联合裁决，结构 guard 对可取消 watcher 的生命周期表达有偏差。基线将 wire/生成漂移与实际业务缺陷分别处理，运行断言验证 Drop 后确实退出。 |

### 3.1 Rust、异步与性能证据

| 分类 | 审计结果与验证边界 |
| --- | --- |
| 已确认 | `CurrentUserIdStore = Arc<RwLock<String>>`，发送应用先读并克隆用户，Facade guard 也捕获值。`WeakIMClient` 拆成多个 weak 字段。`MediaApi` 在入口注册 active upload、包装中止及进度。当前 `run` 已绑定世代通知，100ms 轮询属于仅有 user store 的回退路径。真实复制包括实时 durable 子批、typed event 克隆、特定 JSON 操作二次编码。 [User store](../src/domain/session_state.rs#L39) · [Guard](../src/runtime/session_guard.rs#L105) · [Weak](../src/api/im_client.rs#L171) · [Media upload](../src/api/modules/media.rs#L121) |
| 已确认 | runtime 已有有界 mpsc、任务 epoch/weak 退出和 LinkFuture native Send/WASM local 区分。`BackgroundTask` 有取消和完成状态，持有方式影响关停可观察性。C 运行时单独处理 Tokio worker 和栈，`.cargo/config.toml` 设置 `RUST_MIN_STACK=8388608` 并记录调试栈过深。 [入站 worker](../src/runtime/dispatcher/mod.rs#L314) · [发送 actor](../src/runtime/reliable_queue/actor.rs#L325) · [LinkFuture](../src/runtime/link/driver.rs#L15) · [BackgroundTask](../src/infrastructure/util/background.rs#L20) · [构建配置](../.cargo/config.toml#L8) |
| 静态风险 | 安全存储/插件 callback 慢时入口锁队头阻塞，长期运行会话撤销、背压堆积、宿主网络请求继续返回时需检查世代。Native 独立事件线程和 Web 单线程的长任务成因不同。上传取消与未来被 drop 后底层任务是否停止，按 adapter 验证。当前既有取消与任务控制是迁移的复用基础。 [Token watcher](../src/api/im_client/session_watchers.rs#L461) · [回调实现](../src/events/event_bus/dispatch.rs#L51) · [媒体传输接口](../src/infrastructure/platform/ports/media.rs#L297) |
| 待 Benchmark | Arc 原子计数、trait/vtable、Box future、锁等待、投影视窗复制各占多少 CPU 与分配尚不明确。`cargo tree`、各平台 release 链接产物和 profile 才能判定二进制收益。优先测整批拷贝和 JSON/JS 字节边界，再决定是否替换本地 trait 和泛型。 |
| 依赖与目标 | Core 默认 feature 集为空，但显式依赖插件协议、通知规则、transport WebSocket/压缩/加密、protobuf、RichDoc Markdown 等。原生依赖无条件纳入 tonic/reqwest 等，HTML/E2EE/QUIC 独立特性，WASM 选择 JS I/O。SQLite feature 主要指向测试 fixture，生产 opener 由宿主提供。缩小契约后复核 native gRPC 路径及插件协议依赖，对各目标单独记录 Cargo feature 归因。 [依赖与 features](../Cargo.toml#L79) · [WASM Cargo](../bindings/wasm/Cargo.toml#L12) |

## 4. 产品边界及 DDD / CQRS

| 能力 | 目标归属 | SDK 读写语义 |
| --- | --- | --- |
| 消息、编辑、撤回、删除、反应、引用、转发、已读回执 | Core 应用用例，领域校验和幂等身份。远端授权由服务器决定 | 写接受状态与服务器最终状态有类型。查询按统一 `MessageKey` 和可见性规则。扩展卡片转发资格由内容策略注册 |
| 会话、成员、基础资料 | Core 管通用会话身份、成员展示快照、会话本地设置、未读、搜索与同步。好友、群 CRUD/治理/角色、产品关系和个性化门户归 IM SDK | `find_direct` 为本地查询，创建属于显式命令。成员和基础资料提供本地投影与受控 resolver。业务提供资料时通过幂等 patch |
| 连接、同步、通知 | Core 维护设备连接、认证、重连、缺口补齐、位置和状态。通用通知投递、去重及 push 元数据可复用，模板、文案和业务路由归产品 | 设备状态、账号本地准备、链路已鉴权和初步收敛分别表达。可主动请求收敛并观察进度，SDK 无需编排子同步调用 |
| 媒体 | Core 服务与命令负责上传恢复、访问授权、缓存、下载、引用校验和取消。宿主提供字节源、sink、转码、系统相册和权限 | 用统一 Source、Destination、TransferHandle。以引用授权访问附件，原生文件位置留在适配器，进度按 transfer ID |
| 插件、自定义消息、HTTP | Core 提供内容 codec、命名空间、受限上下文、分区数据、通用宿主注册、middleware 和已提交订阅。插件运行时实现目录、页面/卡片、bundle、consent UI、文件动作及命令账本。商业组合层拥有支付/确认，RTC、钱包、客服归业务或插件 | typed Core 能力与扩展操作各有契约。Core 传回 namespace + schema/version + opaque content。扩展 HTTP 经命名路由、权限与 origin 绑定 |

采用 **轻量 CQRS**。写用例更新一个账号数据集的事务状态，读用例拿只读仓储接口并组装读模型。视图增量和持久化表可复用成熟实现。命令以行为命名，路由指向现有用例对象的方法。一个模块保留少量具体结构和可内联纯函数。跨账号、消息与会话的事情由会话装配和少数应用用例显式协调。提交产生事实，事件总线负责传递及过载恢复。查询按照 `local / local-revalidate / remote` 指定来源，revalidate 把工作交给 runtime 应用命令，查询对象不持 writer。使用现有 repo reader/writer、OutgoingSendStore 与可靠发送端口，平行读写库和通用 command bus 对当前数据流没有验收收益。 [仓储契约](../src/domain/repository/pending_send_repository.rs#L73) · [应用分层规范](../../docs/standards/layout.md#41-入口层与目录客户端) · [新鲜度规范](../../docs/standards/layout.md#42-读路径与数据新鲜度r)

五类模型按真实边界处理。SDK 请求是明确允许的字段，领域装入类型化 `AccountScope`、`MessageKey`、`Sequence` 和状态，读模型提供稳定字段，SQLite/IndexedDB map 到行模型，协议 adapter 负责 proto 枚举、oneof 与版本迁移。纯标识和值对象可共用，避免为每层复制等价类型。对 rich content、平台文件句柄、proto 与个人本地状态保留真实的转换边界。现存 `CoreSdkError` 可延续统一传播，外部只暴露稳定 `code / message / retry / details`，保留内部链路 cause 和 tracing。`SessionEnded`、`TimedOut`、`OutcomeUnknown`、`Unsupported`、`StorageFailed` 用稳定类型表达，`None` 表示查无数据，平台只负责映射并保留错误码。 [现有错误](../src/error.rs#L13) · [公开枚举](../src/lib.rs#L123) · [消息 proto 映射](../src/domain/message/model.rs#L388)

## 5. 备选方案和选择

| 方案 | 开发体验与维护 | 性能及生命周期 | 扩展及长期成本 | 适用条件 |
| --- | --- | --- | --- | --- |
| A. 下沉会话与用例编排，保留当前 facade 装配和插件合仓 | 本地 diff 小，上线快。调用方继续面对重复访问路径和能力重叠 | 可缩小持锁范围。双重会话表示和大量入口留存 | 插件/核心共享发布节奏，对 Core 业务中立帮助有限 | 适合作为第一阶段的机械迁移或单风险止血 |
| **B. 单 crate、轻量 Facade、会话 runtime、可选宿主执行** | 有一致 Rust 调用模式，生成契约直接对应一个用例。移动逻辑优先于重写，跨仓插件迁移需要专项验收 | 生命周期与任务取消可以在同一处证明，热路径仍为具体调用、现有 actor 和整批提交 | 插件/存储/网络有真实扩展点，边界可通过门禁守住。保持工程成本可控 | **推荐**。可同时解决 A01–A11，现有目录与规范接受 |
| C. 把每个能力拆成独立 crate，命令统一消息总线或全 actor | 编译边界强。消息与会话屡次跨 crate/队列，增加类型、跨 crate 版本及测试矩阵 | 若任务隔离需求明确可局部获益。全面入队将本地查询也引入调度与复制 | 团队和发布需有独立能力规模，过早拆分会把投影/会话事务抬高为跨 crate 协议 | 仅在测量出独立编译收益或出现独立发布与真实替换需求时重新评估 |

关键选择均有替代方案。会话转换可用单个 actor 或短临界区状态机，优先短临界区 + generation，因为生命周期调用低频且 SDK 可直接读快照，串行协调的范围可明确测试。入站可全部等待提交或双阶段发事件，优先已提交主流 + 可选预览，因为既有低延迟目标明确且外部可靠消费需要确定语义。存储可用一个全量 repo 或细粒度表 repo。保留现有读写 port，增加或收拢少量跨记录原子提交操作即可。外部可用完全泛型或 dyn，选择动态分发用于宿主/适配器真实替换，Core 应用与调度用具体类型。 [现有 bounded worker](../src/runtime/dispatcher/mod.rs#L319) · [现有原子发送端口](../src/domain/repository/pending_send_repository.rs#L73)

## 6. 目标结构与运行合同

```mermaid
flowchart TD
  SDK["应用 SDK · Web / Android / iOS / Flutter / Tauri / HarmonyOS"]
  Host["可选插件宿主 / 商业组合"]
  L1["bindings · 生成分派和 ABI"]
  Api["api · 客户端与会话能力句柄"]
  Runtime["runtime · 设备/账号装配、链路、队列、同步调度、视图窗口"]
  App["application · 命令、查询、入站和重放应用"]
  Domain["domain · 通用模型、不变量、仓储与行为端口"]
  Ext["extension · 命名空间、作用域上下文、Hooks"]
  Events["events · 有界发布、过滤、失步恢复"]
  Adapters["infrastructure · Wire / HTTP / media / platform"]
  Stores["现有 SQLite、IndexedDB、Memory 适配"]
  SDK --> L1 --> Api
  SDK -->|"Rust 客户端"| Api
  Host -->|"受限公开 SPI"| Ext
  Api --> Runtime & App
  Runtime --> App & Domain & Events & Adapters
  App --> Domain
  App -->|"提交结果与事件契约"| Events
  Runtime -->|"注入 scoped 服务"| Ext
  Adapters -->|"实现端口"| Domain
  Stores -->|"实现存储合同"| Domain
```

| 目录 | 拥有的职责与依赖约束 |
| --- | --- |
| `api/` | 公共类型入口、参数边界校验、取得设备或账号句柄、委托一个用例、映射返回值。只依赖具体 service/runtime 入口及公开 contract，入口不持业务锁、执行 IO、起任务或操作 raw packet。 |
| `application/{commands,queries}/` | 写命令含消息/会话、媒体、资料、入站收敛、读位点意图与同步应用。查询含 message/conversation/people/presence/view 的读模型与来源。应用持 domain reader/writer 及必要行为端口，避免持全量 Engine 或 StoreProvider。 |
| `domain/` | ID 与版本、会话身份和可见性、发送/复用/校验、未读/顺序/覆盖、通用内容、仓储端口。不做 IO。端口只为已存在的存储、消息提交和可替换 IO。 |
| `runtime/` | `assembler` 设备与账号装配，`session` 会话转换、凭据续期和任务组，`link` 连接状态/epoch，`reliable_queue` 发件箱，`dispatcher` 入站调度，`sync` 同步调度、分页预算和补拉，`view` 视图窗口所有权，`push` 宿主投递回执生命周期。 |
| `infrastructure/` | 网络、协议、媒体 IO、文件、平台执行器、适配器及映射。Adapter 实现应用或领域端口，避免反向代理完整应用用例。存储、媒体、网络可单独替换，平台差异在这里和绑定。 |
| `events/`、`extension/` | EventBus 传递只读事实和失步通知，发布权归 runtime/application。扩展模块提供声明、注册、可撤销 context、分区和内容/事件契约。扩展内部使用窄端口，避免直接引用 runtime 的全量服务。 |
| 根 `lib.rs` 与外部 | `lib.rs` 只明确重导出稳定 client/model/event、独立 `spi` 与 `storage` 适配合约。现有绑定/存储 crate 保留。公共模型走一个 canonical 路径，内部模块 crate-private。 |

```text
src/
  api/                       builder, session, message, conversation, media, view, presence, events
  application/
    commands/                message/, conversation/, media/, profile/, inbound/, sync/
    queries/                 message/, conversation/, people/, presence, timeline/
  domain/                    message/, conversation/, content/, media/, sync/, repository/
  runtime/                   assembler/, session/, link/, reliable_queue/, dispatcher/,
                             sync/, view/, push/
  infrastructure/            protocol/, wire/, persistence/, platform/, transport/
  events/                    event contract, filter, dispatch, subscription
  extension/                 registration, records, codecs, hooks, committed contracts
bindings/contract → xtask → bindings/{shared,c,wasm,tauri} → 平台 Core SDK
storage/{sqlite,sqlite-im,indexeddb}
插件宿主与商业组合 → Core SPI
```

### 6.1 状态和资源所有权

| 范围 | 持有者、释放动作与竞态约束 |
| --- | --- |
| 设备 | 单个 `Arc<DeviceRuntime>`，持配置、端点目录、宿主网络信号、设备 push 注册和当前账号的发布槽。设备快照是只读可复制的轻量数据。后台回调只持必要的 weak 或可撤销句柄。 |
| 账号 | `SessionRuntime` 持不可变 `AccountScope { application, tenant, user }`、单调 generation、存储、endpoint/credential lease、服务和任务组。准备候选时先完成必需修复、outbox 校验与装配。发布只改设备状态及 Arc 指针，随后供平台订阅。需写入的扩展迁移按注册契约分清必需与 best effort。 |
| 链路 | `LinkEpoch` 归 supervisor。同账号重连、显式链路断开或换网可提升 link epoch，Prepared session、查询/发件箱和 scope 保持可用。远端请求与发送结果在适用处校验 link epoch。socket 被终态撤权时由设备状态机撤销账号 lease。 |
| 登出 / 关闭 | 退休 scope、撤销凭证和授权 ctx、停止账户工作、停止生成新事件。退役后仅关闭旧资源，使用旧 scope 的 teardown lease 清理设备注册及安全存储。发送 actor 已提交的本地事实可在下次同账号恢复。等待 scoped 任务以超时有界，记录未退出任务。阻塞 IO 由 host adapter 取消或按 scope 避免新账号接收结果。 |

会话状态迁移为 `Empty → Preparing → Prepared → Ending → Empty`。Account A 切到 B 时撤销 A 的可见 lease，B 候选失败后回到 Empty。重叠准备采用最后一次有效操作令牌提交，较早候选只清理自身资源。连接模型单独表示 `Offline / Connecting / Authenticated / Backoff / Parked / Rejected`，业务可用性由 `SyncProgress` 的初次收敛字段表达。快照和 lease 必须来自同一个状态，避免依次取 user、engine、client context。选择 generation + 可取消等待来终止读取。在事务或外部操作已经进入不可安全取消阶段时，用 scope 绑定写入和结果归属，调用者通过稳定 ID 查询最终结果。

队列、链接和视图继续采用各自已有 actor/worker。任务由设备或账号 task group 持有，先取消后等待，存储和宿主调用在锁外执行，调用完成重新验证 lease。单飞 key 使用 scope generation + 目标，会话内再按目标去重，启动与 foreground convergence 共用调度器。同步页按预算公平排队，用户可见会话优先，后台转低并发并允许让出。Web 使用本地 executor 和已选的 JS adapters，native 使用 Send futures。能力 service 内部优先借用或转移所有权，FFI/WASM 把真正跨线程/GC 的数据变成 owned 并约束大小。Arc 仅用于真实共享。定时器、Clock 和 spawn 复用现有桥接点。

### 6.2 提交、持久化与订阅

- **消息发送**。稳定 `ClientMessageId` 与已提交的 message + conversation projection + pending 属同一账号事务。保留 SQLite/IndexedDB/Memory 已有的原子 admit 和 complete，重试复用 ID。快 ACK 可以更新进度，只有契约认可的 durable ACK 或可证明同一事实的同步/回推才能完成持久态。取消上传与取消发件箱等待相互独立，等待超时保留已提交的本地命令。未知远端结果通过状态或同步查证。 [发送端口](../src/domain/repository/pending_send_repository.rs#L73) · [SQLite 原子写](../storage/sqlite-im/src/repos/message_repo/writer.rs#L320) · [IndexedDB 原子写](../storage/indexeddb/src/host.rs#L290)
- **消息与事件同步**。已持久化消息、应用完成的领域事件、会话游标和全局游标的更新规则分别定义。按 scope 与 id/version/seq 去重，区分消息序号、关键事件序号和扩展流 offset。投影及 coverage 可原子提交时一起提交，必须分事务的 cursor 只在前置事实耐久后推进，允许掉电重放同页。保留 gap、visibility floor、墓碑、撤回/编辑的覆盖证明与快照回退。多设备读位点只单调推进，最终未读由服务器水位和本地 pending 合并。 [Sync adapter](../src/runtime/sync/adapter.rs#L1030) · [核心事件应用](../src/application/commands/sync/event_applier.rs#L35) · [覆盖](../src/application/commands/sync/coverage.rs)
- **在线消息操作**。撤回、编辑和对全员删除按远端授权执行。定义幂等键和已确认版本，分类远端明确拒绝、网络未送达、结果未知和本地投影失败。保留现有校验、同步重放与重新计算摘要。能证明事务语义时原子应用本地消息与摘要，其他场景使用可重放的修复意图。结果未知通过同步/查询确认。 [现有 mutation](../src/application/commands/message/mutation.rs#L143)
- **读位点**。现有 CAS 投影持久化 unread + intent，抬升成功要求是本地事务。由 session worker 合并同会话 read intent、重试发送，服务器 confirmed 达到目标方清除意图。网络失败继续保留同步。刷新读状态既遵守本地可见性也处理远端更高水位。 [现有读命令](../src/application/commands/conversation/command.rs#L332) · [读回执适配](../src/runtime/sync/adapter.rs#L612)
- **订阅**。统一 `subscribe(EventFilter, delivery)` 与可撤销 `Subscription`。事件 envelope 携带 scope、session generation、local revision 和 facts，聊天视图用 `view_id/revision` 支持 snapshot + diff。lag 发 `ResyncRequired`，老 revision 作废，调用者重新取快照。避免单个监听器阻塞其他订阅。收件人有序事实、latest-only 状态和媒体进度分别使用有界 batch、watch 或 coalesce 策略，使用 `Arc<[T]>` 兼容 Rust 内部共享。可选 `PreviewBatch` 带临时 key，commit 后替换，失败/退休/失步即回滚或重读。原 `ReceivedBatch` 的时间合同在同一迁移明确改为已提交。扩展消费者若要求跨进程漏读可补，从自身 checkpoint 和提交数据拉取，进程内订阅只负责唤醒。 [事件接收器](../src/events/event_bus/receivers.rs) · [已提交投影通知](../src/events/event_bus.rs#L706) · [视图应用状态](../src/application/queries/timeline_view_state.rs#L76)
- **账户存储**。公开 adapter 接口提供 `open(AccountScope)`，支持 `Durable` 与显式 `Volatile`。启动校验所需的事务和读写对，明确 search/index 或 media cache 选配。保留 SQLite 账号路径、现有 SQL 事务和加密开库。IndexedDB 宿主同样原子提交，异步取消后允许正在提交的作用域内事务完成。多标签页若支持同 scope 写要求共同事务 CAS、缓存版本与失步重读，否则由 host 只允许单 writer，其余明确只读或返回占用状态。 [SQLite account opener](../storage/sqlite-im/src/lib.rs#L52) · [IndexedDB commit projection](../storage/indexeddb/src/provider.rs#L1279)

## 7. 推荐 API 与扩展合同

以下为签名示意，完整字段在设计批准后先写 `bindings/contract`。用同一操作名、语义和 SDK 类型贯穿 Rust、L1 以及各端。普通应用拿稳定 facade，扩展包以命名空间申请权限，存储/平台适配者 opt in 到端口。查看底层传输状态用只读 diagnostics，维护或测试访问通过内部模块。

```rust
// 稳定消费面。所有 session 句柄绑定同一 AccountScope 与 generation。
let core = IMClient::builder(core_config)
    .account_store(sqlite_opener)
    .auth(AuthMode::Host(auth_provider))
    .build()?;
let session = core.prepare(account).await?;
let events = session.events().subscribe(EventFilter::messages(), Delivery::Committed)?;
let local = session.views().open_conversations(ConversationListQuery::default()).await?;
core.connect(&session).await?; // 防止准备和连接之间换号。
let receipt = session.messages().send(SendMessage {
    conversation_id,
    content: Content::text("你好"),
    client_message_id: None, // 首次提交可由 Core 生成。重试复用返回的 ID。
    attachments: vec![],
}).await?;
let delivery = session.messages()
    .await_delivery(&receipt.key, deadline).await?;
session.views().close(local.id).await?;
drop(events); // L1 提供等价的 unsubscribe/release。
core.logout().await?;
core.close().await?;
```

`core.login(account)` 可作为 `prepare + connect(&session)` 的单一便捷组合，建议普通 SDK 默认使用。`disconnect` 只结束链接，允许离线读、排队和重新 connect。`close` 幂等释放设备，`logout` 还撤销旧账号凭据与 session。默认 send 在本地快照具备持久化意图后返回。待上传消息一起持久登记 upload intent，旧实现中前置上传和 draft 保留由同一命令协调，上传耗尽可查询媒体失败后重试。没有任何宿主媒体 provider 时，返回可判断的 unsupported 或缺 capability，生命周期和纯消息仍可使用。

| 稳定面 | 主入口与合同 |
| --- | --- |
| `client` | `build / prepare / connect / login / disconnect / logout / close`，`session()` 与设备状态。切换接入点、前后台及可用网络由宿主调用，设备配置与登录凭据独立。 |
| `messages` | `send / edit / recall / delete / react / forward`，`get(MessageKey)`、分页 history/search、`delivery_state / await_delivery`。`send` 返回 `SendReceipt { key, accepted_at }`，`DeliveryState` 区分 queued、sending、accepted、confirmed、failed 与未知。typed request 可以携 upload progress observer 或持久 transfer key。 |
| `conversations / people` | `get / list / find_direct / open_direct / update_settings / mark_read / update_draft / clear_history`。`people` 提供按 UserId 的基础资料、按会话 key 的成员快照。命令提交、查询分页及远端授权单独表达。 |
| `views / sync` | `open_timeline / open_conversations / page / snapshot / close`。历史分页使用同一 cursor 与 visibility 合同。Advanced sync 只需 `request(SyncTarget, SyncReason)` 与状态观察，详细页/水位内部管理。 |
| `media` | `upload(MediaSource, UploadOptions)`、`download(MediaRef, Destination, DownloadOptions)`、`resolve(MediaRef, AccessOptions)`，取消用 transfer handle，缓存策略属宿主配置或受控维护 API。 |
| `events / diagnostics` | 结构化筛选、批、最新状态及 resync，跨平台统一 unsubscribe。诊断只读、敏感字段脱敏，不暴露 access token、仓储内容、原始用户凭据或 IO 类型。 |

读接口为契约记录每项的授权作用域、请求/返回 schema、`source`、失败码、超时、取消、分页策略和观测事件。`messages.get/list/search`、会话列表和视图快照为 local。`people.profile` 可 local-revalidate 并由 runtime 发更新通知，通常由同步管。Presence 查询当前在线状态和临时 URL 等没有本地投影的操作声明 remote。会话创建是显式命令。已有的本地列表、分段覆盖和视图 delta 继续复用。

```rust
// 高级扩展面，权限由注册声明和当前 session 的 lease 共同限制。
// 实现既有 SdkExtension 时使用这些窄上下文能力。
let ctx = session.extensions().context(my_namespace)?;
ctx.records().commit(rows, checkpoints).await?;
ctx.events().subscribe_committed(CommitFilter::messages())?;
ctx.http().execute(NamedRequest::post("catalog", "/items/query", body)).await?;
// 对已提交的扩展内容追加经授权的状态投影，按实体和版本防重放。
ctx.content().apply_namespace_patch(message_key, patch, expected_version).await?;

// crate-private 应用入口，有明确的 IO 端口和一次捕获的 actor scope。
impl MessageCommands {
    async fn submit(&self, actor: &SessionLease, cmd: SendMessage)
        -> Result<SendReceipt> { /* 校验、准备意图并原子入队 */ }
}
impl MessageQueries {
    async fn page(&self, actor: &SessionLease, query: HistoryQuery)
        -> Result<Page<MessageView>> { /* 只读本地投影 */ }
}
```

扩展沿用 `SdkExtension`、声明式 partition、ContentCodec、认证域隔离和 committed tap，迁移时用 mode/version/operation ID 区分 `decode / before_send / after_commit`。Before hook 有超时、体积上限及明确拒绝语义，观察 hook 不改变已写结果。生产仅宿主注册路由，session credential 要求 trustSession 且绑定 origin，delegated/host/none 按 route 选择，动态路由与 endpoint group 一起版本化。插件用自己的协议校验、授权和幂等账本。Core domain 不持支付/会话角色等 schema。平台包装 Promise/async/Result、生命周期、原生文件句柄、事件线程和错误，不自行实现收敛、重试或 push 业务决策。 [现有扩展声明](../src/extension/mod.rs) · [路由](../src/infrastructure/transport/http/router.rs) · [凭据租约](../src/infrastructure/transport/http/credential_scope.rs) · [工作区 HTTP 合同](../../docs/standards/contracts.md)

## 8. 改造前后的调用链

### 8.0 当前三个关键时序

```mermaid
sequenceDiagram
  participant S as SDK / L1
  participant F as IMClient / Facades
  participant A as Use Cases / Dispatcher
  participant R as Link / Worker / Outbox
  participant D as Account Store
  participant E as EventBus
  alt local prepare and login
    S->>F: prepare / login
    F->>D: open stores
    F->>R: build child engine
    F->>F: publish facade snapshot and attach push inbox
    F->>D: repair identity and recover outbox
    F->>R: optionally start link
    F-->>S: handles or error
  else reliable send
    S->>F: build then send
    F->>A: guard, build with optional upload
    A->>R: enqueue
    R->>D: write message and pending
    R-->>S: wire SendAck shape, empty result
    R->>R: send, retry and apply gateway ACK
    R->>D: complete outbox
    R-->>E: SendAck / SendFailed
  else realtime message push
    R->>A: typed MessagePush
    A-->>E: ReceivedBatch before storage
    A->>R: submit persistence job
    R->>D: apply batch and repair sequences
    R->>R: send delivery ACK after success
  end
```

### 8.1 准备、登录与切号

当前 `Core SDK → shared/L1 → IMClient::prepare/login → prepare_session → logout_for_login → AccountStoreOpener → 子 IMClientBuilder → SdkEngine → 替换 inner、生成 ConnectedApis 与绑定 push → 修复身份和 outbox → 可选 connect_internal → watchers / LinkSupervisor → ConnectedApis`。失败在身份修复/恢复时发生，调用已返回错误，但账号已经发布。显式 disconnect 又提升相同 generation 并清凭据。 [准备和连接](../src/api/im_client/session_lifecycle.rs#L377) · [发布](../src/api/im_client/session_lifecycle.rs#L524) · [断开](../src/api/im_client/session_lifecycle.rs#L697)

```mermaid
sequenceDiagram
  participant S as SDK / L1
  participant F as Facade
  participant R as Device/Session Runtime
  participant D as Scoped Store
  participant L as Link Supervisor
  S->>F: prepare(account)
  F->>R: reserve transition generation
  R->>R: retire old account lease and detach public scope
  R->>D: open candidate + validate and recover
  alt open, repair or mandatory migrations fail
    R->>R: close candidate tasks
    R-->>S: typed preparation error, no published candidate
  else candidate ready and transition still current
    R->>R: publish Prepared session in one transition
    R-->>S: Session handle
    S->>F: connect()
    F->>L: start captured session with auth mode
    L-->>S: Authenticated, then SyncProgress
  end
```

### 8.2 本地发送、ACK 与重放

当前 `平台 → shared invoke → MessageBuildApi（读用户、会话路由/内容）→ MessageApi::send* → SessionGuard → MessageSendUseCase（身份、内容、可选媒体）→ ReliableMessageQueue::enqueue → OutgoingSendStore::enqueue_send → ReceivedBatch + 空 result 的 SendAck → writer/PacketSender → gateway → Dispatcher::SendAck → queue apply_ack_and_publish → complete_send → SendAck/SendFailed`。查询确认订阅在读行之前建立以避免竞态。存储失败走终态延时提交，弱网、回推和补拉均能收敛发件箱。 [Facade](../src/api/modules/message.rs#L157) · [发送分派](../src/application/commands/message/send.rs#L151) · [入队](../src/runtime/reliable_queue/actor.rs#L541) · [终态](../src/runtime/reliable_queue/actor.rs#L1619)

```mermaid
sequenceDiagram
  participant U as App / Binding
  participant M as MessageCommands
  participant Q as Scoped Outbox Actor
  participant S as Account Store
  participant G as Gateway
  U->>M: send(content, conversation, optional client ID)
  M->>M: capture lease, validate and build intent
  M->>Q: submit stable clientMessageId
  Q->>S: commit optimistic message, projection and pending
  S-->>Q: committed
  Q-->>U: SendReceipt and local change
  opt attachment transfer
    Q->>Q: resume transfer and update prepared payload
  end
  loop bounded attempts while active
    Q->>G: send wire payload with same ID
    G-->>Q: accepted / permanent rejection / durable confirmation
  end
  Q->>S: complete terminal state and pending removal atomically
  Q-->>U: DeliveryState change
```

默认消息投递的可靠性目标为客户端重试可重复、服务端按幂等键确认、客户端呈现单一事实。网络上无法仅靠客户端严格保证 exactly once。此链路中收到回推或同步证明时，同样调用完成用例，复用去重、乱序和终态 CAS。

### 8.3 接收入站、视图及失步

当前 `Socket → Codec/Downlink → Dispatcher → InboundMessageConverger::prepare → NotificationInboundPipeline::finish_batch → ReceivedBatch → 有界 PersistJob → 写库/投影/seq repair → DeliveryAcks`。增量同步走 `SyncProtocolAdapter → 应用页 / EventApplier → 覆盖与 checkpoint → 发布` 的不同路径，已提交扩展订阅另有 channel。 [实时](../src/runtime/dispatcher/dispatch.rs#L82) · [worker](../src/runtime/dispatcher/mod.rs#L295) · [同步水位](../src/runtime/sync/adapter.rs#L1030) · [视图刷新](../src/runtime/view/refresh.rs)

```mermaid
sequenceDiagram
  participant T as Transport / Sync adapter
  participant R as Dispatcher + Scheduler
  participant A as Inbound Apply
  participant D as Scoped Store
  participant E as EventBus / View Runtime
  T->>R: real-time batch or sync page
  R->>A: generation + typed facts
  opt low latency presentation
    A-->>E: PreviewBatch
  end
  A->>D: commit rows, projection and valid waterline
  alt commit succeeds
    D-->>A: committed facts and revision
    A-->>E: committed change, derive ViewUpdate
    R-->>T: delivery ACK or next page
  else commit fails or lease retired
    A-->>E: invalidate preview, recover if scope still active
    R->>R: retry or resync from persisted cursor
  end
  opt subscriber lag
    E-->>E: ResyncRequired then local snapshot
  end
```

### 8.4 插件生成消息或提交状态

当前 `平台插件操作 → shared dispatch → CapabilityApi → catalog / permission / host / page workflow → operation response → write_plugin_message_state → 消息存储 / 发状态事件`。目标为 `已注册插件命名空间 → 插件 runtime 命令 → 自有协议和授权 → 扩展分区原子写或 scoped content patch → Engine 应用校验同账号、同内容 namespace、expected version → 提交 → generic committed/view 事件`。网络凭证由 scoped HTTP 保持，插件不取得其它命名空间或通用仓储权限。 [当前入口](../src/api/modules/capability.rs#L675) · [页面执行](../src/api/modules/capability_page.rs#L236) · [命令恢复](../src/api/modules/plugin_command.rs#L141) · [扩展记录](../src/extension/records.rs)

```mermaid
sequenceDiagram
  participant U as SDK
  participant P as Plugin runtime
  participant H as Scoped HTTP
  participant C as Extension context
  participant D as Account store
  U->>P: namespaced operation and entity
  P->>P: validate manifest, authorization and operation key
  P->>H: invoke with scoped credential
  H-->>P: operation outcome and version
  P->>C: commit records or apply namespace-owned patch
  C->>D: check generation and expected version, then commit
  C-->>U: committed change or typed conflict
```

## 9. 现有文件处置

按文件族列出目标。迁出或删除入口前先定位生产和测试消费者，和替换在同一变更完成。测试文件随被验证行为移动，结构断言改用新合同。

| 当前文件或模块 | 处置及目标 |
| --- | --- |
| [`src/api/mod.rs`](../src/api/mod.rs)、[`src/lib.rs`](../src/lib.rs) | 保留显式导出，收窄稳定 API、SPI 和适配端口。撤下重复根重导出与 giant prelude 中的内部端口、汇流发布、凭据和实现。 |
| [`builder.rs`](../src/api/builder.rs)、[`lifecycle.rs`](../src/api/lifecycle.rs) | 保留 Builder 和输入契约，组装、批量注册验证进 runtime/assembler，合并设备配置与账号配置 merge。AccountStoreOpener 移至统一 adapter 合同，归一参数为 scope。生产删未绑定 scope 的 direct provided 入口，保留测试 adapter 或显式 scope provider。 |
| [`im_client.rs`](../src/api/im_client.rs)、[`connected_apis.rs`](../src/api/connected_apis.rs)、[`facades.rs`](../src/api/im_client/facades.rs)、[`async_accessors.rs`](../src/api/im_client/async_accessors.rs) | 设备 client 和账号 `Session` 替换散落的 Option/同步异步 accessor。`ConnectedApis`、重复快照和外部 `stores/bus/raw HTTP` 在消费者迁移后删除。资料和成员写进 application/profile。弱引用只指向一个 runtime，复用 guard 和世代信号。 |
| [`session_lifecycle.rs`](../src/api/im_client/session_lifecycle.rs)、[`session_watchers.rs`](../src/api/im_client/session_watchers.rs)、[`refresh_vault.rs`](../src/api/im_client/refresh_vault.rs)、[`token_broker.rs`](../src/api/token_broker.rs) | 会话、鉴权/刷新、任务和 broker 进 runtime/session，安全存储 IO 经 adapter。重复的 account teardown 合并为单一作用域退出。host refresh 仍以 request ID 和过期取消关联。 |
| [`link_api.rs`](../src/api/im_client/link_api.rs)、[`sync_api.rs`](../src/api/im_client/sync_api.rs) | 留设备宿主控制和 scoped sync 请求。启动/重连收敛归 runtime/sync，同步应用归 application/sync。保留深层历史补拉的 coverage 算法，去除 Home 请求返回层上布置任务的职责。 |
| [`notification_api.rs`](../src/api/im_client/notification_api.rs)、[`push_api.rs`](../src/api/im_client/push_api.rs)、[`events.rs`](../src/api/events.rs) | 通用 notification 和 push 规则保留在现有 application/runtime，平台 glue 继续经 port。统一订阅与 event filter，删可表示为 filter 的重复 listen 包装，迁移现有 platform 监听。保留推送 journal、tap、已读抑制与 receipt 恢复。 |
| [`extension_lifecycle.rs`](../src/api/im_client/extension_lifecycle.rs)、[`profile_center.rs`](../src/api/profile_center.rs) | 扩展安装和 scoped access 进 extension/runtime，Core 留通用资料及显示名链。`default_profile_center_actions` 和页面级 summary 组合由 IM SDK 或宿主承担。 |
| [`modules/message.rs`](../src/api/modules/message.rs)、[`message_build.rs`](../src/api/modules/message_build.rs) | 合并 `send*` 为一条写用例，RichDoc/普通文本等复用领域 content builder，构建需读库的部分入写用例。业务模板转扩展，合并 raw/display 访问，仅内部保留协议/调试视图。 |
| [`conversation.rs`](../src/api/modules/conversation.rs)、[`view.rs`](../src/api/modules/view.rs)、[`presence.rs`](../src/api/modules/presence.rs) | 保留薄 Facade 和已有读视图，去掉带写的 get、重复 Home 和相同列表 op。把业务建群/角色及设备管理 UI 置于相应 owner，Core 保留会话成员、通用 presence 和设备会话能力。 |
| [`media.rs`](../src/api/modules/media.rs) | 复用 MediaServicePort、上传恢复、目标/引用解析及缓存。传输控制进 runtime/应用，合并文件、bytes、URI、stream 入口到 typed source，平台专有 path 和手势集中在 adapter。 |
| [`capability.rs`](../src/api/modules/capability.rs)、[`capability_consent.rs`](../src/api/modules/capability_consent.rs)、[`capability_native.rs`](../src/api/modules/capability_native.rs)、[`capability_file_upload.rs`](../src/api/modules/capability_file_upload.rs)、[`capability_host_profile.rs`](../src/api/modules/capability_host_profile.rs) | 从 Engine API 迁出整套宿主编排、manifest/consent 决策、供应商调用和插件文件流程。通用凭据作用域和媒体 port 留 Core。确认、取消和重复提交测试随 owner 移动。 |
| [`capability_page.rs`](../src/api/modules/capability_page.rs)、[`capability_viewer.rs`](../src/api/modules/capability_viewer.rs)、[`capability_entry_availability.rs`](../src/api/modules/capability_entry_availability.rs)、[`page_command.rs`](../src/api/modules/page_command.rs)、[`plugin_command.rs`](../src/api/modules/plugin_command.rs)、[`plugin_bundle.rs`](../src/api/modules/plugin_bundle.rs) | UI/动作、viewer overlay、prefetch、bundle 会话、账本与续接迁插件 runtime。插件事务复用扩展分区。保留处理已持久未知结果的恢复语义。原 Core 插件专用 dispatch 分支随 host L1 的 namespace route 替换。 |
| [`capability_tenant_notices.rs`](../src/api/modules/capability_tenant_notices.rs)、[`runtime/plugin_host`](../src/runtime/plugin_host)、[`runtime/bundle_bridge`](../src/runtime/bundle_bridge)、[`extension/capability`](../src/extension/capability) | 通用租户控制帧、安全路由与带版本唤醒保留。目录失效、事件映射和 Bundle broker 迁插件 runtime。复用 jitter/coalesce 和媒体字节实现，其使用位置随 owner 移动。 |
| [`application/commands`](../src/application/commands)、[`application/queries`](../src/application/queries)、[`runtime/engine.rs`](../src/runtime/engine.rs) | 保留成熟用例。[发送包装](../src/application/commands/send_message.rs) 的可靠队列及 middleware 调用仍在生产发送链，合并进同一提交用例。低层最小仓储的直发分支随公开耐久合同收敛。[旧撤回包装](../src/application/commands/recall_message.rs) 检索只有声明和内部导出，现行撤回走 `MessageMutationUseCase`，在完整 feature 检查后删除空路径。sync policy 和调度归 runtime，页应用和投影留 application。拆 engine 按真实生命周期，保留现有 link/queue actor。 |
| [`db.rs`](../src/infrastructure/persistence/db.rs)、[`storage/`](../storage)、[`events/event_bus.rs`](../src/events/event_bus.rs) | 封装 StoreProvider 组装集合，移除 adapter 回调 application 的桥。保留 memory/SQL/IDB 行为，事务能力用共享合同验收。EventBus 内部统一共享 envelope 和有界分发，公共消费者只读。 |
| [`bindings/shared`](../bindings/shared)、[`bindings/contract`](../bindings/contract)、[`xtask`](../xtask)、各平台绑定 | 保留 ABI 资源和生成机制，消除重复 Facade cache、通用 dispatch 上的业务分支与多次 JSON 解析。先改真源再生成。UniFFI 仍为存档，独立生产绑定有明确需求后另立项目。 |

## 10. 分阶段实施与验收

| 阶段 | 依赖 / 优先级 | 工作与可验证完成标准 |
| --- | --- | --- |
| 0. 基线与契约 | 最先 · P0 | 复现、归类并处理基线失败，记下两仓版本和规范命中。冻结 scope/generation、发送收据、事件、读来源及错误语义。为 A01、A03、A04 建定向 failpoint。验收为基线全绿或对既有失败有独立修复与可审计归属，重构清单可对应行为合同。 |
| 1. 会话与装配 | 0 · P0/P1 | 提取设备/账号 assembler，移动凭据、后台任务与退出。私有候选替换，在网络与安全存储 await 外释放状态锁。验收覆盖同时 prepare、失败后重试、同用户重登、跨 tenant、offline 恢复、改端点、close 后任务退出及旧回调失效。 |
| 2. 读写及提交边界 | 1 · P1 | 保留领域算法，收敛消息 receipt、读位点和入站/同步共用提交结果，明确预览与持久事实。验收为故障注入前后状态匹配，事务失败无正式事件/错水位，重复与乱序仅归并一次，get/list/filter 在 SQLite/IndexedDB/Memory 表现一致。 |
| 3. 插件及业务迁移 | 1 + 扩展权限合同，和 2 可并行至整合点 · P1 | 迁移插件目录/页面/账本/bundle、商务支付和会话治理。替换 Core 卡态写为通用扩展 patch。验收为已运行插件行为、目录授权、scope、文件和命令恢复用例迁移通过，Core 依赖闭包不包含插件平台执行。IM SDK/商业宿主通过公开 contract 构建。 |
| 4. 公共面和绑定 | 2、3 · P1 | Core 稳定 API 与 SPI allowlist，L1 source/versions/errors 定稿，C/WASM/Tauri 和 SDK 端到端生成。合并重复 op，在同次提交删除替换路径。验收是语言样例用同一准备/发送/确认/视图/释放流程，未知事件可前向传递、错误码稳定、FFI 资源可释放。 |
| 5. 性能与门禁 | 0 建基线，每阶段持续，4 后做比较 · P2 | 测量关键路径后逐项减少 clone、分配与 JSON 往返。锁等待和 event lag 可观察，有泄漏/超界 failpoint。按验收平台复测。只有判定撤出的依赖无真实 consumer 后才收紧 Cargo feature。 |

事务型功能改变先以具体用例推进，推荐首个改造切片用离线准备 → 发文本 → 接 durable ACK → 查询确认 → 登出，使 Phase 1–2 的上下游边界在一条可运行链路验证。插件迁移可以独立验证宿主行为，在移除 Engine 的能力入口前完成重接与生成。

## 11. 测试、Benchmark 与自动守卫

### 11.1 测试矩阵

| 层次 | 复用现有测试及新增验收 |
| --- | --- |
| 领域与应用 | 复用内容构建、消息身份、编辑/撤回、读位点及 timeline coverage 测试。以 fake clock、fake store、固定 ID 验证乱序、收件和补拉重复、缺最后一页、可见性 floor、快照重读。 [消息标识](../tests/message_identity.rs) · [同步应用](../src/application/commands/sync/event_applier.rs#L772) |
| Session / Link / Outbox | 复用未连接本地准备、恢复、弱网与 net switch、短暂拒绝回环。注入账号开库慢、恢复失败、旧 HTTP 迟到、先 fast 后 durable、提交后退出、重复 ACK、崩溃重启。断言可见会话、active tasks、消息行、pending 和事件都满足合同。 [准备](../tests/prepare_local_first_test.rs#L10) · [Link](../tests/link_lifecycle.rs#L30) · [重试](../tests/transient_send_rejection_retry.rs#L317) |
| 适配仓储 | 同一套合同运行 Memory、SQLite、生产浏览器 IndexedDB，分别断在事务开始、写单表、提交之后和 cursor 之前。比较恢复后的消息、投影/未读、游标、墓碑、扩展行和租户隔离。增加多标签页模式、配额耗尽、加密与安全存储错误。 [Coverage 合同](../tests/support/timeline_coverage_contract.rs) · [跨端 parity](../tests/storage_parity/run.mjs) |
| 公开契约及平台 | Rust external-consumer 和生成 golden 比较请求、稳定错误、view snapshots/deltas、进度、lag 恢复和 unknown event。C/Android/iOS/Flutter/HarmonyOS 验证 callback、panic/释放与弱网，Browser 用生产 runtime/IDB，Tauri 用真实 IPC。对每端注明编译、模拟器和实机证据。 [外部消费者](../tests/external-consumer/src/lib.rs) · [架构检查](../tests/architecture_boundary_test.rs) · [CI](../.github/workflows/ci.yml) |
| 插件 / 扩展 | 每个 host owner 保留原测试语义。覆盖版本授权、命名空间隔离、凭据不会脱离 route origin、授权撤回后旧操作结束、跨世代事件无写入、未知结果依据命令 ID 恢复。 [Consent](../src/api/modules/capability_consent.rs#L122) · [插件测试](../src/api/modules/capability_native_tests.rs) |

### 11.2 性能测量设计

| 场景 | 维度与读数 |
| --- | --- |
| 本地发送与媒体 | 用相同 fixture 对比文本及大附件，离线、正常、弱网、队列满。测 `submit→本地 commit`、`wire→durable→本地完成` 两段的 p50/p95/p99、分配字节、SQLite txn 数/条、outbox 高水位、重放时间。发送与上传复用现有指标，记录文件一次流入的复制次数。 |
| 批量入站、EventBus 与时间线 | 比较 1/32/256 条 batch、0/1/8 个订阅者、慢消费者、不同内容体积。分别测 frame→preview、frame→commit、commit→view diff 的时延、分配和 p99。结合 CPU flamegraph、回调 backlog 和 resync 数判定共享 envelope 收益。 |
| 冷启动、换号、并发 | 在空库、已有本地视图、大库、错位点与弱网比较 open→Prepared→first local snapshot→Authenticated→CaughtUp。记录 task 峰值/退出时间、状态锁等待、旧回调、端侧 RSS 与浏览器长任务。 |
| 同步与投影 | 用固定的 1k、10k 消息和多会话分布，导入 tombstone/编辑/回执、网络慢页、漏一页和重复页。测批次吞吐、数据库写放大、游标刷新、WASM UI 停顿和峰值内存。 |
| 构建及包体 | 同版本 toolchain、lock、release profile、编译器 flags 和 SDK 硬件。分别测 native 增量/洁净编译、链接耗时、Android/iOS/HarmonyOS slice、WASM JS glue 与压缩前后体积。记录 feature union、build/runtime 图与 `cargo tree -d`。关注 tonic/传输、插件协议、crypto、RichDoc，而非凭包数量推断收益。 |

从 [现有 Criterion](../benches/perf_baseline.rs#L42) 和 [cold start fixtures](../tests/cold_start_baseline.rs#L58) 扩充。相同硬件、fixture、预热、重复轮数与网络条件先测多次留分布，然后比较方案分支。观察 p99 和资源峰值，定义平台内的回归噪声与预算后再设阈值。验收先要求语义通过、队列按配置有界、取消后任务数回到基线、常态场景无超过噪声阈值的回归。吞吐、体积和延迟收益以测量报告为准。

### 11.3 自动化架构守卫

1. **真实编译边界**。现有七目录检查保留。用解析 Rust import/re-export 的检查补充字面扫描，解析 grouped/global use 和跨文件 test 模块。Domain 禁止依赖 API/runtime/具体适配和产品协议。Application 禁止 `PacketSender`、`HttpClient`、SQL 和大存储集合，Query 禁止写端口。API 拦住锁、文件、网络、spawn 和可写仓储。对每条 guard 放一个会失败的样例。
2. **公开 API 与 SDK 真源**。建立允许的导出清单和 Rust 外部 consumer 正反编译用例，覆盖 `stores`、EventBus publish、credential 和 raw packet 不可达。对 `bindings/contract` 的 ID、命令/查询声明、读 source、retries、schema/errors 与生成物漂移做检查。平台不生成兼容分派别名，使用共享 ABI 与明确的二进制通道。
3. **Cargo 依赖矩阵**。按包名 `flare-im-core-engine` 和 target 检查正常依赖闭包，排除 SQL/IndexedDB 实现、插件平台执行和目标不兼容的 API 依赖，单独追踪 dev/build 依赖。保留 E6 作为体量信号，逐项把 entry-purity/public-surface 从报告推进到阻断。 [当前门禁](../../scripts/check-standards-arch.mjs#L164) · [依赖守卫](../tests/architecture_boundary_test.rs#L1185)
4. **真实运行断言**。对 watcher 和 worker 验证 Drop/cancel 后无 scope trace/event、无孤立任务，验证账号或链路世代更新和事务的故障窗口。对事件慢消费验证 delivery 隔离、lag marker 和快照补齐。语法断言适合阻断明显回归，活动任务和失败窗口仍靠执行观测。
5. **回归可观测性**。现有 MetricsRecorder 和 tracing 按 operation、平台、本地/远端、失败阶段和 queue age 做有限基数聚合。观测 lock wait、late result、sync gap、commit failure、queue lag、retry/ack、projection duration 与 active task 数。日志使用脱敏关联 ID，源数据和凭据只留 adapter 和安全存储。 [指标 SPI](../src/extension/metrics.rs) · [运行状态快照](../src/api/im_client.rs#L711)

### 11.4 任务完成清单与关键不变量

每阶段提交以行为表审核，同一次业务操作只留下一个实现及一次主要序列化。阶段 1 的会话保护要覆盖同用户和不同用户。阶段 2 的提交保护要分别覆盖本地提交前、提交后但发布前、已发布后。阶段 3 的扩展授权检查要覆盖撤销和版本变化。测试保持 auth scope、持久 cursor、membership 权威、附件授权、回调释放、账号数据库加密和恢复语义。完成阶段 4 后，SDK 新接入在正常路径只需要配置、登录、订阅、操作和关闭五类动作。可指定宿主读取滑动窗口和后台状态，其余收敛由 Core 维护。

## 12. 本轮实测与审计边界

本地为 arm64 macOS，Rust 1.99.1，按当前 Engine 和同级 path 依赖的工作树运行。本节结果只覆盖已运行的命令。

| 结果 | 范围 |
| --- | --- |
| **PASS** | `cargo metadata --locked --no-deps` 解析 10 个 workspace members。以现名执行 `cargo tree --locked -p flare-im-core-engine --all-features --target all -e normal`，去重后 327 个包名，未含 SQLx、SQLite 或 IndexedDB 具体适配。 |
| **FAIL** | `cargo test --locked -p flare-im-core-engine --features lifecycle-sqlite --tests --no-fail-fast`。单元测试 **1,348 通过 / 3 失败**。两项 SendAck 分别在本地期望及跨仓 golden 缺少实际输出的 `kind: "rejected"`。Timeline 检查在 `going back to the latest is a snapshot` 的 `conversation.unreadState.maxSeq` 得到 golden 0、Core 20。对齐前先确定合同。 [SendAck](../src/infrastructure/protocol/send_ack.rs#L257) · [Timeline](../src/runtime/view/window_tests.rs#L623) |
| **FAIL** | 同一命令的 `architecture_boundary_test` **19 通过 / 2 失败 / 1 忽略**。依赖测试用旧包名，实际 Cargo 报 features 不能用于 workspace 外包。watcher 结构检查命中时钟 watcher 的 `bus.publish`。源码有 `SessionEndWatch`，且运行型 watcher 生命周期单测通过，结构失败本身无法证明泄漏。 [Watcher](../src/api/im_client/session_watchers.rs#L88) · [结构守卫](../tests/architecture_boundary_test.rs#L1164) |
| **PASS** | 同一命令的其他 native integration **28 通过 / 15 忽略**。执行范围含本地优先 prepare、账号存储合同、连接/端点、消息身份、短暂 ACK 拒绝重试与运行状态检查。目标标记忽略的用例未执行。 |
| **PASS** | `cargo check --locked -p flare-im-core-engine-wasm --target wasm32-unknown-unknown` 通过，使用默认 production runtime，覆盖 Engine、IndexedDB adapter、shared binding 及 WASM crate 的编译。 [默认 WASM feature](../bindings/wasm/Cargo.toml#L14) |
| **PASS** | 工作区标准报告前后为 **94 命中 / 0 阻断**。本轮已有工作树文件的内容哈希复核，新增交付物为本 Markdown。 [工作区验证规则](../../docs/standards/testing.md) |
| **SKIPPED** | 实机、浏览器 IndexedDB parity、live stack、独立 C/Tauri 与其他原生包端到端、全部 feature 组合、生成物漂移命令与性能基准。本轮没有可引用的时延/吞吐/内存改善数据。 |

设计评审应先确认会话发布时点、`disconnect` 与 `logout` 的区分、Committed/Preview 合同、以及插件宿主的迁出归属。上述决策确定后即可执行阶段 0。代码、契约和生成物修改进入后续获批的实施阶段。
