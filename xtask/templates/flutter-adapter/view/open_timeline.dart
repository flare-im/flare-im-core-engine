// GENERATED. Do not edit by hand.
//
// Host timeline window over `view.timeline.*` and `view.updated`: the platform form of the engine's
// `TimelineViewState` (application/queries/timeline_view_state.rs). Updates that arrive before the
// open answer are kept and replayed; a skipped revision is caught up from `view.timeline.snapshot`;
// a page call completes once the window reaches the revision that carries the page.
// Vectors: sdk-spec/golden/view/timeline-arrival.json.

import 'dart:async';
import 'dart:math' as math;

import '../../api/api.dart';
import '../../listener/listener.dart';
import '../../model/model.dart';

enum TimelineApply { applied, snapshotRequired, stale }

/// The row key of a timeline message: the core-computed `timelineKey`.
String timelineRowKey(Message message) {
  if (message.timelineKey.isEmpty) {
    throw ArgumentError.value(message.timelineKey, 'Message.timelineKey', 'Message.timelineKey is required');
  }
  return message.timelineKey;
}

TimelineViewSnapshot _timelineSnapshotOf(String viewId, ViewSnapshot snapshot) {
  if (snapshot.viewType != 'timeline') {
    throw ArgumentError.value(snapshot.viewType, 'snapshot.viewType', 'view $viewId is not a timeline view');
  }
  final data = snapshot.data;
  if (data is! TimelineViewSnapshot) {
    throw ArgumentError('view $viewId has invalid timeline snapshot data');
  }
  return data;
}

/// The host window. A new state has not seen the open answer yet: updates are kept until then.
final class TimelineViewState {
  TimelineViewState();

  TimelineViewState.fromSnapshot(String viewId, int revision, TimelineViewSnapshot snapshot) {
    _take(viewId, revision, snapshot);
  }

  String viewId = '';
  int revision = 0;

  /// Replaced, never mutated, on every change.
  List<Message> rows = const [];
  bool hasOlder = false;
  bool hasNewer = false;
  bool attachedToLatest = false;
  Conversation? conversation;
  String? anchorKey;
  TimelineFreshness? freshness;
  bool _opened = false;
  int _newest = 0;
  List<ViewUpdate> _early = [];

  bool get isOpen => _opened;

  /// A newer revision is known: read `view.timeline.snapshot`.
  bool get needsSnapshot => _opened && _newest > revision;

  /// The `view.timeline.open` answer: builds the window, then replays the kept updates.
  void open(ViewOpenResponse response) {
    final snapshot = _timelineSnapshotOf(response.viewId, response.snapshot);
    final kept = _early;
    _early = [];
    _newest = 0;
    freshness = null;
    _take(response.viewId, response.revision, snapshot);
    for (final update in kept) {
      receive(update);
    }
  }

  /// One `view.updated` event; null while it is kept for the open answer.
  TimelineApply? receive(ViewUpdate update) {
    if (!_opened) {
      _early.add(update);
      return null;
    }
    if (update.viewId != viewId) return TimelineApply.stale;
    return apply(update);
  }

  /// A `view.timeline.snapshot` answer: replaces the window unless older or of another view.
  TimelineApply replace(ViewOpenResponse response) {
    final snapshot = _timelineSnapshotOf(response.viewId, response.snapshot);
    if (response.viewId != viewId || response.revision < revision) return TimelineApply.stale;
    _take(response.viewId, response.revision, snapshot);
    return TimelineApply.applied;
  }

  /// A page answer: the page is in `page.revision`.
  void paged(TimelineViewPageResponse page) {
    if (page.viewId == viewId) _newest = math.max(_newest, page.revision);
  }

  /// The window rules (viewId not checked).
  TimelineApply apply(ViewUpdate update) {
    if (update.revision <= revision) return TimelineApply.stale;
    _newest = math.max(_newest, update.revision);
    if (update.revision != revision + 1) return TimelineApply.snapshotRequired;
    final whole = update.snapshot;
    if (update.kind == 'snapshot' && whole != null && whole.viewType == 'timeline') {
      _take(viewId, update.revision, _timelineSnapshotOf(viewId, whole));
      return TimelineApply.applied;
    }
    final delta = update.delta;
    if (update.kind != 'delta' || delta == null || delta.viewType != 'timeline') {
      return TimelineApply.snapshotRequired;
    }
    final removed = (delta.remove ?? const []).toSet();
    final fresh = {for (final row in delta.upsert ?? const <Message>[]) timelineRowKey(row): row};
    var next = <Message>[
      ...?delta.prepend,
      for (final row in rows)
        if (!removed.contains(timelineRowKey(row))) fresh[timelineRowKey(row)] ?? row,
      ...?delta.append,
    ];
    final order = delta.reorder;
    if (order != null) {
      final byKey = {for (final row in next) timelineRowKey(row): row};
      next = [
        for (final key in order)
          if (byKey.remove(key) case final row?) row,
      ];
    }
    rows = List.unmodifiable(next);
    hasOlder = delta.hasOlder ?? false;
    hasNewer = delta.hasNewer ?? false;
    attachedToLatest = delta.attachedToLatest ?? false;
    if (delta.conversation case final header?) conversation = header;
    revision = update.revision;
    return TimelineApply.applied;
  }

  void _take(String viewId, int revision, TimelineViewSnapshot snapshot) {
    this.viewId = viewId;
    this.revision = revision;
    rows = List.unmodifiable(snapshot.messages);
    hasOlder = snapshot.hasOlder;
    hasNewer = snapshot.hasNewer;
    attachedToLatest = snapshot.attachedToLatest;
    conversation = snapshot.conversation;
    anchorKey = snapshot.anchorKey;
    freshness = snapshot.freshness ?? freshness;
    _opened = true;
    _newest = math.max(_newest, revision);
  }
}

/// Snapshot reads per catch-up before the next update has to start another.
const _snapshotReads = 3;

/// One open timeline view: subscribes before it opens and closes once.
final class OpenTimeline {
  OpenTimeline._(this._client, this._onChange, this._onError);

  final FlareImClient _client;
  final void Function(TimelineViewState state) _onChange;

  /// A snapshot read started by an update failed; the next skipped revision reads again.
  final void Function(Object error, StackTrace stack) _onError;
  final TimelineViewState state = TimelineViewState();
  EventSubscription? _subscription;
  Future<void>? _catchingUp;
  bool _closed = false;

  /// Subscribes to `view.updated`, opens the view and catches up; unsubscribes when the open fails.
  static Future<OpenTimeline> open(
    FlareImClient client,
    OpenTimelineViewRequest request, {
    required void Function(TimelineViewState state) onChange,
    required void Function(Object error, StackTrace stack) onError,
  }) async {
    final timeline = OpenTimeline._(client, onChange, onError);
    final subscription = client.events.onViewUpdated(timeline._receive);
    timeline._subscription = subscription;
    try {
      timeline.state.open(await client.views.openTimeline(request));
    } catch (_) {
      subscription.unsubscribe();
      rethrow;
    }
    onChange(timeline.state);
    if (timeline.state.needsSnapshot) await timeline._catchUp();
    return timeline;
  }

  Future<TimelineViewPageResponse> loadOlder({int messageLimit = 40}) => _page(
      _client.views.loadOlderTimeline(LoadOlderTimelineViewRequest(viewId: state.viewId, messageLimit: messageLimit)));

  Future<TimelineViewPageResponse> loadNewer({int messageLimit = 40}) => _page(
      _client.views.loadNewerTimeline(LoadNewerTimelineViewRequest(viewId: state.viewId, messageLimit: messageLimit)));

  Future<TimelineViewPageResponse> jumpToLatest() =>
      _page(_client.views.jumpToLatestTimeline(TimelineViewRequest(viewId: state.viewId)));

  Future<void> close() async {
    if (_closed) return;
    _closed = true;
    _subscription?.unsubscribe();
    await _client.views.close(CloseViewRequest(viewId: state.viewId));
  }

  void _receive(ViewUpdate update) {
    if (_closed) return;
    try {
      if (state.receive(update) == TimelineApply.applied) _onChange(state);
    } catch (error, stack) {
      _onError(error, stack);
      return;
    }
    if (state.needsSnapshot) unawaited(_catchUp().catchError(_onError));
  }

  Future<TimelineViewPageResponse> _page(Future<TimelineViewPageResponse> call) async {
    final page = await call;
    state.paged(page);
    if (state.needsSnapshot) await _catchUp();
    return page;
  }

  /// Reads the snapshot until the window reaches the newest known revision; one read at a time.
  Future<void> _catchUp() => _catchingUp ??= () async {
        try {
          for (var read = 0; read < _snapshotReads && state.needsSnapshot && !_closed; read++) {
            final response = await _client.views.timelineSnapshot(TimelineViewRequest(viewId: state.viewId));
            if (state.replace(response) == TimelineApply.applied) _onChange(state);
          }
        } finally {
          _catchingUp = null;
        }
      }();
}
