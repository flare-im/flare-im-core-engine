// node tests/storage_parity/indexeddb_writer.mjs <C shared library> <Core WASM package>
import assert from 'node:assert/strict';
import {sample, sdkError, withBindings} from './clients.mjs';
import {initSession, readRawMessage, sendSample} from './session.mjs';

await withBindings(process.argv[2], process.argv[3], async ({web}) => {
  const first = await web('indexeddb-owner');
  const second = await first.openTab('indexeddb-contender');
  const account = {userId: sample.senderId};
  const prepare = async client => {
    const reply = JSON.parse(await client.raw('sdk.prepare', JSON.stringify(account)));
    if (reply?.__error) throw sdkError(reply.__error);
    return reply;
  };
  const readMessages = client => Promise.all(sample.messages.map(({clientMsgId}) =>
    readRawMessage(client.invoke, clientMsgId)));
  const expectConflict = async () => {
    await assert.rejects(prepare(second), error => {
      assert.equal(error.sdk.code, 'LOCAL_STORE_IN_USE');
      assert.equal(error.sdk.reason, 'sdk.storage.account_in_use');
      assert.equal(error.sdk.retryable, false);
      return true;
    });
    assert.equal(await second.invoke('sdk.session_active', {}), false);
  };

  await initSession(first.invoke, sample, undefined, 'idb-owner');
  await initSession(second.invoke, sample, undefined, 'idb-contender');
  assert.equal(await prepare(first), null);
  await sendSample(first.invoke, sample.conversationId, sample.messages[0]);
  await expectConflict();
  await first.invoke('connection.disconnect', {});
  assert.equal(await first.invoke('sdk.session_active', {}), true);
  await expectConflict();
  await sendSample(first.invoke, sample.conversationId, sample.messages[1]);

  const messages = await readMessages(first);
  assert.deepEqual(messages.map(row => [row.clientMsgId, row.content.text]),
    sample.messages.map(item => [item.clientMsgId, item.text]));
  const outbox = sample.messages.map(({clientMsgId}) => [clientMsgId, sample.conversationId]);
  assert.deepEqual(await first.outbox(), outbox);
  assert.equal(await first.invoke('sdk.logout', {}), null);
  assert.equal(await first.invoke('sdk.session_active', {}), false);
  assert.equal(await prepare(second), null);
  assert.equal(await second.invoke('sdk.session_active', {}), true);
  assert.deepEqual(await readMessages(second), messages);
  assert.deepEqual(await second.outbox(), outbox);
  await second.close();
  await first.close();
  console.log('Chromium IndexedDB: same account rejected in a second tab; logout preserved messages and ordered outbox');
});
