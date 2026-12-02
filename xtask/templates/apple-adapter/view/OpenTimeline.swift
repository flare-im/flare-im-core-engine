import Foundation

/// GENERATED. Do not edit by hand.
///
/// Host timeline window over `view.timeline.*` and `view.updated`: the platform form of the engine's
/// `TimelineViewState` (application/queries/timeline_view_state.rs). Updates that arrive before the
/// open answer are kept and replayed; a skipped revision is caught up from `view.timeline.snapshot`;
/// a page call completes once the window reaches the revision that carries the page.
/// Vectors: sdk-spec/golden/view/timeline-arrival.json.

public enum TimelineApply: Sendable {
    case applied
    case snapshotRequired
    case stale
}

/// The row key of a timeline message: the core-computed `timelineKey`.
public func timelineRowKey(_ message: Message) throws -> String {
    guard !message.timelineKey.isEmpty else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "Message.timelineKey is required",
            operation: "view.timeline",
            details: ["field": "Message.timelineKey"]
        )
    }
    return message.timelineKey
}

private func timelineSnapshot(of viewId: String, _ snapshot: ViewSnapshot) throws -> TimelineViewSnapshot {
    guard snapshot.viewType == "timeline" else {
        throw FlareSdkException(
            code: SdkErrorCodes.invalidParameter,
            message: "view \(viewId) is not a timeline view",
            operation: "view.timeline",
            details: ["field": "snapshot.viewType"]
        )
    }
    return try timelineViewSnapshotFromJson(snapshot.data)
}

/// The host window. A new state has not seen the open answer yet: updates are kept until then.
public struct TimelineViewState: Sendable {
    public private(set) var viewId = ""
    public private(set) var revision: UInt64 = 0
    public private(set) var rows: [Message] = []
    public private(set) var hasOlder = false
    public private(set) var hasNewer = false
    public private(set) var attachedToLatest = false
    public private(set) var conversation: Conversation?
    public private(set) var anchorKey: String?
    public private(set) var freshness: TimelineFreshness?
    public private(set) var isOpen = false
    private var newest: UInt64 = 0
    private var early: [ViewUpdate] = []

    public init() {}

    public init(viewId: String, revision: UInt64, snapshot: TimelineViewSnapshot) {
        take(viewId, revision, snapshot)
    }

    /// A newer revision is known: read `view.timeline.snapshot`.
    public var needsSnapshot: Bool { isOpen && newest > revision }

    /// The `view.timeline.open` answer: builds the window, then replays the kept updates.
    public mutating func open(_ response: ViewOpenResponse) throws {
        let snapshot = try timelineSnapshot(of: response.viewId, response.snapshot)
        let kept = early
        early = []
        newest = 0
        freshness = nil
        take(response.viewId, response.revision, snapshot)
        for update in kept { _ = try receive(update) }
    }

    /// One `view.updated` event; nil while it is kept for the open answer.
    public mutating func receive(_ update: ViewUpdate) throws -> TimelineApply? {
        guard isOpen else {
            early.append(update)
            return nil
        }
        guard update.viewId == viewId else { return .stale }
        return try apply(update)
    }

    /// A `view.timeline.snapshot` answer: replaces the window unless older or of another view.
    public mutating func replace(_ response: ViewOpenResponse) throws -> TimelineApply {
        let snapshot = try timelineSnapshot(of: response.viewId, response.snapshot)
        guard response.viewId == viewId, response.revision >= revision else { return .stale }
        take(response.viewId, response.revision, snapshot)
        return .applied
    }

    /// A page answer: the page is in `page.revision`.
    public mutating func paged(_ page: TimelineViewPageResponse) {
        if page.viewId == viewId { newest = max(newest, page.revision) }
    }

    /// The window rules (viewId not checked).
    public mutating func apply(_ update: ViewUpdate) throws -> TimelineApply {
        guard update.revision > revision else { return .stale }
        newest = max(newest, update.revision)
        guard update.revision == revision + 1 else { return .snapshotRequired }
        if update.kind == "snapshot", let whole = update.snapshot, whole.viewType == "timeline" {
            take(viewId, update.revision, try timelineViewSnapshotFromJson(whole.data))
            return .applied
        }
        guard update.kind == "delta", let delta = update.delta, delta.viewType == "timeline" else {
            return .snapshotRequired
        }
        let removed = Set(delta.remove ?? [])
        var fresh: [String: Message] = [:]
        for row in delta.upsert ?? [] { fresh[try timelineRowKey(row)] = row }
        var next = delta.prepend ?? []
        for row in rows {
            let key = try timelineRowKey(row)
            if !removed.contains(key) { next.append(fresh[key] ?? row) }
        }
        next += delta.append ?? []
        if let order = delta.reorder {
            var byKey: [String: Message] = [:]
            for row in next { byKey[try timelineRowKey(row)] = row }
            next = order.compactMap { byKey.removeValue(forKey: $0) }
        }
        rows = next
        hasOlder = delta.hasOlder ?? false
        hasNewer = delta.hasNewer ?? false
        attachedToLatest = delta.attachedToLatest ?? false
        if let header = delta.conversation { conversation = header }
        revision = update.revision
        return .applied
    }

    private mutating func take(_ viewId: String, _ revision: UInt64, _ snapshot: TimelineViewSnapshot) {
        self.viewId = viewId
        self.revision = revision
        rows = snapshot.messages
        hasOlder = snapshot.hasOlder
        hasNewer = snapshot.hasNewer
        attachedToLatest = snapshot.attachedToLatest
        conversation = snapshot.conversation
        anchorKey = snapshot.anchorKey
        freshness = snapshot.freshness ?? freshness
        isOpen = true
        newest = max(newest, revision)
    }
}

public protocol TimelineListener: AnyObject, Sendable {
    /// The window changed.
    func timelineChanged(_ state: TimelineViewState)
    /// Applying an update or a snapshot read it started failed; the next skipped revision reads again.
    func timelineFailed(_ error: Error)
}

/// One open timeline view: subscribes before it opens, applies updates in arrival order, closes once.
public actor OpenTimeline {
    /// Snapshot reads per catch-up before the next update has to start another.
    private static let snapshotReads = 3

    private let client: any FlareImClientProtocol
    private let listener: any TimelineListener
    public private(set) var state = TimelineViewState()
    private var subscription: (any EventSubscription)?
    private var pump: Task<Void, Never>?
    private var catchingUp: Task<Void, Error>?
    private var closed = false

    private init(client: any FlareImClientProtocol, listener: any TimelineListener) {
        self.client = client
        self.listener = listener
    }

    /// Subscribes to `view.updated`, opens the view and catches up; unsubscribes when the open fails.
    public static func open(
        _ client: any FlareImClientProtocol,
        request: OpenTimelineViewRequest,
        listener: any TimelineListener
    ) async throws -> OpenTimeline {
        let timeline = OpenTimeline(client: client, listener: listener)
        let (updates, sink) = AsyncStream<ViewUpdate>.makeStream()
        let subscription = client.events.onViewUpdated { sink.yield($0) }
        await timeline.listen(subscription, updates)
        do {
            try await timeline.opened(try await client.views.openTimeline(request))
        } catch {
            await timeline.stop()
            throw error
        }
        return timeline
    }

    public func loadOlder(messageLimit: UInt32 = 40) async throws -> TimelineViewPageResponse {
        try await page(client.views.loadOlderTimeline(LoadOlderTimelineViewRequest(viewId: state.viewId, messageLimit: messageLimit)))
    }

    public func loadNewer(messageLimit: UInt32 = 40) async throws -> TimelineViewPageResponse {
        try await page(client.views.loadNewerTimeline(LoadNewerTimelineViewRequest(viewId: state.viewId, messageLimit: messageLimit)))
    }

    public func jumpToLatest() async throws -> TimelineViewPageResponse {
        try await page(client.views.jumpToLatestTimeline(TimelineViewRequest(viewId: state.viewId)))
    }

    public func close() async throws {
        guard !closed else { return }
        stop()
        _ = try await client.views.close(CloseViewRequest(viewId: state.viewId))
    }

    private func listen(_ subscription: any EventSubscription, _ updates: AsyncStream<ViewUpdate>) {
        self.subscription = subscription
        pump = Task { [weak self] in
            for await update in updates { await self?.receive(update) }
        }
    }

    private func stop() {
        closed = true
        subscription?.unsubscribe()
        pump?.cancel()
    }

    private func opened(_ response: ViewOpenResponse) async throws {
        try state.open(response)
        listener.timelineChanged(state)
        if state.needsSnapshot { try await catchUp() }
    }

    private func receive(_ update: ViewUpdate) async {
        guard !closed else { return }
        do {
            if try state.receive(update) == .applied { listener.timelineChanged(state) }
            if state.needsSnapshot { try await catchUp() }
        } catch {
            listener.timelineFailed(error)
        }
    }

    private func page(_ page: TimelineViewPageResponse) async throws -> TimelineViewPageResponse {
        state.paged(page)
        if state.needsSnapshot { try await catchUp() }
        return page
    }

    /// Reads the snapshot until the window reaches the newest known revision; one read at a time.
    private func catchUp() async throws {
        if let running = catchingUp { return try await running.value }
        let task = Task<Void, Error> {
            defer { catchingUp = nil }
            for _ in 0..<Self.snapshotReads where state.needsSnapshot && !closed {
                let response = try await client.views.timelineSnapshot(TimelineViewRequest(viewId: state.viewId))
                if try state.replace(response) == .applied { listener.timelineChanged(state) }
            }
        }
        catchingUp = task
        try await task.value
    }
}
