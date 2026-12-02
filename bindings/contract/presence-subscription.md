# Presence subscription

`presence.subscribe` accepts a session-scoped registration of up to 100 distinct user IDs through the existing binding. IDs are trimmed and deduplicated. An empty registration leaves the current set intact. Repeated registrations add users while retaining the same bound. The call completes when the Engine accepts the registration. The first synchronization of a user's cache entry and subsequent changes emit events on the existing presence feed. Retiring the session closes the watch.

The Engine opens `POST /api/v1/presence/users/watch` with the current Core user credential and `{ userIds, cursor? }`. The gateway uses the verified application and user identity to open an Online subscription before reading that application's snapshot. The cursor represents the watched users' online state and device sessions. It grants no authorization.

The gateway returns `{ cursor, presences }` in its standard response envelope. It sends a snapshot when the cursor is absent or the state changes. When the watch reaches its idle deadline, it returns a null cursor and an empty map. The Engine retains its last valid cursor across that response and starts the next watch. Session changes or a changed user set cancel the in-flight request. Failed watch requests retry in the background after a short delay while the session remains active.
