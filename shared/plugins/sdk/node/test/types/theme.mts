// A theme-only package authors a manifest and never creates a backend.
import { themeDefinition, themeContributions, type ThemeContributions } from '@lithe/plugin-sdk';

const theme = themeDefinition('dusk', 'Dusk', 'dark', {
  extends: 'default-dark',
  palette: { warm: '#FFB955' },
  syntax: { keyword: '#ABC' },
  textMateRules: [{ scope: ['entity.name.function'], settings: { foreground: '@warm', fontStyle: 'italic' } }],
  semanticTokenColors: { 'method.declaration': { foreground: '#ACF', bold: true } },
});
const contributes: ThemeContributions = themeContributions([theme], [
  { id: 'badge', description: 'Status badge background', light: '#234', dark: '#ABC' },
]);
void contributes;
// @ts-expect-error A theme must have a concrete light or dark appearance.
themeDefinition('bad', 'Unknown', 'system');
// @ts-expect-error Each contributed color needs a default for both slots.
themeContributions([], [{ id: 'badge', description: 'Status badge background', dark: '#ABC' }]);
