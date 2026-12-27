// Use the runID of the current API-29 standalone test runner invocation.
export function testProcess(runID, start) {
  return { ...start, testRunID: runID };
}
