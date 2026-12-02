// node [--test-name-pattern=...] tests/storage_parity/t01_contract.mjs <C shared library>
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import path from 'node:path';
import {test} from 'node:test';
import {sample, withNative} from './clients.mjs';
import {initSession, readRawMessage, sendSample} from './session.mjs';

const library = process.argv[2];
const account = {userId: sample.senderId};
const expectedOutbox = sample.messages.map(({clientMsgId}) => [clientMsgId, sample.conversationId]);

async function initClient(native, deviceId) {
  const client = await native('shared-account');
  assert.equal(await initSession(client.invoke, sample, client.dataUrl, deviceId), null);
  return client;
}

async function readMessages(client) {
  const messages = [];
  for (const {clientMsgId} of sample.messages) messages.push(await readRawMessage(client.invoke, clientMsgId));
  return messages;
}

async function expectConflict(client) {
  await assert.rejects(client.invoke('sdk.prepare', account), error => {
    assert.equal(error.sdk.code, 'LOCAL_STORE_IN_USE');
    assert.equal(error.sdk.reason, 'sdk.storage.account_in_use');
    assert.equal(error.sdk.retryable, false);
    return true;
  });
  assert.equal(await client.invoke('sdk.session_active', {}), false);
}

test('ABI v8 exposes canonical operations and cold notification reads', async () => withNative(library, async native => {
  const client = await initClient(native, 't01-abi');
  await client.invoke('sdk.prepare', account);
  assert.deepEqual(await client.invoke('diagnostics.ffi_contract_version', {}), {version: 'flare-im-core-ffi/v8'});
  assert.deepEqual(await client.invoke('connection.get_status', {}), {
    attempt: 0, developmentMode: true, endpointRevision: 1, nextRetryAt: null, phase: 'idle',
    protocol: null, quality: null, reason: null, rttMs: null,
  });
  assert.equal(await client.invoke('sdk.session_active', {}), true);
  assert.equal(await client.invoke('sdk.is_connected', {}), false);
  const freshness = {localVersion: null, lastSyncedAt: null, firstSyncComplete: false};
  assert.deepEqual(await client.invoke('notification.get_settings', {}), {value: null, freshness});
  assert.deepEqual(await client.invoke('notification.alert_preferences', {}), {value: null, freshness});
  assert.deepEqual(await client.invoke('conversation.get', {conversationId: 'missing'}), {conversation: null, freshness});
  assert.deepEqual(await client.invoke('message.get', {messageId: 'missing'}), {message: null, freshness});
  assert.deepEqual(await client.invoke('conversation.list', {}), {conversations: [], freshness});
  for (const retired of ['connection.get_state', 'message.search', 'message.search_in_conversation',
    'conversation.get_one', 'conversation.get_group_by_user_ids']) {
    await assert.rejects(client.invoke(retired, {}), error => {
      assert.equal(error.sdk.code, 'OPERATION_NOT_SUPPORTED', retired);
      assert.equal(error.sdk.retryable, false);
      assert.equal(error.sdk.unavailableExtension, undefined);
      return true;
    });
  }
  assert.deepEqual(await client.invoke('message.search_by_query', {keyword: 'missing'}), {messages: [], freshness});
  const request = {sourceId: 't01-peer', conversationType: 'single'};
  const created = await client.invoke('conversation.get_or_create', request);
  const repeated = await client.invoke('conversation.get_or_create', request);
  assert.ok(created.conversationId);
  assert.deepEqual(created.unreadState, {
    unreadCount: 0, mentionCount: 0, mentionMe: false, lastReadSeq: 0, maxSeq: 0,
    hasUnread: false, needsAttention: false,
  });
  assert.equal(repeated.conversationId, created.conversationId);
  assert.equal((await client.invoke('conversation.get', {conversationId: created.conversationId})).conversation.conversationId,
    created.conversationId);
  const group = await client.invoke('conversation.get_or_create_group_by_user_ids', {userIds: ['second', 'third']});
  const sameGroup = await client.invoke('conversation.get_or_create_group_by_user_ids', {userIds: ['third', 'second']});
  assert.ok(group.conversationId);
  assert.equal(sameGroup.conversationId, group.conversationId);

  // The declaration comes from tag 1.0.3, bindings/c/src/generated/typed_abi.rs.
  const link = spawnSync(process.env.CC || 'cc', [
    '-x', 'c', '-', '-x', 'none', path.resolve(library), '-o', path.join(client.dataUrl, 'legacy-caller'),
  ], {
    encoding: 'utf8',
    input: '#include <stdint.h>\nextern int32_t flare_sdk_state(uint64_t);\nint main(void) { return flare_sdk_state(0); }\n',
  });
  if (link.error) throw link.error;
  assert.equal(link.status, 1, link.stderr);
  assert.match(link.stderr, /undefined (?:reference[^\n]*flare_sdk_state|symbols[\s\S]*flare_sdk_state)/i);
}));

test('SQLite messages and outbox survive logout and release/reopen', async () => withNative(library, async native => {
  const first = await initClient(native, 't01-first');
  await first.invoke('sdk.prepare', account);
  for (const item of sample.messages) await sendSample(first.invoke, sample.conversationId, item);
  const messages = await readMessages(first);
  assert.deepEqual(messages.map(row => [row.clientMsgId, row.content]), sample.messages.map(
    ({clientMsgId, text}) => [clientMsgId, {contentType: 'text', mentions: [], text}],
  ));
  assert.deepEqual(first.outbox(), expectedOutbox);

  assert.equal(await first.invoke('sdk.logout', {}), null);
  assert.equal(await first.invoke('sdk.session_active', {}), false);
  const second = await initClient(native, 't01-second');
  await second.invoke('sdk.prepare', account);
  assert.equal(await second.invoke('sdk.session_active', {}), true);
  assert.deepEqual(await readMessages(second), messages);
  assert.deepEqual(second.outbox(), expectedOutbox);

  // Closing the driver calls flare_sdk_release and waits for the owning process to exit.
  await second.close();
  const third = await initClient(native, 't01-third');
  await third.invoke('sdk.prepare', account);
  assert.deepEqual(await readMessages(third), messages);
  assert.deepEqual(third.outbox(), expectedOutbox);
}));

test('SQLite rejects a second writer until the owner logs out', async () => withNative(library, async native => {
  const first = await initClient(native, 't01-owner');
  const second = await initClient(native, 't01-contender');
  await first.invoke('sdk.prepare', account);
  await sendSample(first.invoke, sample.conversationId, sample.messages[0]);

  await expectConflict(second);
  assert.equal(await first.invoke('connection.disconnect', {}), null);
  await expectConflict(second);
  assert.equal(await first.invoke('sdk.session_active', {}), true);
  await sendSample(first.invoke, sample.conversationId, sample.messages[1]);
  const messages = await readMessages(first);
  assert.deepEqual(first.outbox(), expectedOutbox);

  assert.equal(await first.invoke('sdk.logout', {}), null);
  assert.equal(await first.invoke('sdk.session_active', {}), false);
  await second.invoke('sdk.prepare', account);
  assert.equal(await second.invoke('sdk.session_active', {}), true);
  assert.deepEqual(await readMessages(second), messages);
  assert.deepEqual(second.outbox(), expectedOutbox);
}));

test('SQLite transfers the writer after SIGKILL during an outgoing transaction', async () => withNative(library, async native => {
  const owner = await initClient(native, 't11-crash-owner');
  const contender = await initClient(native, 't11-crash-contender');
  const {conversationId, messages: [committed, interrupted]} = sample;
  await owner.invoke('sdk.prepare', account);
  await sendSample(owner.invoke, conversationId, committed);
  const before = await readRawMessage(owner.invoke, committed.clientMsgId);
  const summary = await owner.invoke('conversation.get', {conversationId});
  assert.equal(before.clientMsgId, committed.clientMsgId);
  assert.equal(before.content.text, committed.text);
  assert.equal(summary.conversation.lastMessageId, committed.clientMsgId);
  assert.deepEqual(owner.outbox(), expectedOutbox.slice(0, 1));
  await expectConflict(contender);

  await owner.crashDuringCommit('outgoing', interrupted.clientMsgId, () =>
    sendSample(owner.invoke, conversationId, interrupted));

  assert.equal(await contender.invoke('sdk.prepare', account), null);
  assert.equal(await contender.invoke('sdk.session_active', {}), true);
  assert.deepEqual(await readRawMessage(contender.invoke, committed.clientMsgId), before);
  assert.equal(await readRawMessage(contender.invoke, interrupted.clientMsgId), null);
  assert.deepEqual(await contender.invoke('conversation.get', {conversationId}), summary);
  assert.deepEqual(contender.outbox(), expectedOutbox.slice(0, 1));

  await sendSample(contender.invoke, conversationId, interrupted);
  const {messages} = await contender.invoke('message.list', {conversationId, beforeSeq: 0, limit: 10});
  assert.deepEqual(messages.map(row => row.clientMsgId), [interrupted.clientMsgId, committed.clientMsgId]);
  assert.deepEqual(contender.outbox(), expectedOutbox);
}));
