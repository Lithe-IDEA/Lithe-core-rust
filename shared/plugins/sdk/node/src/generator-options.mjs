// API-33. The service determines the schema inside metadata. The host only
// accepts a selector and lists of display options from the decoder.
export function generatorOptionRequest(params) {
  const data = params?.metadata;
  if (!data || typeof data !== 'object' || Array.isArray(data)) {
    throw new TypeError('Expected project generator metadata');
  }
  return { metadata: data };
}

export function generatorOptions(defaultValue, selectors, items, availableFor) {
  const result = { default: defaultValue, selectors, items };
  if (availableFor !== undefined) result.availableFor = availableFor;
  return result;
}
