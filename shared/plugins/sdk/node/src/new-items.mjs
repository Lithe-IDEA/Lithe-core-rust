// ui.newItems (API-03, API-33). The host owns validation of proposals and
// creation below the selected directory. Providers never write the result.
export function newItemRequest(value) {
  if (!value || typeof value !== 'object' || Array.isArray(value)
      || ['actionID', 'directory', 'name', 'language'].some(k => typeof value[k] !== 'string')
      || ['variantID', 'sourceRoot'].some(k => value[k] !== undefined && typeof value[k] !== 'string')) {
    throw new TypeError('Invalid New item request');
  }
  return value;
}

export function newItemFile(path, text) {
  return { path, text };
}

export function newItemDirectory(path) {
  return { path };
}

export function newItemError(error) {
  return { error };
}
