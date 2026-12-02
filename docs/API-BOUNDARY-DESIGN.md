# Flare IM Core Engine API 边界收敛方案

评审稿 · 2026-11-28 · 面向 Core Engine 公共契约与后续迁移

## 1. 架构决策

**保留单个 Engine crate、轻量 Facade 和现有运行时。将普通调用收敛为 `IMClient`、一个不透明的 `Session`、四个核心能力和一个事件订阅入口。** 四个能力是 Message、Conversation、Media、View。扩展通过授予的 `spi` 上下文访问通用原语，平台通过 `bindings/contract` 生成的操作访问同一套用例。存储和网络适配器在装配时注入，活动会话只交付业务能力句柄。

[原审计方案](API-ARCHITECTURE-AUDIT-AND-DESIGN.md)已明确装配下沉、账号代际、可靠发件箱及插件归属。上一轮实现已将装配放到 `runtime/assembler`，并把连接和账号撤销分开。本方案细化原审计第 6–7 节的导出规则和第 9–11 节的迁移验收，以[边界图](assets/engine-boundary.zh-CN.png)、[仓库目标边界](../README.md#L66)及[工作区规范](../../docs/standards/README.md)为约束。边界图的 `client/api` 和 `spi` 表示调用契约，源码仍使用规范规定的 `src/api/`、`src/extension/` 等目录。部署假设是每个客户端实例至多一个活动账号，服务端裁定成员资格、可见性和最终顺序。

### 当前差距

| 优先级 | 已核实的问题 | 影响与根因 |
| --- | --- | --- |
| P1 | 根 `pub use client::*`、`client::api` 和 `prelude` 提供重叠路径，`prelude` 还导出仓储、发布结果、协议发送器及 HTTP 凭据上下文。 | 移动 facade 文件无法改变类型和方法的可达性。SDK 会依赖原本属于装配或运行时的对象。[根导出](../src/lib.rs#L317) · [prelude](../src/lib.rs#L339) |
| P1 | `prepare` 返回 `()`，`connect` 和带 `before_connect` 的 `login` 返回具有八个公开字段的 `ConnectedApis`，设备对象另有可取当前消息、会话和视图的访问器。 | 本地已准备与链路已认证的概念混在同一类型。登录回调把消息仓储和总线交给上层，IM SDK 实际依赖此路径。[生命周期](../src/api/im_client.rs#L285) · [账号快照](../src/runtime/session/handle.rs#L16) · [IM SDK 会话集成](../../flare-im-sdk/src/runtime/app/session.rs#L184) |
| P1 | `extension_context_for` 已能发放 scoped context，`ExtensionContext` 及生命周期上下文仍公开 `bus()`、`store()`。 | 收窄根 `lib.rs` 仍可能从扩展路径取得过宽权限。订阅、投影和写分区都需要各自的授权边界。[授予路径](../src/runtime/session/client/extension_lifecycle.rs#L218) · [扩展上下文](../src/extension/mod.rs#L795) · [生命周期上下文](../src/extension/mod.rs#L862) |
| P1 | 消息有四种发送入口，可靠入队和缺队列时的直接发送都返回 `SendAck`。普通事件分支在持久化之前发出 `ReceivedBatch`。 | 调用者无法从签名判断成功代表本地提交、传输结果还是服务端确认。在入站写失败时，读模型可能查不到刚收到的事件。[消息入口](../src/runtime/session/message.rs#L168) · [发件实现](../src/application/commands/message/send.rs#L174) · [入站时序](../src/runtime/dispatcher/dispatch.rs#L95) |
| P1 | 插件能力实现已离开 `src/api`，`CapabilityApi` 和目录、页面、命令恢复等仍可从账号快照、Rust 导出和 L1 获取。 | 业务宿主的发布节奏及通用 Engine 的契约仍耦合。宿主已有 bundle 与确认驱动的商业装配入口，可用于承接迁移。[API 转导](../src/api/mod.rs#L39) · [L1 插件操作](../bindings/contract/apis.json#L1038) · [商业装配](../../flare-im-client-runtime/rust/composition/src/lib.rs#L60) |

## 2. 接口分组与权限

```mermaid
flowchart TD
    App["Rust 应用和 SDK"] --> Client["client · IMClient / Session"]
    Platform["Web、Tauri、原生平台 SDK"] --> L1["L1 · 操作、事件、错误、DTO"]
    L1 --> Client
    L1 --> Host["spi::host · 已装配宿主句柄"]
    Extension["IM SDK 扩展、插件宿主"] --> SPI["spi · 命名空间与授权上下文"]
    Adapters["存储、平台适配器"] --> Ports["spi::storage / spi::platform · 装配契约"]
    Client --> UseCases["application · 命令 / 查询"]
    Client --> Runtime["runtime · 账号、链路及任务"]
    SPI --> UseCases
    Host --> Runtime
    UseCases --> Domain["domain · 通用不变量和类型"]
    Runtime --> UseCases
    Ports --> Infrastructure["infrastructure / storage adapters"]
    Infrastructure --> Domain
```

| 面向谁 | 入口 | 公开权力 |
| --- | --- | --- |
| 普通 Rust 调用方 | `client` | 创建设备、管理会话、执行通用 IM 操作、按当前账号订阅。每种稳定类型一个导入路径，使用显式导出清单。 |
| IM SDK、扩展与插件宿主 | `spi` | 宿主先注册扩展和授予权威，然后用 `extension_context_for(&session, namespace)` 取得可撤销能力。记录、检查点、已提交订阅、HTTP 或投影写入逐项授予。 |
| 平台和持久化实现者 | `spi::host`、`spi::storage`、`spi::platform` | `host` 接收网络、前后台和设备 push 等宿主输入。适配器提供账号开库、原子提交、文件/Blob、时钟和安全存储能力。宿主持有装配时交付的句柄，普通 `IMClient` 或 `Session` 无获取该句柄的方法。 |
| 跨语言 SDK | `bindings/contract` | 生成公开操作、事件、错误、输入输出和句柄协议。C、WASM、Tauri 等复用同一分派，宿主操作只经宿主桥持有的句柄调用，通用 invoke 的请求参数不能提升角色。 |

`src/` 仍按 Engine 七个目录组织，`spi` 是 `lib.rs` 明确组装的逻辑命名空间。根级通配导出、宽 `prelude` 和 `client::api` 重复路径随消费者迁移删除。同一方法即使定义在私有 runtime 文件，只要属于可从 crate 外取得的类型，仍须审核其 `pub` 可达性。`SessionGuard`、`EventBus` 发布、活动账号仓储句柄、底层协议、凭据原文和同步 cursor 均为内部对象。存储适配器实现必要的 port，Engine 活动账号拥有已装配的仓储实例。

Rust 可见性约束调用契约。同进程任意原生代码的隔离由既有宿主执行环境保证。扩展权限来自明确的注册和授权记录，知道命名空间、声明依赖或能够导入 Rust 类型均不产生授权。授权校验绑定应用、应用、账号、会话代际、命名空间、操作和授权修订号。停用及登出使旧授权句柄失效。采用[安全规范](../../docs/standards/security.md) §2–4 和[契约规范](../../docs/standards/contracts.md) §6 的来源、凭据和路由限制。

## 3. 稳定 Rust API

| 公共入口 | 建议操作与语义 |
| --- | --- |
| `IMClient` | `builder`、`prepare`、`connect`、`disconnect`、`logout`、`close`、`connection_state`。Builder 只定义配置及装配入口，运行时继续由 `runtime/assembler` 构建。一步登录保留为 `prepare + connect` 的单一组合，可供 L1 与普通 Rust SDK 使用。原 `before_connect` 回调用两步入口替代。 |
| `Session` | 不透明、可克隆的账号句柄。提供 `messages()`、`conversations()`、`media()`、`views()`、`subscribe(filter)`。私有账号标识和代际随句柄传递。公开操作一次捕获原会话，在异步写入和交付结果的边界验证它。 |
| Message | `send`、`delivery_state`、`await_confirmation`，以及 `get`、`history`、`search`、编辑、撤回、删除、转发、置顶、标记、反应等。多签名合到具名请求和作用域枚举。内容构建使用 `MessageContent`，自定义编码经 SPI。已知 `MediaRef` 和本地待传附件由输入型别区分，发送用例只有一条。 |
| Conversation | 本地 `get`、`list`、会话成员显示快照，与显式创建、已读、设置、草稿、清理等命令。成员显示投影只提供读模型，成员管理与授权由 IM SDK 和服务端负责。 |
| Media | `upload`、`download`、`resolve`，通过已绑定账号的 `TransferId` 查询或取消传输。文件、Blob、流及访问签名由适配器处理。上传进度与发送确认各有独立语义。 |
| View | `open_timeline`、`open_conversations`，返回绑定账号的视图句柄。`snapshot`、`page`、`close` 与视图增量使用同一 `ViewId` 和 `revision`。聚合和更新由现有读模型与窗口 runtime 负责。 |
| 可选公开能力 | 通用资料读取、Presence 和个人通知设置保留在 `client` 的具名模块与相应 L1 操作，通过已准备的 `Session` 调用。它们属于按需发现的功能，主 `Session` 保持四个能力入口。Presence 为远端查询及临时状态。宿主前后台、push 注册、远端通知回调与通知点击走 `spi::host` 和受限平台桥。 |
| 高级维护 | `spi::host` 提供按目标的 `request_sync(&session, target)`、脱敏只读诊断及必要手动维护。普通业务在首次建连认证、重连及前台恢复后自动同步。同步分页、epoch、重试队列和心跳调参留在 runtime。 |

消息查询提供无状态分页，View 持有可更新的窗口。两者读同一可见投影、复用同一排序及分页规则。会话、历史、视图和 `delivery_state` 声明 `source=local`。通用资料可在已有共享投影上声明 `local-revalidate`，缺投影时明确返回空和新鲜度，后台校验后由事件提示。Presence 和需实时签发的媒体访问声明 `remote`。每份数据只给一个查询操作，查询阶段只读，远端修复和投影更新由同步或命令负责。[本地读规范](../../docs/standards/layout.md#42-读路径与数据新鲜度r)

```rust
// 目标签名示意，参数和错误的真源在实施时先写入 L1。
let client = IMClient::builder(config).build()?;
let session = client.prepare(account).await?;
let events = session.subscribe(EventFilter::messages())?;

let request = SendMessage::text(conversation_id, "你好");
let receipt = session.messages().send(request).await?;

client.connect(&session).await?;
let delivery = session.messages().await_confirmation(&receipt.key, deadline).await?;
client.disconnect(&session).await?;

let history = session.messages().history(query).await?;
client.connect(&session).await?;
client.logout(&session).await?;
client.close().await?;
```

### 账号和设备生命周期

| 操作 | 成功条件和资源状态 |
| --- | --- |
| `prepare(account)` | 只做本地准备。必要开库、迁移、恢复验证成功后一次发布 `Session`。已准备同 scope 且配置一致时复用有效会话。换号先退休旧会话，候选失败后设备回到 Empty。并发候选按转换令牌决定谁能发布。 |
| `connect(&session)` | 校验该 Session 属于当前设备与代际，启动或恢复链路，可复用同会话的凭据。连接意图、认证和首次同步完成以类型化状态分别观察。已有活动会话的可恢复网络失败不撤销会话。 |
| `disconnect(&session)` | 停止目标会话的链路及自动重连，保留账号、凭据、投影、订阅和发件箱。下一次显式 `connect` 继续发送。 |
| `logout(&session)` | 原子退休代际并撤销该账号的本地凭据和扩展租约。关闭旧订阅、链接、媒体及后台任务；清理结果按契约返回。持久业务数据按账号分区，重新登录同账号时由既有恢复策略接管。 |
| `close()` | 幂等释放整个设备实例，包括活动会话及宿主资源。`close` 后需要新的实例。已有平台 `uninit` 的资源重建行为可由设备持有者释放旧实例并在下一次 `init` 创建新实例实现。 |

`connect/disconnect/logout` 接受目标 `Session`，避免先前为 A 排队的宿主动作在 B 发布后关闭或重连 B。同账号重新登录也使用新代际。账号代际与链路 epoch 分别校验。代际内部可见，Rust 与 L1 对失效场景使用稳定的会话失效错误。跨语言桥在执行和回调边界携带同一不透明账号句柄；不能仅在执行时从全局获取当时的当前账号。已排队的回调在交付前复核代际。

## 4. 运行时合同与完整链路

### 发件箱和确认

- `SendReceipt` 指明消息键与本地存储的持久性。成功来自同一事务中提交消息、会话摘要和 outbox。无原子入队支持的存储在准备时拒绝启用可靠发送，不走网络直发兜底。显式临时内存配置仍走同一队列，回执标记 `Volatile`，文档只承诺进程内恢复。保留 SQLite、IndexedDB 及内存适配实现和原子发送端口。[发送端口](../src/domain/repository/pending_send_repository.rs#L70)
- 幂等作用域为应用、应用、账号、会话和 `ClientMessageId`。跨重启去重依赖持久 ID 和当前协议的服务端保留策略，接口契约要写清保存期与过期行为。同键同内容返回原有受理结果；同键不同内容返回冲突。需要处理“调用超时且回执丢失”的应用在提交前生成并持有稳定 ID。
- `delivery_state` 查询本地已提交状态，`await_confirmation` 先订阅再读状态，失步时重读，超时或取消只终止等待。普通 ACK 可更新阶段，关联的 `Persisted` 或已验证为同一服务端持久事实的回推/同步才能完成确认与 outbox 清理。在合并事务成功后发确认事件。明确区分本地写失败、已排队、服务端明确拒绝与结果未知。[现有确认等待](../src/application/commands/message/send.rs#L81) · [原子完成端口](../src/domain/repository/pending_send_repository.rs#L82)

```mermaid
sequenceDiagram
    participant SDK as SDK
    participant RT as 账号运行时和链路
    participant App as 消息用例和发件队列
    participant DB as 账号存储
    participant Server as Core Server
    SDK->>RT: prepare(A)
    RT->>DB: 开库并恢复发件箱
    RT-->>SDK: Session A
    SDK->>App: A.messages.send(稳定消息键)
    App->>DB: 消息 + 摘要 + outbox 一次提交
    App-->>SDK: SendReceipt
    SDK->>RT: connect(A)
    RT->>Server: 链路认证
    App->>Server: 按原消息键发送或重投
    Server-->>App: Persisted 或同步中的等价事实
    App->>DB: 合并服务端事实并清除已确认意图
    App-->>SDK: ImEvent 已确认 / await_confirmation 返回
    SDK->>RT: logout(A) 或 prepare(B)
    RT-->>SDK: A 的句柄和订阅失效，迟到结果不再交付
```

### 入站、视图和事件

应用订阅只有 `Session::subscribe(EventFilter)`。筛选与事件类型走类型化数据，绑定映射为同一事件契约与可释放句柄。稳定消息及会话事实在合并事务提交之后发出，携带本地 revision；视图用 `ViewId + revision` 对账。输入中明确不持久的临时态（例如输入提示）走具名瞬时事件，连接状态和媒体进度允许合并。已有低延迟预览只允许从显式的 View 预览事件获取，具备临时标识、替换和撤回语义。预览若仍有消费方，其迁移须与普通 `ReceivedBatch` 的持久语义变更一起验证。

晚到回调先检查原会话。视图打开时一并注册增量接收并返回起始快照与 revision。失步时先保持订阅，再重读快照并丢弃不高于快照 revision 的增量，防止读快照与重订阅之间漏事件。队列满或 revision 缺口返回 `ResyncRequired`。扩展跨进程消费使用已提交 tap 唤醒，再按分区 checkpoint 回补。扩展的版本和 checkpoint 独立于 IM seq。发布走已有有界通道和批处理，单个慢消费者不得阻塞消息投影、ACK 或媒体。[现有发件确认](../src/runtime/reliable_queue/actor.rs#L600) · [已有已提交 tap](../src/events/event_bus.rs#L714) · [扩展提交批次](../src/extension/records.rs#L424)

### 扩展和宿主

- `extension_context_for` 产出带授予范围的句柄。`records` 只访问已声明的命名空间分区，扩展更新和 checkpoint 可原子提交；`events` 只读已提交的可见事实；`projection` 只能提交已授权的类型化投影，并校验资源归属和单调版本；`http` 只执行已获准的命名路由并在最终 origin 校验凭据。取消或授权撤销与已经进入不可取消提交阶段的任务使用原 scope 对账。
- Core 保留自定义消息 codec、轻量可取消 hook、记录、已提交事件、通用端点与 scoped HTTP。沿用消息前置校验和通知端口，提交后观测有独立预算。业务 SDK 的业务事件继续只经 `FlareEventHub` 接入。应用上层使用已有业务规则解析资料、关系和成员角色。
- 插件宿主负责目录、页面、Bundle、运行授权、命令恢复和宿主 UI；商业组合负责支付确认、订单对账及后续动作。迁移复用现有授权、幂等账本和恢复逻辑。Core 对插件仅提供命名空间、受限的内容投影、提交订阅和其他通用原语。插件禁用、超时及失败通过宿主契约返回，Core 提交与 ACK 按原路径继续。

### 性能与可观测性

沿用当前 outbox actor、提交 worker、会话任务组及视图窗口。入口使用具体用例调用；存储、平台、网络和确有替换需求的扩展端口使用动态分发。共享不可变账号快照使用既有共享模型，短临界区内发布状态，等待 IO 与任务退出在锁外进行。绑定仅在跨线程或 JS/FFI 边界复制必要数据。测量本地入队、提交至事件、收包至首次视图展示、重连补偿、慢订阅者、切号清理、WASM 峰值、二进制体积和媒体大对象复制。观察维度用操作 ID、阶段、错误码、队列深度、失步和退休前后未结束任务计数，日志排除凭据、消息正文、签名 URL。当前源码能证明有提前发布和重复入口，无法确定改造的时延或内存收益；记录同环境前后样本与分位数再定性能门槛。

## 5. 源码落位与收敛动作

```text
src/api/
  mod.rs            模块声明与显式导出
  im_client.rs      IMClient、Builder、设备生命周期、只读连接状态
  session.rs        不透明的 Session、账号能力入口
  message.rs        消息意图、读模型与确认
  conversation.rs   会话意图、本地读取、成员显示投影读取
  media.rs          媒体与传输句柄
  view.rs           时间线、会话列表与窗口句柄
  events.rs         订阅、筛选和公开事件类型
  people.rs         可选的通用资料窄读契约
  presence.rs       可选的在线状态契约
  notification.rs   可选的账号通知设置契约
```

| 当前位置 | 处置 |
| --- | --- |
| `src/api/im_client.rs`、`connection.rs`、`runtime/assembler` | Builder 保持合并，组装细节保持在 runtime。连接生命周期和只读快照并入 `im_client.rs`；宿主输入及诊断进入相应运行时与宿主 SPI，删除合并完成后的 `connection.rs`。 |
| `src/api/session.rs`、`runtime/session/handle.rs` | 保留账号入口，内部能力组合以私有成员承载。用公开 `Session` 取代 `ConnectedApis`；收回设备上的同步/异步重复能力访问、裸 registry、原始 `before_connect`。 |
| `message.rs`、`runtime/session/message*`、`application/commands/message` | 合并发送、进度、预上传和消息构造暴露面。编辑/删除/置顶等通过类型化参数统一各自的变体。复用身份校验、内容、上传、原子入队和确认代码。应用命令组织跨能力工作，领域维护状态规则。 |
| `conversation.rs`、`view.rs`、`people.rs`、`presence.rs`、`notification.rs` | 保留本地读模型、视图和宿主适配的实际功能。用户可调用的通用读能力留在对应 Facade，资料写入改走授予的投影命令。旧的重复查询以及宿主操作从普通调用面移除。 |
| `events.rs`、`events/event_bus.rs`、`extension/` | 合并通用订阅入口，现有 `on_*`/`subscribe_*` 逐个映射至 filter。提交者持发布权，Rust/绑定只读。收回 `ExtensionContext::bus/store`，内部保留现有事件通道与分区实现。 |
| `runtime/plugin_host`、`extension/capability`、绑定的插件路由 | 宿主迁移切片接管目录、页面、Bundle、宿主权限与命令恢复；商业组合接管支付流程。在同一交付切片中删掉 Core 公开插件执行路径、旧代码与相应分派。 |
| `src/lib.rs`、`bindings/contract`、`xtask` | 建立明确的 Rust 路径与契约操作清单。根据受影响的行为修改 L1 真源及生成器，重新生成平台入口。逐轴评估 L1、C ABI、数据和事件 schema 版本。 |

## 6. 方案取舍

| 方案 | 开发和性能 | 维护和扩展 | 决策 |
| --- | --- | --- | --- |
| 保持现有导出，继续整理 `api/` | 机械改动少。调用与运行成本接近当前。 | 上层仍依赖仓储、总线和凭据上下文，普通应用的首选入口难以明确。 | 上一轮已完成主要物理整理，继续采用无法关闭本轮的权限路径。 |
| **轻量设备入口 + scoped Session + 显式导出及授予的 SPI** | 一条调用链和一套跨端语义，复用现有队列、事务与视图实现。付出一次消费者迁移和端到端验证。 | 按实际角色开放功能，可用编译失败用例、规范门禁和契约生成守住边界。 | **推荐。** 产品主导航可预测，运行时状态和变更归属清晰。 |
| 大范围拆 crate 或所有 API 统一异步总线 | 编译边界更强；增加类型、队列、同步事务及跨 crate 调试成本。 | 独立交付和更强隔离需要实际的业务或性能证据。 | 保留已有独立绑定和存储适配；Core 内部继续单 crate。 |

## 7. 实施顺序与验收

| 阶段 | 范围与依赖 | 可验收结果 |
| --- | --- | --- |
| 0 · 基线和清单 | Core Engine。枚举 Rust `pub` 可达项、L1 路由、现有消费者和宿主能力，补齐原 API→目标用例映射；按影响面固定改前运行基线。 | 每个现有功能有保留、合并或新归属；离线发件、双设备同步、媒体、推送、插件恢复分别记录真实结果。对编译和运行结果分开报告。 |
| 1 · Core 内部用例收敛 | Core Engine。先完成代际校验、统一发送语义及已提交事实事件的内部执行入口，现有调用路径直接使用单一实现。为 Rust、C、WASM、Tauri 准备回归用例。 | 真实 SQLite 与浏览器 IndexedDB 验证已提交离线消息与重连确认。主动断开可继续本地查和排队，登出、同账号重登及换号使旧调用和回调失效。 |
| 2 · 稳定契约切换 | 依赖阶段 1，破坏性删除前需要另行批准跨仓范围。同步迁移 IM SDK 的 `bus()`、`stores_async()`、`HttpRequestContext` 及 `ConnectedApis` 消费点，Core SDK 的 `sdk-spec`，以及 Engine 仓的 C/WASM/Tauri 桥。 | 同一切片先改 L1 真源、更新消费端并重新生成，再删除旧入口。新旧方法、DTO 和路由不会为同一操作并存。所有受影响消费者构建；跨语言验证错误、事件、u64、bytes、取消和旧句柄失效。 |
| 3 · 宿主和商业执行迁移 | 依赖阶段 2 的授予接口，需要外部宿主和组合层纳入范围。复用现有宿主的 Bundle 和确认驱动装配，将插件执行契约移交正确仓库。 | 真实插件的目录、页面、命令恢复、Bundle、授权撤销和支付续接通过。Core 的 Rust 和 L1 入口清单只保留通用扩展原语。 |

当前授权范围为 Core Engine。本轮交付的是方案。后续若仍只批准 Core Engine，阶段 0–1 可在原入口下收敛实现。阶段 2–3 的破坏性删除与消费者迁移作为各自的一次交付，无需临时公开别名或两套分派。当前依赖可见于 [IM SDK 会话启动](../../flare-im-sdk/src/runtime/app/session.rs#L184)、[IM SDK HTTP 装配](../../flare-im-sdk/src/runtime/app/assembler.rs#L122)、[Core C 事件桥](../bindings/c/src/event.rs#L240)、[WASM 事件桥](../bindings/wasm/src/production/runtime.rs#L273)、[Tauri 事件桥](../bindings/tauri/src/commands/lifecycle.rs#L174)及 [Tauri 存储访问](../bindings/tauri/src/state.rs#L123)。

### 守卫和测试

1. 基于现有 `architecture_boundary_test` 增加 crate 外部正向与编译失败用例。正向使用公开 `client`、授予后的 SPI 和存储 adapter 合同；反向验证普通 `IMClient`、`Session`、扩展上下文与公开类型均无法取得原始发布、仓储、凭据、底层协议和宿主句柄。归档实际公开路径和类型方法清单，对不同 feature 与 target 运行检查，防止只检查 `pub use` 漏掉固有方法。
2. 检测 L1 合同与 generated 分派无漂移、每个操作指向一个用例，补充 host 路由拒绝、source、取消和缓冲溢出的 golden。按契约规范 §3 补全成功、幂等、分页、错误、可重试、事件和安全条目。
3. 运行固定生命周期及可靠性矩阵。覆盖离线入队、重启、重连确认、ACK 丢失、同键重投、重复/乱序入站、落库失败后补拉、快照失步恢复、换号和跨应用拒绝。SQLite、浏览器 IndexedDB 与 Adapter conformance 均断言提交结果与事件的实际顺序。对受影响的 Web、Tauri、iOS、Android、Flutter 分别报告结果；若改动触达 HarmonyOS 绑定，额外校验其构建和对应行为。
4. Core-only 阶段分别运行 Engine 与其绑定的构建、运行矩阵和 `node scripts/check-standards.mjs --repo flare-im-core-engine`。跨仓阶段补齐相关仓消费者、平台构建和规范结果。报告遵循 [testing.md](../../docs/standards/testing.md) 的 PASS / FAIL / BLOCKED / SKIPPED / N/A，并为标准范围内的回归提供改前改后证据。
