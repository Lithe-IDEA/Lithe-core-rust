// API-23 run/start. The host checks the function ID and argument sizes.
export function rerun(functionID, data, alternateData) {
  const args = alternateData === undefined ? [data] : [data, alternateData];
  if (args.some(v => v == null || typeof v !== 'object' || Array.isArray(v))) {
    throw new TypeError('Rerun arguments must be objects');
  }
  const target = { function: functionID, data };
  if (alternateData !== undefined) target.alternateData = alternateData;
  return target;
}
