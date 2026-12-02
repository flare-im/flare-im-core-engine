# Core Engine source layout

The [engine boundary](../README.md#target-engine-boundary) describes public capabilities. The workspace standard layout §4.3 defines the fixed source shape and dependency direction.

```text
src/
├── lib.rs
├── api/                       device, account and capability handles
├── domain/                    subdomain models, policies, events and ports
├── application/
│   ├── commands/              write and sync use cases by subdomain
│   └── queries/               local query views and projections by subdomain
├── runtime/
│   ├── assembler/             composition root
│   ├── session/                account lifetime and generation ownership
│   ├── link/                  connection and reconnect state
│   ├── dispatcher/            live inbound dispatch
│   ├── reliable_queue/        persisted outbox and confirmation
│   ├── sync/                  scheduling and protocol coordination
│   ├── timeline/view/         live window ownership
│   ├── media/                 account-scoped active transfers
│   ├── event_bus/             bounded event delivery
│   ├── notification/          push lifecycle
│   ├── extension/             host and plugin execution
│   ├── presence/              online state subscription
│   ├── engine.rs
│   └── executor.rs            task and timer primitives
├── infrastructure/
│   ├── protocol/{codec,wire}/
│   ├── transport/{socket,http}/
│   ├── persistence/
│   └── platform/
├── extension/                 host, storage and plugin contracts
├── events/                    event types, selectors and subscription contracts
└── error.rs
```

The fixed subdomains are `config`, `session`, `link`, `message`, `content`, `conversation`, `timeline`, `sync`, `media`, `people`, `presence`, and `notification`. Each application and runtime module owns the subdomains and support modules it implements. `domain/transaction.rs` holds cross-subdomain transaction contracts.

Application uses domain ports, events and extension contracts. Runtime assembles these with infrastructure and owns task lifetime. Infrastructure implements domain ports and storage adapter contracts. Unit test implementations live under [`tests/unit/`](../tests/unit/).

See the [cross-platform integration](../docs/CROSS_PLATFORM_RUNTIME_ARCHITECTURE.md) and [infrastructure paths](infrastructure/README.md) for host and I/O entry points.
