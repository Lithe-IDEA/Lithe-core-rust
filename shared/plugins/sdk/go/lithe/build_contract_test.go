package lithe_test

import (
	"github.com/Lithe-IDEA/Lithe-core-rust/shared/plugins/sdk/go/lithe"
	"os"
	"testing"
)

func TestBuildExecutionContract(t *testing.T) {
	data, err := os.ReadFile("../../../contract/v1/fixtures/build-providers/build-execution-protocol.json")
	must(t, err)
	fixture := j(t, string(data))
	params := at(fixture, "request", "params").(map[string]any)
	params["operationID"] = at(fixture, "progress", "operationID")
	h, _ := buildHost(t, lithe.BuildProvider{Execute: func(r lithe.BuildExecuteRequest, c *lithe.BuildContext) (lithe.BuildResult, error) {
		if r.OperationID != "42" || r.Task != "build" || r.Root != "." {
			return lithe.BuildResult{}, lithe.NewPluginError("fixture.invalid", "Unexpected request")
		}
		pct := 50
		c.Report("Building", "compiling\n", &pct)
		return lithe.BuildResult{Output: "built\n"}, nil
	}}, `[0]`)
	h.request(42, at(fixture, "request", "method").(string), params)
	answer, before := h.answer(42)
	eq(t, answer["result"], encode(t, at(fixture, "result")))
	if len(before) != 2 || before[0]["method"] != "lithe/build/progress" {
		t.Fatalf("unexpected frames: %v", before)
	}
	eq(t, before[0]["params"], encode(t, at(fixture, "progress")))
}
