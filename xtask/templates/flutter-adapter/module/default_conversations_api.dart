part of '../default_flare_im_client.dart';

final class _DefaultConversationsApi implements ConversationsApi {
  const _DefaultConversationsApi(this._bridge);

  final NativeBridge _bridge;

  Future<ListConversationsResponse> _listConversations(
    NativeCallDescriptor descriptor, [
    Map<String, Object?>? request,
  ]) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(descriptor, request);
    return listConversationsResponseFromJson(raw);
  }

  @override
  Future<ListConversationsResponse> listConversations() {
    return _listConversations(NativeCallMap.conversationList);
  }

  @override
  Future<ListConversationsResponse> listConversationsByQuery(
    ConversationListQuery request,
  ) {
    return _listConversations(
      NativeCallMap.conversationListByQuery,
      conversationListQueryToMap(request),
    );
  }

  @override
  Future<ListConversationsResponse> listConversationsIncludingArchived() {
    return _listConversations(NativeCallMap.conversationListIncludingArchived);
  }

  @override
  Future<ConversationMemberResponse> getConversationMember(
    ConversationMemberRequest request,
  ) async {
    final response = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationMember,
      {
        'conversationId': request.conversationId,
        'user': {'userId': request.user.userId},
      },
    );
    final member = response['member'];
    return ConversationMemberResponse(
      member: member == null ? null : conversationParticipantFromJson(member),
      freshness: timelineFreshnessFromJson(response['freshness']),
    );
  }

  @override
  Future<ConversationLookupResponse> getConversation(Map<String, Object?> request) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationGet,
      request,
    );
    return conversationLookupResponseFromJson(raw);
  }

  @override
  Future<Conversation> getOrCreateConversation(Map<String, Object?> request) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationGetOrCreate,
      request,
    );
    return conversationFromJson(raw);
  }

  @override
  Future<Conversation> getOrCreateGroupConversationByUserIds(
    Map<String, Object?> request,
  ) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationGetOrCreateGroupByUserIds,
      request,
    );
    return conversationFromJson(raw);
  }

  @override
  Future<ListConversationsResponse> getMultipleConversations(
    Map<String, Object?> request,
  ) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationGetMultiple,
      request,
    );
    return listConversationsResponseFromJson(raw);
  }

  @override
  Future<ListConversationsResponse> listConversationsPaginated(
    Map<String, Object?> request,
  ) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationListPaginated,
      request,
    );
    return listConversationsResponseFromJson(raw);
  }

  @override
  Future<ListConversationsResponse> listRawConversations() {
    return _listConversations(NativeCallMap.conversationListRaw);
  }

  @override
  Future<ConversationTotalUnreadResponse> getTotalUnread() async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationTotalUnread,
    );
    return ConversationTotalUnreadResponse(
      totalUnread: intValue(raw['totalUnread']),
      freshness: timelineFreshnessFromJson(raw['freshness']),
    );
  }

  @override
  Future<HomeTimelineSnapshot> bootstrapHomeTimeline(
    BootstrapHomeTimelineRequest request,
  ) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationBootstrapHome,
      bootstrapHomeTimelineRequestToMap(request),
    );
    return homeTimelineSnapshotFromJson(raw);
  }

  @override
  Future<ConversationTimelineSnapshot> openConversationTimeline(
    OpenConversationTimelineRequest request,
  ) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.conversationOpenTimeline,
      openConversationTimelineRequestToMap(request),
    );
    return conversationTimelineSnapshotFromJson(raw);
  }

  @override
  Future<void> markConversationRead(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.conversationMarkRead, request);
  }

  @override
  Future<void> setConversationPinned(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.conversationSetPinned, request);
  }

  @override
  Future<void> setConversationMuted(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.conversationSetMuted, request);
  }

  @override
  Future<void> setConversationNotifyAll(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.conversationSetNotifyAll, request);
  }

  @override
  Future<void> setConversationArchived(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.conversationSetArchived, request);
  }

  @override
  Future<void> markConversationUnread(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.conversationMarkUnread, request);
  }

  @override
  Future<void> deleteConversation(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.conversationDelete, request);
  }

  @override
  Future<void> updateConversationDraft(UpdateConversationDraftRequest request) {
    return _bridge.invoke<void>(
      NativeCallMap.conversationUpdateDraft,
      updateConversationDraftRequestToMap(request),
    );
  }

  @override
  Future<void> clearLocalChatHistory(Map<String, Object?> request) {
    return _bridge.invoke<void>(
      NativeCallMap.conversationClearLocalChatHistory,
      request,
    );
  }

  @override
  Future<void> clearChatHistoryForSelf(Map<String, Object?> request) {
    return _bridge.invoke<void>(
      NativeCallMap.conversationClearChatHistoryForSelf,
      request,
    );
  }
}
