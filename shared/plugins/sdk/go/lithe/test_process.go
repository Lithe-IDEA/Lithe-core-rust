package lithe

import "maps"

// TestProcess copies the run/start request and binds it to the runID of
// this standalone test runner invocation. The host owns cancellation
// and console delivery. Pass the current runID again for each rerun.
func TestProcess(runID string, start map[string]any) map[string]any {
	result := make(map[string]any, len(start)+1)
	maps.Copy(result, start)
	result["testRunID"] = runID
	return result
}
