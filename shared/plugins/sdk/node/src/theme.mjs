// Manifest helpers never activate a backend. The installer validates the
// complete document, including capability and permission declarations.
export function themeDefinition(id, name, type, styles = {}) {
  return { ...styles, version: 1, id, name, type };
}
export function themeContributions(themes = [], colors = []) {
  return { ...(themes.length ? { themes } : {}), ...(colors.length ? { colors } : {}) };
}
