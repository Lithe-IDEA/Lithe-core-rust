# Querying an open project

A code review panel can use `diagnostics.read` and `symbols.read` to link
errors to definitions. A build monitor can instead request `operations.read`
to show recent failures without gaining permission to stop or start tasks.
Both discover the current workspace with `workspace.metadata`. Supply only
the live reference and discard it when the workspace changes. Check each
method with the SDK's support probe before enabling an action.

For example, to look up a definition in Node.js with a reference from
`host.workspace.listContexts()`:

```js
if (await host.supports('lithe/host/symbols/query')) {
  const result = await host.symbols.query(context, {
    kind: 'definition', path: 'src/main.c', line: 3, column: 8
  });
  if (!result.error) showLocations(result.locations, result.origin);
}
```

Go exposes `host.Symbols().Query(context, params)`, Rust
`host.symbols().query(&context, params)` and Java
`host.symbols().query(context, params)`. All four use the normal scoped host
request, cancellation, diagnostics and error handling. The service groups
are diagnostics, symbols, build, run and operations. The SDK's own logging
diagnostics remain separate from the workspace diagnostic service.

For a changed file request `diagnostics/checkDocument` with its own
`diagnostics.check` permission. Continue only on a verified clean result.
Show errors with their original paths and positions. Show pending and
unavailable states explicitly. Ask for an actual build when project-wide
verification is required. For a build, use `build/inspect` and select an
existing task. If an explicit wait returns `finished:false`, query
`operations/list` to inspect its terminal `state` / `failureKind` / `errorCount`,
call `diagnostics/read` with that `operationID` to fetch structured compilation
errors, or read the operation's output before deciding what to do.
Never restart on an expired ID or infer success from a text filter.

[Parameters, limits, permissions and response states](../contract/v1/README.md#workspace-diagnostics-navigation-and-executions)
