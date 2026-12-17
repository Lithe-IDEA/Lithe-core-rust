// Native agent sessions and the agents host service (plan API-45), driven by
// the test host and contract/v1/fixtures/agents/native-session.json.

import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { createBackend, HostError } from '../src/index.mjs';
import { gate, TestHost, withTimeout } from './harness.mjs';

test('session conversion carries absolute paths and complete UTF-8 snapshots over ordinary functions', async (t) => {
  const load = (name) => JSON.parse(readFileSync(new URL(`../../../contract/v1/fixtures/agents/${name}`, import.meta.url), 'utf8'));
  const { functionID, params, result, emptyResult } = load('record-convert.json');
  const [agent] = load('converted-sessions.plugin.json').agents;
  const [source] = agent.sessionSources;
  assert.equal(source.convert, functionID);
  assert.equal(params.agentID, agent.id);
  assert.equal(params.sourceID, source.id);
  const calls = [];
  const backend = createBackend().function(source.convert, (input) => {
    calls.push(input);
    return calls.length === 1 ? result : emptyResult;
  });
  const host = new TestHost(backend);
  t.after(() => host.close());
  await host.initialize();
  for (const [operationID, expected] of [['first', result], ['second', emptyResult]]) {
    const response = await host.request('lithe/function/invoke', { functionID, operationID, params });
    assert.deepEqual(response.result, expected);
  }
  assert.deepEqual(calls, [params, params]);
});

test('paged conversion sends known only once and continues an LF-delimited file', async (t) => {
  const load = (name) => JSON.parse(readFileSync(new URL(`../../../contract/v1/fixtures/agents/${name}`, import.meta.url), 'utf8'));
  const { functionID, params, result, pages } = load('record-convert.json');
  const [source] = load('paged-sessions.plugin.json').agents[0].sessionSources;
  assert.equal(source.paged, true);
  assert.equal(source.convert, functionID);
  const [old] = result.files;
  const known = { [old.name]: createHash('sha256').update(old.content, 'utf8').digest('hex') };
  const calls = [];
  const host = new TestHost(createBackend().function(functionID, (input) => {
    calls.push(input);
    return pages[calls.length - 1].result;
  }));
  t.after(() => host.close());
  await host.initialize();
  const invoke = async (operationID, extra) => (await host.request('lithe/function/invoke', {
    functionID, operationID, params: { ...params, ...extra },
  })).result;
  const first = await invoke('first', { known });
  assert.deepEqual(first, pages[0].result);
  assert.deepEqual(first.files[0], { name: old.name, unchanged: true });
  assert.match(first.nextCursor, /^[\x00-\x7f]{1,128}$/);
  const last = await invoke('last', { cursor: first.nextCursor });
  assert.deepEqual(last, pages[1].result);
  assert.deepEqual(calls, pages.map((page) => page.params));
  assert.equal('nextCursor' in last, false);
  const part = first.files[1];
  assert.equal(part.more, true);
  assert.equal(last.files[0].name, part.name);
  assert.equal('more' in last.files[0], false);
  assert.equal(part.content + last.files[0].content, '{"session":"c"}\n{"text":"完成"}\n');
});

const fixture = JSON.parse(
  readFileSync(new URL('../../../contract/v1/fixtures/agents/native-session.json', import.meta.url), 'utf8'),
);

/**
 * A backend whose handlers record every call as `[session, call, args...]`,
 * as the fixture lists them. It fails to start sessions in /work/broken and
 * fails prompts that say fail. agent-1's first output waits until agent-2
 * exited, so sessions sharing one queue never get past it.
 */
function recordingBackend() {
  const calls = [];
  const waiters = [];
  const otherExited = gate();
  const backend = createBackend({ name: 'agents-test' });
  backend.onAgentSessions(async (start, session) => {
    assert.equal(session.id, start.session);
    if (start.cwd === '/work/broken') throw new Error('start_failed');
    const record = (...call) => {
      calls.push([start.session, ...call]);
      for (const waiter of waiters.splice(0)) waiter();
    };
    record('start', { ...start });
    if (start.agentID === 'composer') {
      await session.reportComposerItems(fixture.composer.reports[0].events[0].items);
      await session.reportComposerItems([]);
    }
    const handler = {
      async output(lines) {
        if (start.session === 'agent-1' && lines.includes('one')) {
          await withTimeout(otherExited.opened, 'agent-2 to exit while agent-1 waits');
        }
        record('output', lines);
      },
      async prompt(turn, text) {
        record('prompt', turn, text);
        if (text === 'fail') throw new Error('prompt_failed');
      },
      promptAttachments(turn, text, attachments) {
        record('prompt', turn, text, attachments);
      },
      promptReferences(turn, text, attachments, references) {
        if (references.length) record('promptReferences', turn, text, attachments, references);
        else if (attachments.length) {
          if (handler.promptAttachments) return handler.promptAttachments(turn, text, attachments);
          return handler.prompt(turn, text);
        } else return handler.prompt(turn, text);
      },
      steerReferences(turn, input, text, attachments, references) {
        if (references.length) record('steerReferences', turn, input, text, attachments, references);
        else return handler.steer(turn, input, text, attachments);
      },
      steer(turn, input, text, attachments) {
        record('steer',turn,input,text,attachments);
        if (text === 'fail') throw new Error('steer_failed');
      },
      answerQuestion(turn, request, answers, cancelled) { record('answerQuestion',turn,request,answers,cancelled); },
      cancel(turn) {
        record('cancel', turn);
      },
      decidePermission(turn, permission, option) {
        record('decidePermission', turn, permission, option);
      },
      setConfigOption(option, value) {
        record('setConfigOption', option, value);
      },
      exited(exitCode) {
        record('exited', exitCode);
        if (start.session === 'agent-2') otherExited.open();
      },
    };
    // Agent plain has no attachment handling of its own: the SDK's default
    // turns file links into prompt text.
    if (start.agentID === 'plain') {
      delete handler.promptAttachments;
      delete handler.promptReferences;
    }
    return handler;
  });

  /**
   * The calls of every session once `wanted` calls arrived. Every session's
   * last call is its exit, so nothing follows the count.
   */
  async function bySession(wanted) {
    await withTimeout(new Promise((resolve) => {
      const check = () => (calls.length >= wanted ? resolve() : waiters.push(check));
      check();
    }), `${wanted} session calls`);
    const sessions = {};
    for (const [session, ...call] of calls) (sessions[session] ??= []).push(call);
    return sessions;
  }

  return { backend, bySession };
}

function sendAll(host, notifications) {
  for (const { method, params } of notifications) host.notify(method, params);
}

function count(expected) {
  return Object.values(expected).reduce((sum, calls) => sum + calls.length, 0);
}

function failureCodes(host) {
  return host.messages
    .filter((message) => message.method === 'lithe/log' && message.params.kind === 'operationFailed')
    .map((message) => message.params.code);
}

test('each agent session gets its notifications in order from start to exit', async () => {
  const { backend, bySession } = recordingBackend();
  const host = new TestHost(backend);
  await host.initialize();
  sendAll(host, fixture.sessions.notifications);
  const expected = fixture.sessions.calls;
  assert.deepEqual(await bySession(count(expected)), expected);
  assert.equal(await host.close(), 1);
  // agent-9 never started, so its output reaches no handler.
  assert.deepEqual(failureCodes(host), ['agent_session_unknown']);
});

test('a failed agent start or prompt ends the turn as failed', async () => {
  const { backend, bySession } = recordingBackend();
  const host = new TestHost(backend);
  await host.initialize();
  const { failures } = fixture;
  sendAll(host, failures.notifications);
  // Each session waits for Core's answer, so answer the reports as they come.
  const answered = new Set();
  const reports = [];
  for (let index = 0; index < failures.reports.length; index += 1) {
    const report = await host.waitFor(
      (message) => message.method === 'lithe/host/agents/report' && !answered.has(message.id),
      'a turnEnded report',
    );
    answered.add(report.id);
    reports.push(report.params);
    host.send({ id: report.id, result: {} });
  }
  const sorted = (list) => list.map((report) => JSON.stringify(report)).sort();
  assert.deepEqual(sorted(reports), sorted(failures.reports));
  assert.deepEqual(await bySession(count(failures.calls)), failures.calls);
  assert.equal(await host.close(), 1);
});

test('agent host methods send the fixture requests', async () => {
  const backend = createBackend({ name: 'agents-test' });
  const host = new TestHost(backend);
  await host.initialize();
  for (const entry of fixture.methods) {
    const before = host.messages.length;
    const call = entry.call === 'write'
      ? backend.host.agents.write(entry.session, entry.lines)
      : entry.call === 'report'
        ? backend.host.agents.report(entry.session, entry.events)
        : backend.host.agents.usage(entry.params);
    const request = await host.waitFor(
      (message) => host.messages.indexOf(message) >= before && message.method === entry.request.method,
      entry.request.method,
    );
    assert.deepEqual(request.params, entry.request.params);
    const answer = entry.result ?? {};
    host.send({ id: request.id, result: answer });
    assert.deepEqual(await withTimeout(call, entry.call), entry.call === 'usage' ? answer : undefined);
  }
  assert.equal(await host.close(), 1);
});

test('agent notifications are routed only through agent sessions', async () => {
  const backend = createBackend({ name: 'agents-test' });
  for (const method of ['lithe/host/agents/didStart', 'lithe/host/agents/didOutput', 'lithe/host/agents/didExit']) {
    assert.throws(() => backend.onHostNotification(method, () => {}), { code: 'sdk.method.reserved' });
  }
  // Without a registration a started session is only logged.
  const host = new TestHost(backend);
  await host.initialize();
  host.notify('lithe/host/agents/didStart', { session: 'agent-1', agentID: 'example', cwd: '/work/orders' });
  host.notify('lithe/host/agents/didOutput', { session: 'agent-1', lines: ['one'] });
  // The backend reads both before it reads the end of the input.
  assert.equal(await host.close(), 1);
  assert.deepEqual(failureCodes(host), ['agent_unhandled']);
});

test('collaboration routes steering and confirms question delivery', async () => {
  const { backend, bySession } = recordingBackend();
  const host = new TestHost(backend);
  await host.initialize();
  const part = fixture.collaboration;
  sendAll(host, part.notifications);
  const answered = new Set();
  for (const expected of part.reports) {
    const report = await host.waitFor(
      message => message.method === 'lithe/host/agents/report' && !answered.has(message.id),
      'interaction delivery',
    );
    answered.add(report.id);
    assert.deepEqual(report.params, expected);
    host.send({ id: report.id, result: {} });
  }
  assert.deepEqual(await bySession(count(part.calls)), part.calls);
  assert.equal(await host.close(), 1);
  assert.deepEqual(failureCodes(host), []);
});

test('composer capability, references and typed reports match the contract', async () => {
  const { backend, bySession } = recordingBackend();
  const host = new TestHost(backend);
  await host.initialize();
  const part = fixture.composer;
  sendAll(host, part.notifications);
  const answered = new Set();
  for (const expected of part.reports) {
    const report = await host.waitFor(message => message.method === 'lithe/host/agents/report' && !answered.has(message.id), 'composer catalog');
    answered.add(report.id);
    assert.deepEqual(report.params, expected);
    host.send({ id: report.id, result: {} });
  }
  assert.deepEqual(await bySession(count(part.calls)), part.calls);
  await host.close();
  assert.deepEqual(failureCodes(host), []);
});

test('typed composer reports preserve reused host error codes and numbers', async () => {
  const backend = createBackend({ name: 'agents-test' });
  const received = [];
  const finished = gate();
  backend.onAgentSessions(async (start, session) => {
    for (const wire of fixture.composer.refusals) {
      try { await session.reportComposerItems([]); }
      catch (error) {
        assert.ok(error instanceof HostError);
        received.push({ code: error.code, rpcCode: error.rpcCode });
      }
    }
    finished.open();
    return { prompt() {}, output() {}, decidePermission() {} };
  });
  const host = new TestHost(backend);
  await host.initialize();
  host.notify('lithe/host/agents/didStart', fixture.composer.notifications[0].params);
  const answered = new Set();
  for (const wire of fixture.composer.refusals) {
    const report = await host.waitFor(message => message.method === 'lithe/host/agents/report' && !answered.has(message.id), 'composer refusal');
    answered.add(report.id);
    assert.deepEqual(report.params.events, [{ kind: 'composerItems', items: [] }]);
    host.send({ id: report.id, error: wire });
  }
  await withTimeout(finished.opened, 'composer refusals to propagate');
  assert.deepEqual(received, fixture.composer.refusals.map(wire => ({ code: wire.data.code, rpcCode: wire.code })));
  await host.close();
});
