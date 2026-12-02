/**
 * GENERATED. Do not edit by hand.
 *
 * Host timeline window over `view.timeline.*` and `view.updated`: the platform form of the
 * engine's `TimelineViewState` (application/queries/timeline_view_state.rs). Updates that
 * arrive before the open answer are kept and replayed; a skipped revision is caught up from
 * `view.timeline.snapshot`; a page call completes once the window reaches the revision that
 * carries the page. Vectors: sdk-spec/golden/view/timeline-arrival.json.
 */
import { FlareSdkException } from '../bridge/flareSdkException';
import type { EventSubscription } from '../listener';
import type {
  Conversation,
  Message,
  OpenTimelineViewRequest,
  TimelineFreshness,
  TimelineViewPageResponse,
  TimelineViewSnapshot,
  ViewOpenResponse,
  ViewUpdate,
} from '../model';
import type { FlareImClient } from './client';

export type TimelineApply = 'applied' | 'snapshotRequired' | 'stale';

/** The row key of a timeline message: the core-computed `timelineKey`. */
export function timelineRowKey(message: Message): string {
  if (typeof message.timelineKey !== 'string' || message.timelineKey.length === 0) {
    throw new FlareSdkException('invalidParameter', 'Message.timelineKey is required', 'view.timeline', { field: 'Message.timelineKey' });
  }
  return message.timelineKey;
}

function timelineSnapshotOf(response: ViewOpenResponse): TimelineViewSnapshot {
  if (response.snapshot.viewType !== 'timeline') {
    throw new FlareSdkException('invalidParameter', `view ${response.viewId} is not a timeline view`, 'view.timeline', { field: 'snapshot.viewType' });
  }
  return response.snapshot.data;
}

/** The host window. A new state has not seen the open answer yet: updates are kept until then. */
export class TimelineViewState {
  viewId = '';
  revision = 0;
  rows: readonly Message[] = [];
  hasOlder = false;
  hasNewer = false;
  attachedToLatest = false;
  conversation?: Conversation;
  anchorKey?: string;
  freshness?: TimelineFreshness;
  private opened = false;
  private newest = 0;
  private early: ViewUpdate[] = [];

  static fromSnapshot(viewId: string, revision: number, snapshot: TimelineViewSnapshot): TimelineViewState {
    const state = new TimelineViewState();
    state.take(viewId, revision, snapshot);
    return state;
  }

  get isOpen(): boolean {
    return this.opened;
  }

  /** A newer revision is known: read `view.timeline.snapshot`. */
  get needsSnapshot(): boolean {
    return this.opened && this.newest > this.revision;
  }

  /** The `view.timeline.open` answer: builds the window, then replays the kept updates. */
  open(response: ViewOpenResponse): void {
    const snapshot = timelineSnapshotOf(response);
    const early = this.early;
    this.early = [];
    this.newest = 0;
    this.freshness = undefined;
    this.take(response.viewId, response.revision, snapshot);
    for (const update of early) this.receive(update);
  }

  /** One `view.updated` event; `undefined` while it is kept for the open answer. */
  receive(update: ViewUpdate): TimelineApply | undefined {
    if (!this.opened) {
      this.early.push(update);
      return undefined;
    }
    if (update.viewId !== this.viewId) return 'stale';
    return this.apply(update);
  }

  /** A `view.timeline.snapshot` answer: replaces the window unless older or of another view. */
  replace(response: ViewOpenResponse): TimelineApply {
    const snapshot = timelineSnapshotOf(response);
    if (response.viewId !== this.viewId || response.revision < this.revision) return 'stale';
    this.take(response.viewId, response.revision, snapshot);
    return 'applied';
  }

  /** A page answer: the page is in `page.revision`. */
  paged(page: TimelineViewPageResponse): void {
    if (page.viewId === this.viewId) this.newest = Math.max(this.newest, page.revision);
  }

  /** The window rules (viewId not checked). */
  apply(update: ViewUpdate): TimelineApply {
    if (update.revision <= this.revision) return 'stale';
    this.newest = Math.max(this.newest, update.revision);
    if (update.revision !== this.revision + 1) return 'snapshotRequired';
    if (update.kind === 'snapshot' && update.snapshot?.viewType === 'timeline') {
      this.take(this.viewId, update.revision, update.snapshot.data);
      return 'applied';
    }
    const delta = update.delta;
    if (update.kind !== 'delta' || delta?.viewType !== 'timeline') return 'snapshotRequired';
    const removed = new Set(delta.remove ?? []);
    const fresh = new Map((delta.upsert ?? []).map((row) => [timelineRowKey(row), row] as const));
    let rows = [
      ...(delta.prepend ?? []),
      ...this.rows
        .filter((row) => !removed.has(timelineRowKey(row)))
        .map((row) => fresh.get(timelineRowKey(row)) ?? row),
      ...(delta.append ?? []),
    ];
    if (delta.reorder) {
      const byKey = new Map(rows.map((row) => [timelineRowKey(row), row] as const));
      rows = delta.reorder.flatMap((key) => {
        const row = byKey.get(key);
        byKey.delete(key);
        return row ? [row] : [];
      });
    }
    this.rows = rows;
    this.hasOlder = delta.hasOlder ?? false;
    this.hasNewer = delta.hasNewer ?? false;
    this.attachedToLatest = delta.attachedToLatest ?? false;
    if (delta.conversation) this.conversation = delta.conversation;
    this.revision = update.revision;
    return 'applied';
  }

  private take(viewId: string, revision: number, snapshot: TimelineViewSnapshot): void {
    this.viewId = viewId;
    this.revision = revision;
    this.rows = snapshot.messages;
    this.hasOlder = snapshot.hasOlder;
    this.hasNewer = snapshot.hasNewer;
    this.attachedToLatest = snapshot.attachedToLatest;
    this.conversation = snapshot.conversation;
    this.anchorKey = snapshot.anchorKey;
    this.freshness = snapshot.freshness ?? this.freshness;
    this.opened = true;
    this.newest = Math.max(this.newest, revision);
  }
}

export interface TimelineListener {
  /** The window changed. */
  onChange(state: TimelineViewState): void;
  /** A snapshot read started by an update failed; the next skipped revision reads again. */
  onError(error: unknown): void;
}

/** Snapshot reads per catch-up before the next update has to start another. */
const SNAPSHOT_READS = 3;

/** One open timeline view: subscribes before it opens and closes once. */
export class OpenTimeline {
  readonly state = new TimelineViewState();
  private subscription?: EventSubscription;
  private catchingUp?: Promise<void>;
  private closed = false;

  private constructor(
    private readonly client: Pick<FlareImClient, 'views' | 'events'>,
    private readonly listener: TimelineListener,
  ) {}

  static async open(
    client: Pick<FlareImClient, 'views' | 'events'>,
    request: OpenTimelineViewRequest,
    listener: TimelineListener,
  ): Promise<OpenTimeline> {
    const timeline = new OpenTimeline(client, listener);
    timeline.subscription = client.events.onViewUpdated((update) => timeline.receive(update));
    try {
      const response = await client.views.openTimeline(request);
      timeline.state.open(response);
    } catch (error) {
      timeline.subscription.unsubscribe();
      throw error;
    }
    listener.onChange(timeline.state);
    if (timeline.state.needsSnapshot) await timeline.catchUp();
    return timeline;
  }

  loadOlder(messageLimit = 40): Promise<TimelineViewPageResponse> {
    return this.page(this.client.views.loadOlderTimeline({ viewId: this.state.viewId, messageLimit }));
  }

  loadNewer(messageLimit = 40): Promise<TimelineViewPageResponse> {
    return this.page(this.client.views.loadNewerTimeline({ viewId: this.state.viewId, messageLimit }));
  }

  jumpToLatest(): Promise<TimelineViewPageResponse> {
    return this.page(this.client.views.jumpToLatestTimeline({ viewId: this.state.viewId }));
  }

  async close(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    this.subscription?.unsubscribe();
    await this.client.views.close({ viewId: this.state.viewId });
  }

  private receive(update: ViewUpdate): void {
    if (this.closed) return;
    if (this.state.receive(update) === 'applied') this.listener.onChange(this.state);
    if (this.state.needsSnapshot) this.catchUp().catch((error) => this.listener.onError(error));
  }

  private async page(call: Promise<TimelineViewPageResponse>): Promise<TimelineViewPageResponse> {
    const page = await call;
    this.state.paged(page);
    if (this.state.needsSnapshot) await this.catchUp();
    return page;
  }

  /** Reads the snapshot until the window reaches the newest known revision; one read at a time. */
  private catchUp(): Promise<void> {
    this.catchingUp ??= (async () => {
      try {
        for (let read = 0; read < SNAPSHOT_READS && this.state.needsSnapshot && !this.closed; read += 1) {
          const response = await this.client.views.timelineSnapshot({ viewId: this.state.viewId });
          if (this.state.replace(response) === 'applied') this.listener.onChange(this.state);
        }
      } finally {
        this.catchingUp = undefined;
      }
    })();
    return this.catchingUp;
  }
}
