package lithe

// Rerun returns the rerun member of an API-23 run/start request. Data
// repeats the original mode. Supply a non-nil alternateData for the same
// target in the opposite mode to expose a temporary Run/Debug pair.
func Rerun(function string, data, alternateData map[string]any) map[string]any {
	if data == nil {
		data = map[string]any{}
	}
	result := map[string]any{"function": function, "data": data}
	if alternateData != nil {
		result["alternateData"] = alternateData
	}
	return result
}
