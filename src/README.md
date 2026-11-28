# Flare IM Core SDK Source Layout

`src` 按工作区规范 layout §4 分成七个目录，`tests/architecture_boundary_test.rs` 保证顶层只有这七个、
`application/` 只有 `commands/` 与 `queries/`。开发阶段不保留兼容 facade；crate 内部代码直接使用下面的
canonical path，`lib.rs` 里的 `client`、`content`、`model`、`spi`、`event`、`plugin`、`storage`、`prelude`
门面是唯一对外入口。

## Top-Level Layers

```text
api/                Device and account entry points, builder, capability facades
domain/             models aligned with flare_proto, content building/decoding, invariants,
                    repository traits, FSMs, error contract, pure utilities
application/
  commands/         write side: send, recall, conversation writes, inbound convergence,
                    notification routing, sync apply, the sync engine and its tasks
  queries/          read side: query parameters, view assemblers, display projections
runtime/            assembler, account lifecycle, dispatcher, link, outbox, sync and views
infrastructure/     protocol, socket/http clients, persistence, platform ports/adapters, IO utilities
extension/          business extension registration, capability plugins, middleware, metrics
events/             SDK event bus and public event contracts
```

## Runtime Layer

```text
runtime/
  engine.rs         SDK engine composition and connection lifecycle
  dispatcher/       downlink packet routing into application events
  link/             link supervisor, failover, heartbeat learning, reachability
  reliable_queue/   durable outbound message delivery actor
  server_clock.rs   server clock estimate
```

`runtime` owns long-lived runtime state and failure recovery. It may depend on
`application`; `application` never depends on `runtime` (the reliable queue is reached
through `domain::ReliableSendQueuePort`). Platform-specific storage, networking, media,
and runtime decisions enter through `infrastructure::platform`.

## Platform Ports and Adapters

```text
infrastructure/platform/
  ports/            stable contracts consumed by application/api
  adapters/         concrete or host-bridge adapters for media/storage
  runtime/          PlatformKind, RuntimeConfig, RuntimeComponents, assemblers
```

Media and storage differences for Web, React Native, uni-app, Android, iOS, and Flutter belong here. Business code should consume `MediaServicePort`, `StoreProvider`, and `RuntimeComponents`; it should not branch on platform names.

Adapter profiles use one shared platform taxonomy:

- `AdapterPlatform`: coarse host family for Web/RN/uni-app/native/mobile runtimes.
- `MediaAdapterProfile`: media input sources plus upload/cache provisioning mode.
- `StorageAdapterProfile`: preferred storage backend plus store provisioning mode.

Do not create separate media/storage platform enums. Platform identity is shared;
media and storage only describe different capabilities for that same host family.

## Application Layer

```text
application/
  commands/
    conversation/, message/, sync/   use cases (conversation writes, send/mutation, sync apply)
    sync_engine/                     sync manager, scheduler, driver, task contracts
    sync_task/                       built-in IM sync tasks registered by the client builder
    notification/                    inbound notification pipeline and handler registry
    sync_protocol_adapter.rs         network paging, cursors and merge for sync
    *_deduper.rs, incoming_message_converger.rs, read_summaries.rs, plugin_*.rs
  queries/
    mod.rs                           query parameter objects
    conversation_view.rs, message_view.rs
    conversation_display.rs, conversation_projection.rs, participant_display.rs, ...
```

`application` depends on domain repositories and `infrastructure` ports, never on `runtime`.

## Extension Layer

```text
extension/
  mod.rs            external SDK extension registry
  capability/       optional capability/plugin model, e.g. RTC/call integration
  middleware/       platform-neutral message/event middleware pipeline
  records.rs, committed.rs, realtime.rs, encryption.rs, metrics.rs
```

Business SDKs such as `flare-im-sdk` should install sync tasks, middleware,
and capability plugins through `extension` (publicly: the `spi` facade). Core IM
behavior remains in `domain`, `application`, and `runtime`.

## Domain Layer

```text
domain/
  conversation/, message/, sync/, timeline/   rules; each holds its protocol model in model.rs
  content/          message elements, content and message builders, decoding, RichDoc v2
  media.rs, notification.rs, receipt.rs, search.rs, references.rs, event.rs
  fsm/              message and sync state machines
  repository/       repository traits
  error.rs, types.rs, util/   error contract, typed IDs, pure utilities (ids, time, json)
```

RichDoc v2 lives under `domain/content` because it is part of the message content
model, not a standalone SDK subsystem. IO helpers (paths, atomic files, background
tasks, token signing) live in `infrastructure/util`.

## Client API Layer

```text
api/
  modules/
    message.rs
    conversation.rs
    media.rs
    capability.rs
    message_build.rs
    presence/
      native.rs     gRPC-backed native presence facade
      web.rs        Web/WASM unsupported/host-adapter facade
  profile_center.rs user-facing profile center contract
```

Each public facade keeps one canonical API name. Platform variants live under the facade directory instead of introducing platform-specific public method names.

## Boundary Rules

- `domain` must not depend on `api`, `application`, `events`, `extension`, `infrastructure`, `runtime` or the public facades.
- `application` orchestrates use cases and depends on domain repositories plus infrastructure ports only.
- `api/im_client.rs` exposes the client and builder. `runtime/assembler` wires platform adapters, services and the account's capability handles. `api/session.rs` exposes the prepared account and its generation.
- `infrastructure` implements concrete persistence, protocol, HTTP, and socket details.
- `infrastructure::platform::adapters` is for platform IO differences, not business policy.
- Stable core semantics use typed fields and enums, not `metadata`.
- Event callbacks must be removable by dropping `Subscription`; never add callback lists that cannot be compacted.
- Hot-path dedupe keys should be strongly typed keys, not formatted strings.

## Domain Conversation IDs

CID generation and validation live in `domain/conversation/id.rs`.
