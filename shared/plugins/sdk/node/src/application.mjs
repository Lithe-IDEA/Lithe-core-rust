// API-29 application replies. Program arguments, cwd and environment stay in the host.
export function applicationTargets(targets) {
  return { targets: Array.from(targets) };
}

export function applicationLaunch(args, temporaryFiles = []) {
  const result = { arguments: Array.from(args) };
  if (temporaryFiles.length) result.temporaryFiles = Array.from(temporaryFiles);
  return result;
}
