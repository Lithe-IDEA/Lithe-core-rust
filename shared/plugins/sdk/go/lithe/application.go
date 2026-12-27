package lithe

// ApplicationTarget fills the target field and optional additional text fields.
type ApplicationTarget struct {
	Title  string            `json:"title"`
	Detail string            `json:"detail,omitempty"`
	Values map[string]string `json:"values"`
}

// ApplicationTargets returns the picker reply for an API-29 workspace application.
func ApplicationTargets(items ...ApplicationTarget) map[string]any {
	return map[string]any{"targets": append([]ApplicationTarget{}, items...)}
}

// ApplicationLaunch returns only the argument prefix and optional run/start temporary files.
// The host supplies the executable and appends the user's program arguments.
func ApplicationLaunch(arguments []string, files ...map[string]any) map[string]any {
	result := map[string]any{"arguments": append([]string{}, arguments...)}
	if len(files) > 0 {
		result["temporaryFiles"] = files
	}
	return result
}
