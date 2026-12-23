import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { terminalProvider, terminalProviderEvent, TERMINAL_PROVIDER_PERMISSION } from '../src/index.mjs';

test('native terminal manifest has its own activation and permission', () => {
  const url = new URL('../../../contract/v1/fixtures/ui/native-terminal.plugin.json', import.meta.url);
  const manifest = JSON.parse(readFileSync(url, 'utf8'));
  const { id, title, nativeView, variants } = manifest.ui.terminalProviders[0];
  const entry = terminalProvider(id, title, nativeView, variants);
  assert.deepEqual(entry, manifest.ui.terminalProviders[0]);
  const icon = { path: 'icons/terminal.svg', mode: 'original' };
  assert.deepEqual(terminalProvider(id, title, nativeView, variants, icon).icon, icon);
  assert.equal(terminalProviderEvent(entry), manifest.activationEvents[0]);
  assert.equal(TERMINAL_PROVIDER_PERMISSION, manifest.permissions[1]);
});
