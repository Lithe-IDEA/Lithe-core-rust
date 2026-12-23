// Official Node.js SDK for Lithe plugin backends.
// Guide: sdk/node/README.md. Wire contract: contract/v1/README.md.

export { attachmentLink, createBackend, textWithLinks } from './backend.mjs';
export { HostError, PluginError, PluginSdkError } from './errors.mjs';
export { HostPath } from './host.mjs';
export { runProcess } from './process.mjs';
export { openStateStore } from './state.mjs';
export { HOST_ERRORS, HOST_METHODS, isFunctionId, isVcsId, LIMITS, VCS_ERRORS } from './protocol.mjs';
export { themeDefinition, themeContributions } from './theme.mjs';

// Manifest authoring only. Core validates the package; this is not a host service.
export const TERMINAL_PROVIDER_PERMISSION = 'terminal.provide';
export function terminalProvider(id, title, nativeView, variants, icon) {
  return { id, title, ...(icon && { icon }), nativeView, variants };
}
export function terminalProviderEvent(provider) {
  return 'onTerminalProvider:' + provider.id;
}
