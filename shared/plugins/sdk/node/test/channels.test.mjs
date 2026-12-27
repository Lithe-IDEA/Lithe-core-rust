import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { createBackend, HOST_ERRORS } from '../src/index.mjs';
import { gate, TestHost, withTimeout } from './harness.mjs';

const THEMES = 'dev.lithe.fixture.chartthemes';
const POINT = 'charts.themes';
const fixture = JSON.parse(readFileSync(new URL('../../../contract/v1/fixtures/backend/function-protocol.json', import.meta.url), 'utf8'));

const asked = (host, method) => host.waitFor((message) => message.method === method, method);
const receive = (host, channelID, text) => host.notify('lithe/host/channels/didReceive', { channelID, text });
const end = (host, channelID, code) => host.notify('lithe/host/channels/didClose', { channelID, code, message: 'It ended.' });
const announce = (host, channelID) =>
  host.notify('lithe/host/channels/didOpen', { channelID, pluginID: THEMES, point: POINT, version: 1 });

async function session(backend) {
  const host = new TestHost(backend);
  await host.initialize();
  return host;
}

/** A session and one channel its backend opened, with the text "early" right behind the answer. */
async function opened() {
  const backend = createBackend();
  const host = await session(backend);
  const opening = backend.host.channels.open(THEMES, POINT);
  const request = await asked(host, 'lithe/host/channels/open');
  assert.deepEqual(request.params, { pluginID: THEMES, point: POINT });
  host.send({ id: request.id, result: { channelID: 'channel-1', version: 2 } });
  receive(host, 'channel-1', 'early');
  return { host, channel: await withTimeout(opening, 'the channel') };
}

test('an opened channel sends and receives in order', async () => {
  const { host, channel } = await opened();
  assert.deepEqual([channel.pluginID, channel.point, channel.version, channel.closed], [THEMES, POINT, 2, null]);
  receive(host, 'channel-1', 'second');
  assert.equal(await channel.receive(), 'early');
  assert.equal(await withTimeout(channel.receive(), 'the second text'), 'second');

  const sending = channel.send('hello');
  const request = await asked(host, 'lithe/host/channels/send');
  assert.deepEqual(request.params, { channelID: 'channel-1', text: 'hello' });
  host.send({ id: request.id, result: null });
  await withTimeout(sending, 'the send');
  await host.close();
});

test('everything sent before the end is read first', async () => {
  const { host, channel } = await opened();
  receive(host, 'channel-1', 'last');
  end(host, 'channel-1', 'plugin.channel.peerUnavailable');
  const texts = [];
  for await (const text of channel) texts.push(text);
  assert.deepEqual(texts, ['early', 'last']);
  assert.deepEqual(channel.closed, { code: 'plugin.channel.peerUnavailable', message: 'It ended.' });
  assert.equal(await channel.receive(), null);
  // It is over, so closing it asks for nothing.
  channel.close();
  await host.close();
  assert.ok(!host.messages.some((message) => message.method === 'lithe/host/channels/close'));
});

test('closing a channel asks once, and its end still arrives', async () => {
  const { host, channel } = await opened();
  assert.equal(await channel.receive(), 'early');
  const next = channel.receive();
  channel.close();
  channel.close();
  const request = await asked(host, 'lithe/host/channels/close');
  assert.deepEqual(request.params, { channelID: 'channel-1' });
  host.send({ id: request.id, result: null });
  end(host, 'channel-1', 'plugin.channel.closed');
  assert.equal(await withTimeout(next, 'the end'), null);
  assert.equal(channel.closed.code, 'plugin.channel.closed');
  await host.close();
  assert.equal(host.messages.filter((message) => message.method === 'lithe/host/channels/close').length, 1);
});

test('an aborted receive leaves the next text to the next one', async () => {
  const { host, channel } = await opened();
  assert.equal(await channel.receive(), 'early');
  const controller = new AbortController();
  const aborted = channel.receive({ signal: controller.signal });
  controller.abort();
  await assert.rejects(aborted, { name: 'AbortError' });
  const next = channel.receive();
  receive(host, 'channel-1', 'kept');
  assert.equal(await withTimeout(next, 'the text'), 'kept');
  await host.close();
});

test('the end of the session ends its channels', async () => {
  const { host, channel } = await opened();
  assert.equal(await channel.receive(), 'early');
  const next = channel.receive();
  await host.close();
  assert.equal(await withTimeout(next, 'the end'), null);
  assert.equal(channel.closed.code, 'sdk.session.closed');
});

test('a channel that opens after its caller gave up is closed', async () => {
  const backend = createBackend();
  const host = await session(backend);
  const controller = new AbortController();
  const opening = backend.host.channels.open(THEMES, POINT, { signal: controller.signal });
  const request = await asked(host, 'lithe/host/channels/open');
  controller.abort();
  await assert.rejects(opening, { name: 'AbortError' });
  assert.equal((await asked(host, '$/cancelRequest')).params.id, request.id);
  // Lithe had connected it before it read the cancellation.
  host.send({ id: request.id, result: { channelID: 'channel-1', version: 2 } });
  assert.deepEqual((await asked(host, 'lithe/host/channels/close')).params, { channelID: 'channel-1' });
  await host.close();
});

test('a channel another plugin opens reaches the handler and closes with it', async () => {
  const seen = [];
  const read = gate();
  const release = gate();
  const backend = createBackend().onChannel(async (channel) => {
    seen.push(channel.pluginID, channel.version, await channel.receive());
    read.open();
    await release.opened;
  });
  const host = await session(backend);
  announce(host, 'channel-7');
  receive(host, 'channel-7', 'hello');
  await withTimeout(read.opened, 'the handler');
  assert.deepEqual(seen, [THEMES, 1, 'hello']);
  assert.ok(!host.messages.some((message) => message.method === 'lithe/host/channels/close'));
  release.open();
  assert.deepEqual((await asked(host, 'lithe/host/channels/close')).params, { channelID: 'channel-7' });
  await host.close();
});

test('without a handler a channel is closed', async () => {
  const host = await session(createBackend());
  announce(host, 'channel-7');
  await asked(host, 'lithe/host/channels/close');
  assert.ok(host.messages.some((message) => message.method === 'lithe/log' && message.params.code === 'channel_unhandled'));
  await host.close();
});

test('peers are listed with their data, and changes announced', async () => {
  const changed = gate();
  let point;
  const backend = createBackend().onChannelPeersChanged((id) => {
    point = id;
    changed.open();
  });
  const host = await session(backend);
  const listing = backend.host.channels.peers(POINT);
  const request = await asked(host, 'lithe/host/channels/peers');
  assert.deepEqual(request.params, { point: POINT });
  const peers = [{ pluginID: THEMES, version: 2, data: { title: 'Nord' } }, { pluginID: 'dev.lithe.fixture.plain', version: 1 }];
  host.send({ id: request.id, result: { peers } });
  assert.deepEqual(await withTimeout(listing, 'the peers'), peers);
  host.notify('lithe/host/channels/didChangePeers', { point: POINT });
  await withTimeout(changed.opened, 'the change');
  assert.equal(point, POINT);
  await host.close();
});

test('a refused channel keeps its code', async () => {
  const backend = createBackend();
  const host = await session(backend);
  for (const { name, code, rpcCode } of fixture.channelErrors) {
    assert.equal(HOST_ERRORS[code], rpcCode, name);
    const opening = backend.host.channels.open(THEMES, POINT);
    opening.catch(() => {});
    const request = await asked(host, 'lithe/host/channels/open');
    host.messages.length = 0;
    // The number alone names the code.
    host.send({ id: request.id, error: { code: rpcCode, message: 'Refused.' } });
    await assert.rejects(withTimeout(opening, name), { code });
  }
  await host.close();
});

test('channel notifications are the SDK\'s', () => {
  for (const event of ['didOpen', 'didReceive', 'didClose', 'didChangePeers']) {
    assert.throws(() => createBackend().onHostNotification(`lithe/host/channels/${event}`, () => {}), { code: 'sdk.method.reserved' });
  }
});
