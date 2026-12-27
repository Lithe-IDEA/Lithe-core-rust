import assert from 'node:assert/strict';
import { test } from 'node:test';
import { applicationLaunch, applicationTargets } from '../src/index.mjs';

test('workspace applications keep argv boundaries and preserve empty choices', () => {
  assert.deepEqual(applicationTargets([]), { targets: [] });
  assert.deepEqual(applicationLaunch([]), { arguments: [] });
  const files = [{ name: 'args', contents: 'demo.App' }];
  assert.deepEqual(applicationLaunch(['two words'], files), { arguments: ['two words'], temporaryFiles: files });
});
