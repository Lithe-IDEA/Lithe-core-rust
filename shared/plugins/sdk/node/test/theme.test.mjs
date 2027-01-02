import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { themeDefinition, themeContributions } from '../src/index.mjs';

test('author a theme-only manifest with a scoped color', () => {
  const url = new URL('../../../contract/v1/fixtures/manifest/themes.plugin.json', import.meta.url);
  const { contributes } = JSON.parse(readFileSync(url, 'utf8'));
  const theme = themeDefinition('dusk', 'Dusk', 'dark', {
    colors: { 'ui.primary': '#AADDEE', 'plugin.dev.lithe.test.themes.badge': '#FC0' },
    syntax: { keyword: '#ABC' },
    extends: 'default-dark',
    palette: { warm: '#FFB955' },
    textMateRules: [{ scope: 'entity.name.function', settings: { foreground: '@warm', fontStyle: 'italic' } }],
    semanticTokenColors: { 'method.declaration': { foreground: '#ACF', fontStyle: 'bold' } },
  });
  assert.deepEqual(themeContributions([theme], [
    { id: 'badge', description: 'Status badge background', light: '#234', dark: '#ABC' },
  ]), contributes);
});

test('author a snippet manifest', () => {
  const url = new URL('../../../contract/v1/fixtures/manifest/snippets.plugin.json', import.meta.url);
  const { contributes } = JSON.parse(readFileSync(url, 'utf8'));
  assert.deepEqual(themeContributions([], [], [{
    prefix: 'forr',
    body: 'for ${1:item} in ${2:items} {\n\t$0\n}',
    description: 'Loop over a list',
    languages: ['sample'],
  }]), contributes);
});
