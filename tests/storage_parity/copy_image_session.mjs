// Run against the built production WASM package with a loopback media gateway fixture.
import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {once} from 'node:events';
import {readFile} from 'node:fs/promises';
import {createServer} from 'node:http';
import {webRequire} from './clients.mjs';

const {chromium} = webRequire('playwright');
const pkg = new URL('../../bindings/wasm/pkg/', import.meta.url);
const pixel = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYWX7DwABLwEPlTF3YQAAAABJRU5ErkJggg==', 'base64');
const appId = 'copy-fixture-app';
const authorizations = [];
const downloads = [];
const grants = new Map();

function json(res, status, body) {
  res.writeHead(status, {'Content-Type': 'application/json'});
  res.end(JSON.stringify(body));
}

async function serve(req, res) {
  if (req.method === 'POST' && req.url === '/api/v1/medias/file-url') {
    let raw = '';
    for await (const chunk of req) raw += chunk;
    const {file_id: fileId, conversation_id: conversationId, message_seq: seq} = JSON.parse(raw);
    const user = req.headers['x-user-id'];
    const validAccount = ['alice', 'bob'].includes(user)
      && req.headers['x-app-id'] === appId
      && req.headers.authorization === `Bearer fixture-${user}`;
    const allowed = validAccount && fileId === 'picture' && conversationId === `conversation-${user}`
      && seq === '9223372036854775807';
    authorizations.push({user, fileId, conversationId, seq, validAccount, allowed});
    if (!allowed) {
      json(res, 403, {code: 403, reason: 'fixture.attachment_denied'});
      return;
    }
    const path = `/download/${randomUUID()}`;
    grants.set(path, user);
    json(res, 200, {code: 0, data: {url: new URL(path, origin).href}});
    return;
  }
  if (req.url.startsWith('/download/')) {
    const user = grants.get(req.url);
    if (!user || req.headers.authorization) {
      res.writeHead(403).end();
      return;
    }
    grants.delete(req.url);
    downloads.push(user);
    res.writeHead(200, {'Content-Type': 'image/png'}).end(pixel);
    return;
  }
  const name = req.url.slice(1);
  if (/^(?:flare_im_core_sdk(?:_bg\.wasm|\.js)|snippets\/(?:[\w-]+\/)+[\w-]+\.m?js)$/.test(name)) {
    res.writeHead(200, {'Content-Type': name.endsWith('.wasm') ? 'application/wasm' : 'text/javascript'});
    res.end(await readFile(new URL(name, pkg)));
    return;
  }
  if (req.url === '/') res.end('<!doctype html><title>Copy image session regression</title>');
  else res.writeHead(404).end();
}

const server = createServer((req, res) => {
  serve(req, res).catch(error => res.destroy(error));
});
server.listen(0, '127.0.0.1');
await once(server, 'listening');
const origin = `http://127.0.0.1:${server.address().port}`;
let browser;
let deadline;
try {
  browser = await chromium.launch({executablePath: process.env.CHROME_PATH || undefined});
  const page = await browser.newPage();
  await page.goto(origin);
  const result = await Promise.race([
    page.evaluate(async appId => {
      const mod = await import('/flare_im_core_sdk.js');
      await mod.default();
      const runtime = mod.createWasmRuntime();
      const invoke = (op, request) => runtime.invoke(op, JSON.stringify(request));
      const copy = messageId => invoke('flare.media.copyable_image', {messageId});
      const failure = error => ({code: error.code, reason: error.reason});
      const scopes = [];
      const calls = [];
      let user;
      let heldSource;
      let heldEncoder;
      let encodes = 0;
      let deniedStatus;
      const holdCallback = () => ({
        entered: Promise.withResolvers(), release: Promise.withResolvers(), exited: Promise.withResolvers(),
      });
      const rows = owner => ['picture', 'denied', 'recalled'].map((id, index) => ({
        serverId: id, clientMsgId: `client-${id}`, conversationId: `conversation-${owner}`,
        conversationType: 2, channelId: `conversation-${owner}`, senderId: 'sender', source: 0,
        conversationSeq: id === 'picture' ? JSON.rawJSON('9223372036854775807') : 7 + index,
        createdAt: 1 + index, clientCreatedAt: 1 + index,
        messageType: 2, status: 2, senderName: '', senderAvatar: '', senderDisplayName: '',
        isRead: false, isRecalled: id === 'recalled', isEdited: false, mentionUsers: [],
        mentionAll: false, attributes: {}, version: 1, updatedAt: 1 + index,
        content: {
          contentType: 'image', description: '',
          source: {imageId: id, uuid: '', url: '', mimeType: '', size: 0, width: 0, height: 0},
        },
      }));
      const write = async () => { throw Error('copy attempted a storage write'); };
      runtime.setStorageHost({
        loadSnapshot: async ({userId}) => {
          scopes.push({owner: user, partition: userId});
          return JSON.stringify({messages: rows(user)});
        },
        commitOutgoing: write, saveMessage: write, saveConversation: write, saveCursor: write,
        savePendingSend: write, deleteMessage: write, deleteConversation: write, deletePendingSend: write,
      });
      await runtime.setPictureTranscoder(async request => {
        if (request.operation === 'copySource') {
          const hold = heldSource;
          heldSource = undefined;
          const {accountPartition, sessionGeneration, fileId, conversationId, messageSeq} = request;
          calls.push({owner: user, accountPartition, sessionGeneration, fileId, conversationId, messageSeq});
          const {remote: {url}} = await invoke('media.resolve_access', {
            fileId, conversationId, messageSeq, expiresIn: 60,
          }).catch(error => {
            if (fileId === 'denied') deniedStatus = error.httpStatus;
            throw error;
          });
          const response = await fetch(url);
          if (!response.ok) throw Error(`source download failed: ${response.status}`);
          const bytes = new Uint8Array(await response.arrayBuffer());
          if (hold) {
            hold.entered.resolve();
            await hold.release.promise;
            hold.exited.resolve();
          }
          return bytes;
        }
        if (request.operation !== 'copyPng') throw Error('unexpected codec request');
        encodes++;
        const hold = heldEncoder;
        heldEncoder = undefined;
        const bitmap = await createImageBitmap(new Blob([request.bytes], {type: request.mimeType}));
        try {
          const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
          canvas.getContext('2d').drawImage(bitmap, 0, 0);
          const bytes = new Uint8Array(await (await canvas.convertToBlob({type: 'image/png'})).arrayBuffer());
          if (hold) {
            hold.entered.resolve();
            await hold.release.promise;
            hold.exited.resolve();
          }
          return {bytes, width: bitmap.width, height: bitmap.height};
        } finally {
          bitmap.close();
        }
      });
      await invoke('sdk.init', {environment: 'development', sdkConfig: {
        appId, endpoints: {baseUrl: location.origin, websocketUrl: location.origin.replace('http:', 'ws:') + '/offline'},
      }});
      const open = async owner => {
        user = owner;
        await invoke('sdk.prepare', {userId: owner});
        await invoke('sdk.connect', {userId: owner, token: `fixture-${owner}`});
      };
      await open('alice');
      const original = await copy('picture');
      const denied = await copy('denied').then(() => null, failure);
      const recalled = await copy('recalled').then(() => null, failure);
      const source = heldSource = holdCallback();
      const staleSource = copy('picture').then(() => null, failure);
      await source.entered.promise;
      await open('bob');
      const bob = await copy('picture');
      source.release.resolve();
      await source.exited.promise;
      const encoder = heldEncoder = holdCallback();
      const staleEncoder = copy('picture').then(() => null, failure);
      await encoder.entered.promise;
      await open('bob');
      const reprepared = await copy('picture');
      encoder.release.resolve();
      await encoder.exited.promise;
      const result = {scopes, calls, encodes, original, denied, deniedStatus, recalled, bob, reprepared,
        staleSource: await staleSource, staleEncoder: await staleEncoder};
      await runtime.dispose();
      return result;
    }, appId),
    new Promise((_, reject) => { deadline = setTimeout(() => reject(Error('copy session regression timed out')), 45_000); }),
  ]);

  const [aliceScope, bobScope, freshBobScope] = result.scopes;
  assert.equal(result.scopes.length, 3);
  assert.notEqual(aliceScope.partition, bobScope.partition);
  assert.equal(bobScope.partition, freshBobScope.partition);
  assert.deepEqual(result.calls.map(call => call.fileId), ['picture', 'denied', 'picture', 'picture', 'picture', 'picture']);
  const scopes = [aliceScope, aliceScope, aliceScope, bobScope, bobScope, freshBobScope];
  result.calls.forEach((call, i) => {
    assert.equal(call.accountPartition, scopes[i].partition);
    assert.equal(call.owner, scopes[i].owner);
    assert.equal(typeof call.sessionGeneration, 'string');
    assert.match(call.sessionGeneration, /^\d+$/);
    assert.equal(call.conversationId, `conversation-${call.owner}`);
    assert.equal(call.messageSeq, call.fileId === 'denied' ? '8' : '9223372036854775807');
  });
  const [alice, denied, lateAlice, bob, lateBob, freshBob] = result.calls.map(call => call.sessionGeneration);
  assert.equal(alice, denied);
  assert.equal(alice, lateAlice);
  assert.notEqual(alice, bob);
  assert.equal(bob, lateBob);
  assert.notEqual(lateBob, freshBob);
  for (const image of [result.original, result.bob, result.reprepared]) {
    assert.equal(image.width, 1);
    assert.equal(image.height, 1);
    assert.match(image.pngBase64, /^iVBOR/);
  }
  assert.equal(result.deniedStatus, 403);
  assert.deepEqual(result.denied, {code: 'SERVICE_UNAVAILABLE', reason: 'flare.media.image_copy_download_failed'});
  assert.equal(result.recalled?.reason, 'flare.media.image_copy_recalled');
  assert.equal(result.staleSource?.code, 'NOT_CONNECTED');
  assert.equal(result.staleEncoder?.code, 'NOT_CONNECTED');
  assert.equal(result.encodes, 4);
  assert.equal(authorizations.length, 6);
  assert.ok(authorizations.every(request => request.validAccount));
  assert.deepEqual(authorizations.map(request => request.allowed), [true, false, true, true, true, true]);
  assert.deepEqual(downloads, ['alice', 'alice', 'bob', 'bob', 'bob']);
  assert.equal(grants.size, 0);
  console.log('PASS Chromium WASM copy: message-bound HTTP authorization, exact partition and generation, stale source and PNG rejection');
} finally {
  clearTimeout(deadline);
  await browser?.close();
  await new Promise(resolve => server.close(resolve));
}
