# Flare IM Core SDK

English · [Simplified Chinese](README.zh-CN.md)

> ## ⚠ Clone this next to its sibling repos

This crate depends on `flare-im-transport`, `flare-im-core-protocol` and `flare-im-core-protocol-grpc` by **path**
(`../flare-im-transport`, …). Cloning this repository on its own does not build — the failure
happens in `cargo metadata`, before it ever reaches your code, so the error names an
internal workspace member and says nothing about the real cause.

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

> ## ℹ This is communication infrastructure, not a turnkey IM product
>
> Up front, so you don't discover it only after cloning and failing to log in:
> **the open-source part ships no account system** (no sign-up/login, friend
> relationships, group roles/approval/muting, or moments/feed).
>
> Your backend verifies the user session and exchanges it for a Core application token.
> The client uses the same token for its Core connection and API requests.
>
> Business rules work the same way: `flare-im-core-server/crates/flare-im-hooks`
> exposes 9 extension points (PreSend / PostSend / Delivery / Recall /
> MessageRead / MessageReaction / ConversationLifecycle / ConversationMember /
> GetConversationParticipants).
>
> To go to production you implement your own user system and plug it in via the
> contracts above — the same "bring your own identity" model as Sendbird /
> Twilio Conversations, except Flare can be self-hosted and its protocol and
> core are auditable.
>
> For the exact boundary, see [GOVERNANCE.md](.github/GOVERNANCE.md).


[![Rust](https://img.shields.io/badge/rust-1.94+-orange.svg)](https://www.rust-lang.org/)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

`flare-im-core-engine` is Flare IM's unified client core. The Rust core owns the
SDK lifecycle, local message/conversation projection, the sync-task entry
points, the event system, media records, capability packs, and extension
events; the C, Tauri, and Wasm bindings only translate the
ABI / IPC / language boundary.

## Core boundaries

| Layer | Responsibility |
| --- | --- |
| `flare-im-transport` | Transport, connection, framing, negotiation, heartbeat, and other base communication primitives |
| `flare-im-core-protocol` | The single wire contract — `DataPacket`, `Message`, `SyncRes`, `CapabilityPacket`, etc. |
| `flare-im-core-engine` | Client IM behavior, offline local state, projection, the outbound queue, event routing, extension-capability entry points |
| bindings | Boundary adapters for C/Tauri/Wasm — they never re-implement core semantics |

### Target engine boundary

![Target engine boundary: callers enter through the stable API, the extension contract and the generated contract; the engine holds Message, Conversation, Media and Extension over a shared runtime; storage adapters and bindings sit behind ports](docs/assets/engine-boundary.png)

The Flare IM SDK, plugin hosts, the commerce runtime and applications stay outside the engine. They hold no repository, no global EventBus publishing right and no transport credential. The engine accepts commands locally, works offline and converges recoverably; the server remains the authority for membership, visibility and final ordering.

Every change to the engine keeps to these rules:

- **No business vocabulary.** No friend, group role, business event type, notification text or sync domain lives in engine source. Business packs register them through extension points.
- **Extensions write only through a granted context.** `extension_context_for(namespace)` is the only write path; namespaces may not overlap, and lifecycles, migrations and codecs stay under their own namespace.
- **One of each per app.** One `IMClient`, one connection, one account database, one event bus. An extension opens no connection and creates no private tables; its state lives in extension record partitions.
- **Bindings translate only.** Every API change starts in `bindings/contract` and is regenerated for C, WASM, Tauri and the platform packages.
- **HTTP is a Core capability, routed by namespace (contracts §6 H1).** The engine owns named service routes, credential scopes and interceptors. `HttpRouter` serves `CoreApi`, `Media` and any service a host or extension registers under a namespace; an extension reaches its route only through `extension_context_for(namespace)`. Business SDKs, modules and platform packages build no HTTP stack of their own. The engine knows only namespaces and route ids, never what a route serves.
- **Service requests can be scoped to the caller's session.** A Rust host captures a `ServiceCredentialLease` from its local credential authority and passes it to `ServiceHttp::request_with_lease`. The same lease scopes retries, download completion and returned results to the original owner. Session headers are injected after interceptors and only at the request's trusted origin. A route token provider receives the leased owner identity when present. The host owns refresh policy and may pin the bearer used by a single attempt.
- **Service addresses travel with the access point (H2, D17).** The access-point model carries a generic per-namespace service address table next to the Core API, WebSocket, QUIC and media addresses. A service address delivered that way switches endpoints, follows `ipHints` and keeps pinning exactly like Core's own; a fixed base URL configured by the host (the business SDK's `imBaseUrl`) stays supported.
- **Route ownership is the caller's, reserved paths are the engine's (H5).** A namespace route carries any path its owner wants; only the session login, refresh, logout and renewal endpoints stay reserved to the SDK. Data changed through a generic HTTP call converges through events or sync; a request may name modules to resync incrementally.

The business layer built on these extension points is described in the [Flare IM SDK target boundary](https://github.com/flare-im/flare-im-sdk/blob/dev/docs/TARGET-BOUNDARY.md).

## Current production modules

`src/lib.rs` exposes the `client`, `content`, `model`, `spi`, `event`, `plugin`, `storage`, and `prelude` facades. The engine follows the fixed structure in workspace standard layout §4.3. The architecture test enforces the closed subdomain list and dependency directions in an independent Engine checkout.
Get account-scoped capability handles from `IMClient` or its session snapshot. The runtime assembler supplies their dependencies and session guards.

| Module | Responsibility |
| --- | --- |
| `api/` | Device and account session entry points, builder inputs, and capability facades. |
| `domain/` | Models, policies, events, and ports for the fixed subdomains. `transaction.rs` defines cross-subdomain atomic writes. |
| `application/commands/` | Write use cases organized by subdomain, including reliable-send submission and inbound sync application. |
| `application/queries/` | Read models and projections for conversations, messages, timelines, people, and presence. |
| `runtime/` | Assembly, account and link lifecycle, task execution, reliable send, sync scheduling, live views, notifications, and event dispatch. |
| `infrastructure/` | Protocol codec and wire conversion, socket and HTTP transport, persistence, and platform I/O adapters. |
| `extension/` | Host and plugin contracts for middleware, content, real-time packets, sync, storage, encryption, and metrics. |
| `events/` | Public event types, selectors, and publish and subscribe contracts. The dispatcher lives in `runtime/event_bus/`. |

## Installation

```toml
[dependencies]
flare-im-core-engine = "1.0"
tokio = { version = "1", features = ["full"] }
```

Build prerequisite: `protoc`. The dependency chain compiles `.proto` files at build time.

```bash
# Debian / Ubuntu
sudo apt-get install -y protobuf-compiler
# macOS
brew install protobuf
```

## Quick start

Set `FLARE_CORE_ACCESS_TOKEN` to an application token your backend obtained for `user_a`. The example keeps the account in memory; to keep history across restarts, open it with the [SQLite adapter](storage/README.md).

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

`baseUrl` and `websocketUrl` are required. `mediaBaseUrl` defaults to `baseUrl`. Native clients can provide `quicUrl` to attempt QUIC with WebSocket fallback. Browsers use WebSocket. Production uses HTTPS and WSS. Local HTTP and WS require an explicit `environment: "development"`.

Use `client.replace_endpoints` to accept a complete address group for the same deployment. It returns `revision` and `changed`. An HTTP or media-only change reuses the live connection. A transport change closes the old connection, adopts the new group, and resumes sync and the outbox. Observe `endpointRevision` and `phase` through the connection status. Initialize a new session when changing deployment or app.

Web IndexedDB scopes local state to the initial deployment address group, fixed trusted session routes, app, and account. Register fixed trusted session routes before preparing the first account. Changing or removing a fixed trusted session route after account preparation begins returns a configuration error. Use the address group's service routes for lines that can change through `replace_endpoints`. Switch deployments by logging out and initializing with the new deployment's address group and trusted routes. Use the same initial configuration when restarting the same deployment.

The public build ships messaging, conversations, media, long connections, and the plugin host.
The commercial runtime owns routing, signed recovery and application updates. It initializes Core with one address group and submits replacements through the same endpoint API.
The Core plugin host and update-provider interfaces are available to integrators.

## Binding runtime

Bindings all enter the current typed SDK through the `BindingRequest` of the
`bindings/shared` crate. This shared runtime only wires up routes that have been
explicitly migrated to vNext; the old prototype JSON routes are not revived for
compatibility.

```rust
let response = flare_im_core_engine_bindings_runtime::invoke_json(
    &client,
    r#"{"route":"sdk.state","params":{}}"#,
).await;
```

Contract sources live in `bindings/contract/*.json`; after editing them, run
`rtk cargo xtask codegen` to regenerate the tables.

Read messages from JSON through `IMMessage::from_json_str` /
`IMMessage::from_json_value`, and message content on its own through
`Elem::from_json_value`, rather than with a `serde_json` call of your own. They
read exactly as `serde_json` does; being compiled once in this crate, they keep a
single copy of the (recursive) message reader in builds that link several crates,
such as the browser bundle.

## Plugin page command recovery

An explicit page action with `command.mode: "observe"` checks a stored intent
through its currently declared query. The SDK refreshes the authorized catalog
and requires the target in both `operations` and `queryOperations`; a missing
query descriptor fails closed. It sends the saved command ID, capability ID and
exact payload, ignoring caller replacements, and verifies the query envelope,
original identity and canonical payload digest before completing the journal by
compare-and-set. It never resends the original write or prepares a new intent.

A verified terminal business rejection remains `success: false` with its
original error code. `NotFound`, mismatched receipts and transport errors keep
the original outcome unknown and prevent acknowledgement. Known answers are
reused without a query; only an original successful answer follows its saved
continuation. Admin documents do not support this client-journal mode and reject
it during manifest validation. The separate `reconcile_plugin_command` API keeps
its existing frozen-query contract.

## Event system

Events uniformly use `SdkEvent`:

- `EventBus::subscribe()` provides a typed Rust event stream.
- Message-mutation events come from the `event.proto` oneof payload;
  typing/presence do not consume `conversation_seq` and travel over the DATA
  realtime channel.
- Plugin realtime packets (`DataPacket.capability`, `im.realtime.deliver`)
  surface as `SdkEvent::Plugin(PluginEvent::Realtime)`: expired packets and
  payloads that are not JSON objects are dropped. The app's
  `flare.plugin.catalog` / `changed` notice invalidates in-flight catalog reads
  and schedules a background refresh after a jittered delay. The account's
  local catalog backs the composer, account and scan lists.
  `PluginEvent::CatalogChanged` signals a change to the catalog content or
  an entry's availability. Bindings emit these events as `plugin.realtime` (7001,
  `im://plugin_realtime`) and `plugin.catalog_changed` (7002,
  `im://plugin_catalog_changed`).
- `bindings/contract/events.json` maintains cross-platform event ids, C codes,
  and `im://*` names.
- Custom business events go through `ExtensionEvent` or `MessageEvent::Custom`;
  their payload bytes are opaque to the core.

## Local reads and freshness

Ordinary local conversation and message queries return `ReadResult<T>` in
Rust. The SDK bindings preserve the completed sync checkpoint as `freshness`
alongside the named result field. An absent lookup has a null result and
still includes the checkpoint. Conversation summaries use the account
checkpoint. Message windows and conversation-scoped searches use the
conversation checkpoint.

## Outbox and sync

- On send, the message is first written to a bounded pending outbox; while
  offline it is only enqueued, and it is sent immediately only once `Ready` and
  the transport is connected.
- A local picture or voice message queues its source with the preview. On reconnect
  or reopening a persistent account, the engine resumes the upload and replaces
  the queued payload with the remote reference under the same client message ID.
  Keep the source readable until the upload finishes. An expired browser object
  URL or a removed recording cannot be restored from its locator alone.
- An album prepares each local picture before enqueueing. Compressed JPEGs are
  queued as inline sources, so retrying an upload reuses the same bytes and
  dimensions. Original, animated and unsupported files keep their sources.
  The album uploads one file per local picture and carries its blurhash when
  available. `send_original` applies to the whole album.
- Both `SendAck` accepted and error converge the local message state and remove
  the pending entry.
- When a realtime downstream message reveals a `conversation_seq` gap, the gap
  is recorded and back-filled via a single-conversation sync request.
- Conversation-list pagination uses the server's string cursor; the local
  adapter only parses the numeric watermark when needed.
- Warm startup checks critical events for up to 20 conversations in descending
  `last_message_at` order. This shares the message scheduler's first-screen
  window plus margin. Older conversations keep their event cursors. Reconnect
  and other catch-up runs still use the full list and their usual cursor checks.
- `SyncRes` / `EventEnvelope` fields are currently authoritative on
  `max_conversation_seq`, `next_cursor`, and the oneof payload.

### Operations outside the outbox while disconnected

Only message sends go through the outbox. Three other kinds of writes work
without a connection, the same way: they apply locally first, keep an intent in
the account store that survives a restart, and send it when the link is back.

- **Read marks** (`mark_read`): the conversation keeps the highest pending read
  position and the read-state sync pushes it until the server's read position
  confirms it.
- **Reactions and delete-for-me** (`add_reaction`, `remove_reaction`,
  `delete_for_self`): the reaction shows and the message disappears at once.
  The intent stays queued until the server answers the event; a send whose
  answer never comes is sent again on the next connection, and the server keeps
  one reaction per user and emoji, so a retry leaves one reaction. Only the
  final state per target is kept: a reaction added and removed while offline
  sends nothing. The call returns `Ok` while the action waits for the link.
  When the server refuses a reaction, Core takes it back locally and publishes
  `ReactionChanged`; the call that sent it returns `MESSAGE_SEND_FAILED`. A
  refused delete-for-me stays hidden, because it only changes this user's view.

Recall, edit, two-way delete, pin/mark, burn-after-read opens
(`mark_read_and_burn`), sync requests and custom data are sent directly and are
not queued. Recall and edit cannot apply locally first, so
with no connection they wait up to 10 s for the link to come back; after that
they fail with `NOT_CONNECTED` ("网络不可用，稍后再试") and leave local state
unchanged. The other direct operations fail at once while the long connection
is down (including while the reconnect watcher is still backing off). None of
them reconnects on its own; the watcher is the only reconnect path. Branch on
the error code, not the message:

| Code | Meaning | Suggested app handling |
| --- | --- | --- |
| `NOT_CONNECTED` (C ABI `FLARE_ERR_NOT_CONNECTED`) | No usable connection: disconnected, reconnecting, or the server ended the session (`DEVICE_CONFLICT` / `APP_UNAVAILABLE`, reported as `KickedOff`) | Show "not connected"; retry after the state returns to `Ready` |
| `OPERATION_TIMEOUT` (C ABI `FLARE_ERR_OPERATION_TIMEOUT`) | The send did not complete in time | Show a timeout; the server may still have applied it, so refresh before retrying |
| `CONNECTION_FAILED` (sync requests: `GENERAL_ERROR`; the C ABI currently reports both as `FLARE_ERR_INTERNAL`) | The write failed, e.g. the connection dropped mid-send | Treat as a transient failure; retry after `Ready` |

Typing indicators are best effort: while disconnected they are dropped and the
call still returns `Ok`.

### Network recovery

Use `connection.disconnect` to stop the link and automatic recovery. The current
account, local queries, event subscriptions, and outbox remain active. Call
`sdk.connect` for that account to resume sending and confirming queued messages.
An omitted token reuses the session credential or managed authentication.
`sdk.logout` ends the account session and clears its credentials.

Platform adapters report network availability through `connection.notify_network_change` as raw facts, without debouncing. When a live connection hears "no network", Core waits 2 s before it reports `waitingForNetwork` and pauses the outbox, so the brief drop during a Wi-Fi/cellular handover is invisible. When the network returns, Core resumes the outbox at once and probes the connection in parallel; resent messages are idempotent by `client_msg_id`. A connection that fails after it was online is reconnected immediately (within 300 ms of jitter) and reported as `switching`; only a failed round backs off, capped at 30 s in the foreground. A message enqueued while the link is backing off in the foreground starts a round at once. Core reconnects to the configured transport address when it needs a fresh link. A host can submit a new address group while a session is active. The status event includes the accepted `endpointRevision` so a commercial host can associate a failed attempt with the correct address group.

## Bindings

| Binding | Directory | Verification |
| --- | --- | --- |
| C ABI | `bindings/c` | `cargo check -p flare-im-core-engine-ffi --all-targets` |
| Tauri | `bindings/tauri` | `cargo check -p flare-im-core-engine-tauri` |
| Archived UniFFI placeholder | `bindings/uniffi` | Excluded from the workspace and production verification. Native clients use C ABI. |
| Wasm | `bindings/wasm` | `cargo check -p flare-im-core-engine-wasm --target wasm32-unknown-unknown` |

## Development verification

```bash
rtk make fmt-check
rtk cargo check --workspace --all-features --all-targets
rtk cargo test --workspace --all-features
rtk cargo check -p flare-im-core-engine-wasm --target wasm32-unknown-unknown --all-features
rtk cargo clippy --workspace --all-targets --all-features -- -D warnings
rtk proxy python3 scripts/check_perf_baseline.py
```

## Server integration testing

Build the Core Server binaries into the workspace's shared `target/debug` directory.
`scripts/live_stack.py` documents the runtime tools and container images required to start
an isolated Core stack with two real WebSocket gateways. Run the automated acceptance
cases serially because the tests control those gateways and the push worker.

```bash
export LIVE_STACK_IM=0
rtk proxy python3 scripts/live_stack.py up
eval "$(rtk proxy python3 scripts/live_stack.py env)"
rtk cargo test --locked --test reachability_acceptance -- --ignored --test-threads=1 --nocapture --skip manual_send_to_the_device_under_test
rtk proxy python3 scripts/live_stack.py down
```

## License

Apache License 2.0, same as the underlying `flare-im-transport` — see the license file in
its repository.

---

## Next steps

| What you want | Where to go |
|---|---|
| **Run it in five minutes** | [QUICKSTART](https://github.com/flare-im/flare-im-core-server/blob/main/docs/QUICKSTART.md) — start the server, hand-sign a token, get a call through, **no self-built user system required** |
| Wire in your own user system | Verify the user session in the backend and exchange it for a Core application token |
| Add your own business rules | The 9 `flare-im-hooks` extension points: PreSend / PostSend / Delivery / Recall / MessageRead / MessageReaction / ConversationLifecycle / ConversationMember / GetConversationParticipants |
| Build a UI | [`@flareim/design-vue`](https://www.npmjs.com/package/@flareim/design-vue) — 107 components, one contract consistent across four platforms |
| Report a security issue | [SECURITY.md](.github/SECURITY.md) — **please do not open a public issue** |

## When you need an account system and IM business features

The open-source part is **communication infrastructure**. If what you need is a
ready-made account system, friend relationships, group governance (roles /
join approval / muting), or a moments/feed, those live in the commercial
modules — building this layer yourself usually takes months and is all
communication-unrelated, repetitive work.

Enterprise scenarios additionally cover SSO / org directory / audit export /
data residency / SLA support.

Inquiries: `flare1522@163.com`

> For the boundary and its immutable guarantees, see
> [GOVERNANCE](https://github.com/flare-im/flare-im-core-server/blob/main/.github/GOVERNANCE.md).
> In short: **what is already open-sourced will not be taken back, and the auth
> and hooks contracts stay open forever — they will never be crippled to force
> payment.**

## Change Ownership

Keep send, storage, ordering, and sync behavior in the Rust engine. For platform packaging and integration, follow [flare-im-core-sdk](https://github.com/flare-im/flare-im-core-sdk) and the reference apps ([Web](https://github.com/flare-im/flare-core-web-demo), [Tauri](https://github.com/flare-im/flare-core-tauri-demo), [Flutter](https://github.com/flare-im/flare-core-flutter-demo), [Android](https://github.com/flare-im/flare-core-android-demo), [iOS](https://github.com/flare-im/flare-core-ios-demo)).
