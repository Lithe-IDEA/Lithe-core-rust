import assert from 'node:assert/strict';
import { test } from 'node:test';
import { rerun } from '../src/index.mjs';

test('single-mode reruns omit alternateData, paired reruns retain empty objects', () => {
  const data = { debug: true };
  const single = { function: 'app.run', data };
  assert.deepEqual(rerun('app.run', data), single);
  assert.deepEqual(rerun('app.run', data, {}), { ...single, alternateData: {} });
  assert.throws(() => rerun('app.run', data, []), TypeError);
});
