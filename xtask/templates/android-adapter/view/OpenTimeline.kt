package com.flare.im.adapter.view

/** GENERATED. Do not edit by hand. */

import com.flare.im.adapter.codec.timelineViewSnapshotFromJson
import com.flare.im.api.FlareImClient
import com.flare.im.bridge.FlareSdkException
import com.flare.im.contract.SdkErrorCodes
import com.flare.im.listener.EventSubscription
import com.flare.im.model.command.CloseViewRequest
import com.flare.im.model.command.LoadNewerTimelineViewRequest
import com.flare.im.model.command.LoadOlderTimelineViewRequest
import com.flare.im.model.command.OpenTimelineViewRequest
import com.flare.im.model.command.TimelineViewRequest
import com.flare.im.model.entity.Conversation
import com.flare.im.model.entity.Message
import com.flare.im.model.entity.TimelineFreshness
import com.flare.im.model.entity.TimelineViewSnapshot
import com.flare.im.model.entity.ViewSnapshot
import com.flare.im.model.entity.ViewUpdate
import com.flare.im.model.response.TimelineViewPageResponse
import com.flare.im.model.response.ViewOpenResponse
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

// Host timeline window over `view.timeline.*` and `view.updated`: the platform form of the engine's
// `TimelineViewState` (application/queries/timeline_view_state.rs). Updates that arrive before the
// open answer are kept and replayed; a skipped revision is caught up from `view.timeline.snapshot`;
// a page call completes once the window reaches the revision that carries the page.
// Vectors: sdk-spec/golden/view/timeline-arrival.json.

enum class TimelineApply { APPLIED, SNAPSHOT_REQUIRED, STALE }

/** The row key of a timeline message: the core-computed `timelineKey`. */
fun timelineRowKey(message: Message): String {
    if (message.timelineKey.isEmpty()) {
        throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "Message.timelineKey is required",
            operation = "view.timeline",
            details = mapOf("field" to "Message.timelineKey"),
        )
    }
    return message.timelineKey
}

private fun timelineSnapshotOf(viewId: String, snapshot: ViewSnapshot): TimelineViewSnapshot {
    if (snapshot.viewType != "timeline") {
        throw FlareSdkException(
            SdkErrorCodes.INVALIDPARAMETER,
            "view $viewId is not a timeline view",
            operation = "view.timeline",
            details = mapOf("field" to "snapshot.viewType"),
        )
    }
    return timelineViewSnapshotFromJson(snapshot.data)
}

/** The host window. A new state has not seen the open answer yet: updates are kept until then. Not thread-safe. */
class TimelineViewState {
    var viewId: String = ""
        private set
    var revision: Long = 0L
        private set
    /** Replaced, never mutated, on every change. */
    var rows: List<Message> = emptyList()
        private set
    var hasOlder: Boolean = false
        private set
    var hasNewer: Boolean = false
        private set
    var attachedToLatest: Boolean = false
        private set
    var conversation: Conversation? = null
        private set
    var anchorKey: String? = null
        private set
    var freshness: TimelineFreshness? = null
        private set
    var isOpen: Boolean = false
        private set
    private var newest: Long = 0L
    private var early = mutableListOf<ViewUpdate>()

    /** A newer revision is known: read `view.timeline.snapshot`. */
    val needsSnapshot: Boolean get() = isOpen && newest > revision

    /** The `view.timeline.open` answer: builds the window, then replays the kept updates. */
    fun open(response: ViewOpenResponse) {
        val snapshot = timelineSnapshotOf(response.viewId, response.snapshot)
        val kept = early
        early = mutableListOf()
        newest = 0L
        freshness = null
        take(response.viewId, response.revision, snapshot)
        kept.forEach { receive(it) }
    }

    /** One `view.updated` event; null while it is kept for the open answer. */
    fun receive(update: ViewUpdate): TimelineApply? {
        if (!isOpen) {
            early.add(update)
            return null
        }
        if (update.viewId != viewId) return TimelineApply.STALE
        return apply(update)
    }

    /** A `view.timeline.snapshot` answer: replaces the window unless older or of another view. */
    fun replace(response: ViewOpenResponse): TimelineApply {
        val snapshot = timelineSnapshotOf(response.viewId, response.snapshot)
        if (response.viewId != viewId || response.revision < revision) return TimelineApply.STALE
        take(response.viewId, response.revision, snapshot)
        return TimelineApply.APPLIED
    }

    /** A page answer: the page is in `page.revision`. */
    fun paged(page: TimelineViewPageResponse) {
        if (page.viewId == viewId) newest = maxOf(newest, page.revision)
    }

    /** The window rules (viewId not checked). */
    fun apply(update: ViewUpdate): TimelineApply {
        if (update.revision <= revision) return TimelineApply.STALE
        newest = maxOf(newest, update.revision)
        if (update.revision != revision + 1) return TimelineApply.SNAPSHOT_REQUIRED
        val whole = update.snapshot
        if (update.kind == "snapshot" && whole != null && whole.viewType == "timeline") {
            take(viewId, update.revision, timelineViewSnapshotFromJson(whole.data))
            return TimelineApply.APPLIED
        }
        val delta = update.delta
        if (update.kind != "delta" || delta == null || delta.viewType != "timeline") {
            return TimelineApply.SNAPSHOT_REQUIRED
        }
        val removed = delta.remove.orEmpty().toSet()
        val fresh = delta.upsert.orEmpty().associateBy(::timelineRowKey)
        var next = delta.prepend.orEmpty() +
            rows.filter { timelineRowKey(it) !in removed }.map { fresh[timelineRowKey(it)] ?: it } +
            delta.append.orEmpty()
        delta.reorder?.let { order ->
            val byKey = next.associateBy(::timelineRowKey).toMutableMap()
            next = order.mapNotNull { byKey.remove(it) }
        }
        rows = next
        hasOlder = delta.hasOlder ?: false
        hasNewer = delta.hasNewer ?: false
        attachedToLatest = delta.attachedToLatest ?: false
        delta.conversation?.let { conversation = it }
        revision = update.revision
        return TimelineApply.APPLIED
    }

    private fun take(viewId: String, revision: Long, snapshot: TimelineViewSnapshot) {
        this.viewId = viewId
        this.revision = revision
        rows = snapshot.messages
        hasOlder = snapshot.hasOlder
        hasNewer = snapshot.hasNewer
        attachedToLatest = snapshot.attachedToLatest
        conversation = snapshot.conversation
        anchorKey = snapshot.anchorKey
        freshness = snapshot.freshness ?: freshness
        isOpen = true
        newest = maxOf(newest, revision)
    }

    companion object {
        fun fromSnapshot(viewId: String, revision: Long, snapshot: TimelineViewSnapshot): TimelineViewState =
            TimelineViewState().also { it.take(viewId, revision, snapshot) }
    }
}

interface TimelineListener {
    /** The window changed; called under the timeline's lock, read the state and return. */
    fun onChange(state: TimelineViewState)
    /** A snapshot read started by an update failed; the next skipped revision reads again. */
    fun onError(error: Throwable)
}

/** Snapshot reads per catch-up before the next update has to start another. */
private const val SNAPSHOT_READS = 3

/** One open timeline view: subscribes before it opens and closes once. Updates may arrive on any thread. */
class OpenTimeline private constructor(
    private val client: FlareImClient,
    private val scope: CoroutineScope,
    private val listener: TimelineListener,
) {
    private val lock = Any()
    private val state = TimelineViewState()
    private val catchUpLock = Mutex()
    private var subscription: EventSubscription? = null
    @Volatile private var closed = false

    /** Runs [read] with the window under the timeline's lock. */
    fun <T> read(read: (TimelineViewState) -> T): T = synchronized(lock) { read(state) }

    suspend fun loadOlder(messageLimit: Int = 40): TimelineViewPageResponse =
        page(client.views.loadOlderTimeline(LoadOlderTimelineViewRequest(viewId = viewId(), messageLimit = messageLimit)))

    suspend fun loadNewer(messageLimit: Int = 40): TimelineViewPageResponse =
        page(client.views.loadNewerTimeline(LoadNewerTimelineViewRequest(viewId = viewId(), messageLimit = messageLimit)))

    suspend fun jumpToLatest(): TimelineViewPageResponse =
        page(client.views.jumpToLatestTimeline(TimelineViewRequest(viewId = viewId())))

    suspend fun close() {
        if (closed) return
        closed = true
        subscription?.unsubscribe()
        client.views.close(CloseViewRequest(viewId = viewId()))
    }

    private fun viewId(): String = read { it.viewId }

    private fun receive(update: ViewUpdate) {
        if (closed) return
        val needs = synchronized(lock) {
            if (state.receive(update) == TimelineApply.APPLIED) listener.onChange(state)
            state.needsSnapshot
        }
        if (needs) {
            scope.launch {
                try {
                    catchUp()
                } catch (error: Throwable) {
                    listener.onError(error)
                }
            }
        }
    }

    private suspend fun page(page: TimelineViewPageResponse): TimelineViewPageResponse {
        val needs = synchronized(lock) {
            state.paged(page)
            state.needsSnapshot
        }
        if (needs) catchUp()
        return page
    }

    /** Reads the snapshot until the window reaches the newest known revision; one read at a time. */
    private suspend fun catchUp() {
        catchUpLock.withLock {
            repeat(SNAPSHOT_READS) {
                if (closed || !read { it.needsSnapshot }) return
                val response = client.views.timelineSnapshot(TimelineViewRequest(viewId = viewId()))
                synchronized(lock) {
                    if (state.replace(response) == TimelineApply.APPLIED) listener.onChange(state)
                }
            }
        }
    }

    companion object {
        /** Subscribes to `view.updated`, opens the view and catches up; unsubscribes when the open fails. */
        suspend fun open(
            client: FlareImClient,
            request: OpenTimelineViewRequest,
            scope: CoroutineScope,
            listener: TimelineListener,
        ): OpenTimeline {
            val timeline = OpenTimeline(client, scope, listener)
            val subscription = client.events.onViewUpdated { timeline.receive(it) }
            timeline.subscription = subscription
            val response = try {
                client.views.openTimeline(request)
            } catch (error: Throwable) {
                subscription.unsubscribe()
                throw error
            }
            val needs = synchronized(timeline.lock) {
                timeline.state.open(response)
                listener.onChange(timeline.state)
                timeline.state.needsSnapshot
            }
            if (needs) timeline.catchUp()
            return timeline
        }
    }
}
