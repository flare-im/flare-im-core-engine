part of '../default_flare_im_client.dart';

final class _DefaultMessagesApi implements MessagesApi {
  _DefaultMessagesApi(this._bridge);

  final NativeBridge _bridge;

  Future<Map<String, Object?>> _dispatchMap(
    NativeCallDescriptor descriptor,
    Map<String, Object?> request,
  ) {
    return _bridge.invoke<Map<String, Object?>>(descriptor, request);
  }

  Future<void> _dispatchUnit(
    NativeCallDescriptor descriptor,
    Map<String, Object?> request,
  ) {
    return _bridge.invoke<void>(descriptor, request);
  }

  @override
  Future<Message> createTextMessage(CreateTextMessageRequest request) async {
    final raw = await _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.messageCreateText,
      {
        'conversationId': request.conversationId,
        'text': request.text,
        if (request.mentionUsers != null) 'mentionUsers': request.mentionUsers,
        if (request.mentionAll != null) 'mentionAll': request.mentionAll,
      },
    );
    return messageFromJson(raw);
  }

  @override
  Future<Map<String, Object?>> dispatchMessage(Map<String, Object?> request) {
    return _bridge.invoke<Map<String, Object?>>(
      NativeCallMap.messageDispatch,
      request,
    );
  }

  @override
  Future<SendMessageResponse> sendMessageNoOss(
    SendMessageRequest request,
  ) async {
    final raw = await _dispatchMap(
      NativeCallMap.messageSendNoOss,
      sendMessageRequestToMap(request),
    );
    return sendAckFromJson(raw);
  }

  @override
  Future<SendMessageResponse> sendMessage(
    SendMessageRequest request, [
    MessageSendCallback? callback,
  ]) async {
    final wireRequest = sendMessageRequestToMap(request);
    try {
      final result = await _bridge.invoke<Map<String, Object?>>(
        NativeCallMap.messageSend,
        wireRequest,
      );
      final ack = sendAckFromJson(result);
      callback?.onSuccess(MessageSendAckEvent(ack: ack));
      return ack;
    } catch (error) {
      callback?.onFailure(
        MessageSendFailedEvent(
          clientMsgId: request.message.clientMsgId,
          reason: error.toString(),
          error: sdkErrorFromException(error, 'message.send'),
        ),
      );
      rethrow;
    }
  }

  @override
  Future<ListMessagesResponse> listMessages(ListMessagesRequest request) async {
    final raw = await _bridge
        .invoke<Map<String, Object?>>(NativeCallMap.messageList, {
          'conversationId': request.conversationId,
          'beforeSeq': request.beforeSeq,
          'limit': request.limit,
        });
    return listMessagesResponseFromJson(raw);
  }

  @override
  Future<void> recallMessage(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.messageRecall, request);
  }

  @override
  Future<void> editTextByMessageId(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageEditTextByMessageId, request);
  }

  @override
  Future<void> deleteMessage(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.messageDelete, request);
  }

  @override
  Future<void> deleteMessageForSelf(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageDeleteForSelf, request);
  }

  @override
  Future<void> deleteMessageForEveryone(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageDeleteForEveryone, request);
  }

  @override
  Future<OpenedMessage> markMessageReadAndBurn(Map<String, Object?> request) async {
    final raw = await _dispatchMap(NativeCallMap.messageMarkReadAndBurn, request);
    return openedMessageFromJson(raw);
  }

  @override
  Future<void> addReaction(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageAddReaction, request);
  }

  @override
  Future<void> removeReaction(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageRemoveReaction, request);
  }

  @override
  Future<void> pinMessage(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messagePin, request);
  }

  @override
  Future<void> unpinMessage(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageUnpin, request);
  }

  @override
  Future<void> pinMessageById(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messagePinByMessageId, request);
  }

  @override
  Future<void> unpinMessageById(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageUnpinByMessageId, request);
  }

  @override
  Future<void> markMessage(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageMark, request);
  }

  @override
  Future<void> markMessageWithColor(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageMarkWithColor, request);
  }

  @override
  Future<void> unmarkMessage(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageUnmark, request);
  }

  @override
  Future<void> markMessageById(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageMarkByMessageId, request);
  }

  @override
  Future<void> unmarkMessageById(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageUnmarkByMessageId, request);
  }

  @override
  Future<MessageLookupResponse> getMessage(Map<String, Object?> request) async {
    final raw = await _dispatchMap(NativeCallMap.messageGet, request);
    return messageLookupResponseFromJson(raw);
  }

  @override
  Future<MessageLookupResponse> getMessageByKey(MessageKey request) async {
    return messageLookupResponseFromJson(await _dispatchMap(NativeCallMap.messageGetByKey, messageKeyToMap(request)));
  }

  @override
  Future<MessageLookupResponse> getRawMessage(Map<String, Object?> request) async {
    return messageLookupResponseFromJson(await _dispatchMap(NativeCallMap.messageGetRaw, request));
  }

  @override
  Future<SendConfirmation> awaitMessageConfirmation(
    ConfirmationRequest request,
  ) async {
    final response = await _dispatchMap(NativeCallMap.messageAwaitConfirmation, {
      'conversationId': request.conversationId,
      'senderId': request.senderId,
      'clientMsgId': request.clientMsgId,
      'timeoutMs': request.timeoutMs,
    });
    const context = 'SendConfirmation';
    switch (requiredStringField(response, 'state', context)) {
      case 'persisted':
        final sequence = response['conversationSeq'];
        if (sequence is! int || sequence < 0) {
          throw ArgumentError('$context.conversationSeq must be an exact unsigned integer');
        }
        return SendConfirmation(
          state: SendConfirmationState.persisted,
          serverId: requiredStringField(response, 'serverId', context),
          conversationSeq: sequence,
        );
      case 'failed':
        return SendConfirmation(
          state: SendConfirmationState.failed,
          reason: requiredStringField(response, 'reason', context),
        );
      default:
        throw ArgumentError('$context.state is unknown');
    }
  }

  @override
  Future<ListMessagesResponse> searchMessagesByQuery(
    MessageSearchQuery request,
  ) async {
    final raw = await _dispatchMap(
      NativeCallMap.messageSearchByQuery,
      messageSearchQueryToMap(request),
    );
    return listMessagesResponseFromJson(raw);
  }

  @override
  Future<ReadReceiptMembersPage> readReceiptMembers(
    MessageReadReceiptMembersRequest request,
  ) async {
    return readReceiptMembersPageFromJson(await _dispatchMap(
      NativeCallMap.messageReadReceiptMembers,
      messageReadReceiptMembersRequestToMap(request),
    ));
  }

  @override
  Future<ForwardMessagesResponse> forwardMessages(
    ForwardMessagesRequest request,
  ) async {
    final raw = await _dispatchMap(
      NativeCallMap.messageForward,
      forwardMessagesRequestToMap(request),
    );
    return forwardMessagesResponseFromJson(raw);
  }

  @override
  Future<MessageActionAvailability> actionAvailability(
    MessageActionAvailabilityRequest request,
  ) async {
    final raw = await _dispatchMap(
      NativeCallMap.messageActionAvailability,
      messageActionAvailabilityRequestToMap(request),
    );
    return messageActionAvailabilityFromJson(raw);
  }

  @override
  Future<void> editRichDocByMessageId(Map<String, Object?> request) {
    return _dispatchUnit(NativeCallMap.messageEditRichDocByMessageId, request);
  }

  @override
  Future<void> setTyping(Map<String, Object?> request) {
    return _bridge.invoke<void>(NativeCallMap.messageTyping, request);
  }
}
