# Message search contract

`message.search_by_query` takes a `MessageSearchQuery` and dispatches to
`MessageApi::search_by_query` through the shared WASM, C FFI and native binding.
Omit `conversationId` to search across conversations in the active account.

Search reads only the local index. The response includes `messages` and
`freshness`, including on an empty result. With a non-blank `conversationId`,
freshness reports the current account's checkpoint for that conversation.
Cross-conversation search reports unknown freshness.

Query constraints combine with AND: conversation, sender, time range (inclusive),
keyword, recalled visibility, and type selection. Multiple kinds combine with OR.
An empty kinds array or `message` means no type restriction. `text` includes Text,
RichText and Quote; `image` includes Image and ImageGroup; `media` includes Image,
ImageGroup, Video, Audio and File. A JPG sent as a File remains in the File category;
classification uses the canonical message type, not the filename extension.

Filtering runs before sorting and limit (clamped to 1–200). Recalled messages are
excluded by default. Empty keywords permit a type-only query. Memory search uses
case-insensitive substring matching over typed searchable content and contentText;
SQLite retains its existing FTS/short-keyword plan. Both reuse the same type mapping
and typed content extraction. Search time is createdAt, falling back to
clientCreatedAt, then local sortTs. Results order by that time descending and then
conversationSeq descending.

Web IndexedDB searches the hot cache and durable rows using the same filters and
ranking. Scoped queries read conversation pages. For account-wide search, the
Engine calls `readMessages` with `kind: "search"`, the account partition, a
`limit` of at most 256, and the previous page's optional `afterKey`. The host
replies with `{ messages, nextCursor? }`, ordered by the durable primary key
within that partition. An absent cursor ends the scan. The Engine keeps one page
and the top results in memory. Storage implementations without full-query support
return OperationNotSupported. The empty fixture store returns an empty result.

Regression commands:

```sh
cargo test -p flare-im-core-engine --lib
cargo test -p flare-im-core-engine --features storage-sqlite --lib search
cargo test -p flare-im-core-engine-bindings-runtime --lib
cargo xtask core-codegen-check
```

In the client SDK checkout, after building WASM:

```sh
node scripts/check-wasm-search-filters.mjs
node scripts/check-wasm-search-filters.mjs https://118-107-9-221.sslip.io
```

The browser matrix loads isolated fixture messages through the storage host,
exercises both query scopes, all seven categories and compound
conditions, and never sends fixture messages to the production server.
