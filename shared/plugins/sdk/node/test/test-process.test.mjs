import assert from 'node:assert/strict';
import { test } from 'node:test';
import { testProcess } from '../src/index.mjs';

test('a child process belongs only to the current test run', () => {
  const start = { label: 'example', testRunID: 'previous' };
  assert.deepEqual(testProcess('current', start), { label: 'example', testRunID: 'current' });
  assert.equal(start.testRunID, 'previous');
});
