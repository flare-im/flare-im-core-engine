# Session and invocation recovery

The Rust IMClient owns local session identity independently of transport state.
After `prepare`, local message queries are available while disconnected or
reconnecting. This does not authorize network requests or imply the transport is
ready. Logout, account replacement and authentication termination invalidate old
facades. Each facade snapshot carries the generation at which it was captured;
bindings must never label an old snapshot with the current generation.

Account-scoped operations are fenced before execution and at result delivery.
A queued connect, disconnect, reconnect, logout or uninit for a retired
generation fails with `NotConnected`, including after a same-account prepare.
An event bridge for a retired account cannot replace a newer bridge.

## Explicit lifecycle

- `connection.disconnect` takes no input and succeeds after the link is idle.
  Repeated calls succeed, including with no active account. The operation stops
  link recovery until an explicit `sdk.connect`. Account credentials, local
  query and send APIs, queued sends and subscriptions remain available.
- `sdk.connect` takes the prepared account's `userId` and an optional
  `token`. Omit the token to reuse the active credential or managed auth.
  Connecting without a prepared account or with a different account returns
  `NotConnected`. A successful call can leave the link waiting for the network
  or retrying. Observe `connection://status` for readiness. The outbox resumes
  after link authentication and retries unconfirmed messages by the same ID.
- `sdk.logout` takes no input. It ends the account session, clears its local
  credentials and retires its handles and subscriptions. Once it returns,
  prepare a session again before calling `sdk.connect`.
- `sdk.is_connected` and `sdk.session_active` are local snapshots of link and
  account state. After an explicit disconnect, an active account reports
  `false` for the link and `true` for the session.

## Web/WASM

The TypeScript adapter admits interactive calls immediately and defers background
admission by a browser turn. Both can continue while earlier invocations await
I/O. The caller receives the existing operation deadline. After a five-second
grace period the adapter resolves that invocation's optional cancellation promise,
then waits another five seconds. If the invocation still has not settled, subsequent operations fail with
`wasm.recovery_pending` until it settles. No timeout silently replaces a runtime,
replays login, or invents a connected state. Session predicates return the core's
boolean without overriding it using cached connection events.

Deadline cancellation is scoped to one invocation. Explicit handle shutdown
cancels pending ordinary invocations for that handle. `sdk.*`, `connection.*`
and extension lifecycle operations are excluded from cancellation because
their futures can temporarily own an engine. Cancelling an ordinary invocation
releases its local waiter. Remote writes may already have committed and must not
be replayed automatically.

Event callbacks are registered per runtime. Explicit disposal removes that
runtime's callback and event bridge, cancels ordinary pending invocations, and
awaits logout. Logout alone retains the event callback for subsequent login.

The WASM executor is cooperative. A single browser-local driver polls independent
invocation tasks. A per-handle lock orders account and link transitions while
ordinary work continues with the core's session-generation fences. A blocked
JavaScript thread or non-yielding WASM code cannot be recovered by a JavaScript
timer. Worker termination/isolation is outside this implementation. Disposing a
runtime is not a promise of recovery from a permanently stuck lifecycle future.

## Native C FFI

Ordinary invocations have a 120-second local deadline and complete once with
`OperationTimeout` when exceeded. Lifecycle operations are excluded. Releasing a
handle cancels ordinary pending invocations and schedules logout. Results from
an obsolete session generation are rejected. The instance is never silently
replaced, and writes are never automatically replayed on timeout.

Global hard reset disables outstanding result callbacks before releasing
instances, preventing later completions from targeting invalid host callback
addresses. Hosts must coordinate reset with callback execution; this atomic gate
does not revoke a callback already executing on another thread.

Android JNI, Apple and Flutter inherit shared Rust session/generation behavior.
The additional deadline and callback gate described here apply to C FFI consumers;
they do not imply a new timeout policy for every other native binding.

## Regression coverage

- Prepared/disconnected sessions can search local messages.
- Preparing another account advances generation and invalidates old APIs.
- Logout invalidates current APIs.
- Runtime cancellation does not affect another runtime or future invocations.
- Lifecycle futures are not cancelled while owning the engine.
- Web timeout retains the authenticated instance and permits queries after cancellation.
- A timed-out call receives targeted cancellation. Other in-flight calls continue.
- Unacknowledged cancellation blocks new calls until the original invocation settles.
- A cached Ready event never changes a core false session predicate to true.
- Native timeout and release complete waiting queries once; hard reset suppresses callbacks.

## Validation (2026-09-09)

- Core SDK library: 465 tests passed.
- Shared bindings runtime: 48 tests passed, including delayed old-account cache installation.
- C FFI library: 11 tests passed.
- TypeScript Web bridge/client/priority: 13 tests passed; TypeScript typecheck passed.
- `cargo xtask bridge-check` passed.
- `cargo xtask build wasm` and Web example `npm run build:web` passed.
- Client SDK `node scripts/check-wasm-session-recovery.mjs` passed in Chromium
  against the compiled WASM: offline search, cancellation and subsequent search,
  independent instances, disposal, and logout invalidation.
- Web dist JS/WASM bytes match the generated WASM package.

The browser regression requires a browser environment. A preliminary bare Node
probe stalled during prepare and was stopped; Node is not substituted for the
browser's window/timer runtime in this validation.

No production deployment or Android/iOS/Flutter device validation was performed.
Native consumers must rebuild and distribute their corresponding native artifacts
to receive the shared Rust changes; changing the Web dist cannot update them.
