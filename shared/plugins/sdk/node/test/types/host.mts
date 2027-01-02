// Check the host-service declarations the way a plugin uses them.
import {
  createBackend,
  HOST_ERRORS,
  HOST_METHODS,
  HostError,
  HostPath,
  type ContextReference,
  type JsonValue,
  type RemotePlatform,
  type Subscription,
  type WorkspaceContext,
} from '@lithe/plugin-sdk';

const backend = createBackend();
backend.onReady(async () => { await backend.host.workspace.listContexts(); });
const version: number | null = backend.functionsVersion;
const locale: string | null = backend.locale;
void version;
void locale;

backend.function('query.run', async (_params, context) => {
  const secret: string | null = await context.host.credentials.get('connection.prod');
  await context.host.credentials.set('connection.prod', secret ?? '');
  const workspace: ContextReference | null = context.workspaceContext;
  if (!workspace) return null;
  const { runID } = await context.host.tests.start(workspace, { runner: 'tests.run', filters: ['case'], onFinish: 'tests.done' });
  const page = await context.host.tests.results(workspace, { runID });
  const status: string | undefined = page.tests[0]?.status;
  void status;
  const { folders } = await context.host.workspace.getFolders(workspace);
  const root = folders[0];
  if (!root) return null;
  const file = await context.host.workspace.readFile(workspace, { resource: { rootID: root.rootID, path: 'README.md' }, maximumBytes: 4096 });
  const truncated: boolean = file.isTruncated;
  const identity: { sha256: string; byteCount: number; isTruncated: boolean } = file.identity;
  const entry = await context.host.workspace.stat(workspace, { resource: file.resource });
  const modified: number | null = entry.modifiedMilliseconds;
  // @ts-expect-error Modification time can be unavailable or before the epoch.
  const knownModified: number = entry.modifiedMilliseconds;
  void identity; void modified; void knownModified;
  const { selectedIndex } = await context.host.window.showInformation(workspace, { text: 'Done', actions: ['Open'] });
  const choice: number | null = selectedIndex;
  return { truncated, choice };
});

backend.function('project.describe', async (_params, context) => {
  // The calling plugin of a relayed call, or null.
  const caller: { readonly pluginID: string } | null = context.caller;
  const callerID: string | undefined = caller?.pluginID;
  void callerID;
  if (caller) {
    // @ts-expect-error The caller is read-only.
    caller.pluginID = 'dev.example.other';
  }
  const workspace = context.workspaceContext;
  if (!workspace) return null;
  const { providers } = await context.host.functions.providers('languageImport.settings');
  const provider: { pluginID: string; version: number } | undefined = providers[0];
  if (!provider) return null;
  const { value } = await context.host.functions.invoke(workspace, {
    pluginID: provider.pluginID,
    functionID: 'languageImport.settings',
    params: { project: 'app' },
    timeoutMilliseconds: 5000,
    parentOperationID: 'op-1',
  }, { signal: new AbortController().signal });
  const result: JsonValue = value;
  // The minimum a call needs is the provider and the function.
  await backend.host.functions.invoke(workspace, { pluginID: provider.pluginID, functionID: 'languageImport.settings' });
  // @ts-expect-error A relayed call names the plugin that provides the function.
  await context.host.functions.invoke(workspace, { functionID: 'languageImport.settings' });
  // @ts-expect-error A relayed call's params are an object.
  await context.host.functions.invoke(workspace, { pluginID: provider.pluginID, functionID: 'languageImport.settings', params: 'x' });
  // @ts-expect-error A parent operation ID is a string.
  await context.host.functions.invoke(workspace, { pluginID: provider.pluginID, functionID: 'languageImport.settings', parentOperationID: 17 });
  // @ts-expect-error A relayed call takes the workspace context first.
  await context.host.functions.invoke({ pluginID: provider.pluginID, functionID: 'languageImport.settings' });
  // @ts-expect-error The providers of a function are asked by its function ID.
  await context.host.functions.providers({ functionID: 'languageImport.settings' });
  return result;
});

backend.onCommand('db.refresh', async ({ commandID, workspaceContext }) => {
  const id: string = commandID;
  void id;
  if (!workspaceContext) return;
  if (await backend.host.supports('lithe/host/workspace/watch')) {
    const subscription: Subscription = await backend.host.workspace.watch(
      workspaceContext,
      { resource: { rootID: 'r1', path: '' }, recursive: true },
      (event, { sequence, gap }) => {
        const next: number = sequence;
        const missed: boolean = gap;
        void event; void next; void missed;
      },
    );
    await subscription.dispose();
    const document: Subscription = await backend.host.documents.watch(workspaceContext, { documentID: 'd1' }, () => {});
    await document.dispose();
    const download: Subscription = await backend.host.network.download(
      workspaceContext,
      { url: 'https://example.test/a.zip', path: 'downloads/a.zip' },
      (event) => {
        if (event.state === 'finished') event.path.length;
        else if (event.state === 'failed') event.reason?.length;
      },
    );
    await download.dispose();
    await backend.host.editor.registerProviders(workspaceContext, {
      id: 'coverage',
      selector: { languages: ['sample'] },
      providers: {
        lineDecorations: {
          function: 'sample.coverage',
          // @ts-expect-error A style draws a background, a gutter bar or both.
          styleLegend: [{ id: 'covered', gutter: { light: '#34A853', dark: '#57BB6B' } }, { id: 'empty' }],
        },
      },
    });
  }
});

backend.onSettingsChanged(({ context, revision, values }) => {
  const enabled: boolean = values.enabled === true;
  void [context.contextID, revision, enabled];
});
async function workspaceActions(context: ContextReference) {
  const host = backend.host;
  await host.window.openSettings(context, { target: 'plugin', pluginID: 'dev.lithe.test.notes' });
  await host.window.setViewBadge(context, { target: 'editorTab', viewID: 'notes', visible: true, key: 'one' });
  const { trusted } = await host.workspace.requestTrust(context);
  await host.workspace.openFolder(context);
  await host.editor.showWorkspaceChanges(context);
  const { values } = await host.workspace.watchSettings(context);
  // @ts-expect-error Trust is decided by the host, not the caller.
  await host.workspace.requestTrust(context, { trusted: true });
  // @ts-expect-error The marketplace does not take a plugin ID.
  await host.window.openSettings(context, { target: 'marketplace', pluginID: 'other' });
  return { trusted, values };
}
void workspaceActions;

backend.onContextsChanged(async ({ revision }) => {
  const { contexts } = await backend.host.workspace.listContexts();
  const authority: 'local' | 'remote' = contexts[0]!.authority.kind;
  void revision; void authority;
});

async function edit(context: ContextReference) {
  try {
    const result = await backend.host.editor.applyEdits(context, {
      documentID: 'd1',
      expectedVersion: 3,
      selectionBefore: { anchor: { line: 1, column: 1 }, active: { line: 1, column: 1 } },
      selectionAfter: { anchor: { line: 1, column: 2 }, active: { line: 1, column: 1 } },
      edits: [{ range: { start: { line: 1, column: 1 }, end: { line: 1, column: 1 } }, text: 'x' }],
    });
    const applied: boolean = result.applied;
    void applied;
  } catch (error) {
    if (error instanceof HostError && error.rpcCode === HOST_ERRORS['plugin.host.versionConflict']) {
      const details = error.details;
      void details;
    }
  }
  // @ts-expect-error An edit needs the version it was computed against.
  await backend.host.editor.applyEdits(context, { documentID: 'd1', edits: [] });
  // @ts-expect-error A credential secret is a string.
  await backend.host.credentials.set('key', 42);
  const view = await backend.host.editor.openView(context, { viewID: 'dev.example.notes.panel', title: 'Notes', key: 'today' });
  const opened: true = view.opened;
  void opened;
  // @ts-expect-error Opening a view names the view.
  await backend.host.editor.openView(context, { title: 'Notes' });
  const generated = await backend.host.ai.generate(context, { prompt: 'Summarize the selection.', system: 'Be brief.' });
  const text: string = generated.text;
  void text;
  // @ts-expect-error A completion needs a prompt.
  await backend.host.ai.generate(context, { system: 'Be brief.' });
}
void edit;

async function relayFailure(context: ContextReference) {
  const failedNumber: -32070 = HOST_ERRORS['plugin.function.failed'];
  const cycleNumber: -32065 = HOST_ERRORS['plugin.function.callCycle'];
  void failedNumber; void cycleNumber;
  try {
    await backend.host.functions.invoke(context, { pluginID: 'dev.example.go', functionID: 'languageImport.settings' });
  } catch (error) {
    if (error instanceof HostError && error.code === 'plugin.function.failed') {
      // The provider's own error code, set by the provider's function.
      const pluginErrorCode: JsonValue | undefined = error.details?.pluginErrorCode;
      void pluginErrorCode;
    }
  }
  // @ts-expect-error Only the codes in the contract are keys of HOST_ERRORS.
  void HOST_ERRORS['plugin.function.unknown'];
}
void relayFailure;

async function nativeTerminal(context: ContextReference) {
  const created = await backend.host.terminal.create(context, {
    executable: 'example-client', arguments: ['--interactive'], environment: { MODE: 'dev', OLD_MODE: null },
  });
  await backend.host.terminal.show(context, { terminalID: created.terminalID });
  const subscription = await backend.host.terminal.onExit(context, created.terminalID, (event, info) => {
    const code: number | null = event.exitCode;
    const reason: 'exited' | 'closed' = event.reason;
    void code; void reason; void info;
  });
  await subscription.dispose();
  await backend.host.terminal.close(context, { terminalID: created.terminalID, retainedContextBytes: 4096 });
  await backend.host.terminal.reopen(context, { terminalID: created.terminalID });
  await backend.host.terminal.dispose(context, { terminalID: created.terminalID });
}
void nativeTerminal;

async function remoteRoots(context: WorkspaceContext) {
  const platform: RemotePlatform | undefined = context.authority.platform;
  const os: string | undefined = platform?.os;
  void os;
  const { folders } = await backend.host.workspace.getHostPaths(context, { rootIDs: [context.folders[0]!.rootID] });
  const hostPath: HostPath = folders[0]!.hostPath;
  const value: string = hostPath.value;
  void value;
  // @ts-expect-error A host path is not a local path string.
  const local: string = hostPath;
  void local;
  // @ts-expect-error Root IDs are strings.
  await backend.host.workspace.getHostPaths(context, { rootIDs: [1] });
  const roots = await backend.host.workspace.processRoots(context);
  for (const root of roots.folders) {
    const cwd: string = 'path' in root ? root.path : root.hostPath.value;
    void cwd;
  }
  const failure: -32078 = HOST_ERRORS['plugin.host.remoteDisconnected'];
  const unavailable: -32079 = HOST_ERRORS['plugin.host.platformUnavailable'];
  void failure; void unavailable;
}

async function fileChanges(context: WorkspaceContext) {
  const resource = { rootID: context.folders[0]!.rootID, path: 'notes/today.md' };
  const created = await backend.host.workspace.create(context, { resource, kind: 'file', text: '# Today' });
  const kind: 'file' | 'directory' | 'symlink' = created.kind;
  void kind;
  await backend.host.workspace.create(context, { resource, kind: 'symlink', linkTarget: '../shared/today.md' });
  // @ts-expect-error A created item is a file, a directory or a symbolic link.
  await backend.host.workspace.create(context, { resource, kind: 'link' });
  // @ts-expect-error A symbolic link names its target.
  await backend.host.workspace.create(context, { resource, kind: 'symlink' });
  // @ts-expect-error Only a file takes text.
  await backend.host.workspace.create(context, { resource, kind: 'directory', text: 'x' });
  await backend.host.workspace.rename(context, { resource, target: { ...resource, path: 'notes/done.md' } });
  await backend.host.workspace.copy(context, { resource, target: { ...resource, path: 'notes/copy.md' } });
  const trashed: null = await backend.host.workspace.trash(context, { resource });
  void trashed;
  const saved = await backend.host.documents.save(context, { documentID: 'd1', expectedVersion: 2 });
  const dirty: boolean = saved.document.isDirty;
  void dirty;
  await backend.host.documents.saveAs(context, { documentID: 'd1', target: resource });
  const closed: null = await backend.host.documents.close(context, { documentID: 'd1' });
  void closed;
  const exists: -32080 = HOST_ERRORS['plugin.host.alreadyExists'];
  const changed: -32081 = HOST_ERRORS['plugin.host.diskChanged'];
  void exists; void changed;
}
void fileChanges;

async function git(context: WorkspaceContext) {
  const { repositories, token } = await backend.host.git.stagedChanges(context, { maximumCharacters: 60000 });
  const [file] = repositories[0].files;
  const diff: string | undefined = file.omitted === 'binary' ? undefined : file.diff;
  // @ts-expect-error A path list is not the plugin's to choose.
  await backend.host.git.stagedChanges(context, { paths: ['a.txt'] });
  const { repositories: [repository] } = await backend.host.git.repositories(context);
  const other: string | undefined = repository.worktrees.find(({ root }) => root !== repository.root)?.branch;
  // @ts-expect-error The method takes the workspace only.
  await backend.host.git.repositories(context, { root: '/work' });
  void other;
  return { message: diff ?? '', token };
}
void git;

async function tools(context: WorkspaceContext) {
  const tool = await backend.host.tools.resolve('interpreter', context.trusted ? context : null);
  const start: { executable: string; environment: Record<string, string>; version?: string } = tool;
  // @ts-expect-error A tool is named by its definition ID.
  await backend.host.tools.resolve();
  return start;
}
void tools;

async function windows(context: WorkspaceContext) {
  const { shown }: { shown: true } = await backend.host.window.showView('dev.example.notes.manager');
  await backend.host.window.showView('dev.example.notes.panel', context);
  // @ts-expect-error A window is named by its declared ID.
  await backend.host.window.showView();
  const { notified }: { notified: number } = await backend.host.views.notify('account.changed', { revision: 2 });
  await backend.host.views.notify('preferences', undefined, context);
  // @ts-expect-error A view notification requires a topic.
  await backend.host.views.notify();
  void notified;
  return shown;
}
void windows;

async function channels() {
  const [peer] = await backend.host.channels.peers('charts.themes');
  const version: number | undefined = peer?.version;
  const title: unknown = peer?.data?.title;
  void version; void title;
  const channel = await backend.host.channels.open('dev.lithe.fixture.chartthemes', 'charts.themes');
  await channel.send('hello');
  // @ts-expect-error A channel carries text.
  await channel.send({ hello: 1 });
  const next: string | null = await channel.receive({ signal: AbortSignal.timeout(1000) });
  void next;
  for await (const text of channel) text.toUpperCase();
  const reason: string | undefined = channel.closed?.code;
  void reason;
  channel.close();
  backend.onChannel(async (opened) => { await opened.send(opened.pluginID); });
  backend.onChannelPeersChanged((point) => { point.toUpperCase(); });
  const ended: -32088 = HOST_ERRORS['plugin.channel.closed'];
  void ended;
}
void channels;
async function runConfigs(context: WorkspaceContext) {
  const { configurationID, created }: { configurationID: string; created: boolean } =
    await backend.host.run.ensureConfiguration(context, {
      type: 'script',
      buildSystemID: '@plugin',
      name: 'sample',
      cwd: '.',
      values: { entry: 'pkg/sample.py', args: ['--fast'], watch: true },
      matchFields: ['entry'],
      select: true,
      start: 'run',
    });
  // @ts-expect-error type is required.
  await backend.host.run.ensureConfiguration(context, {});
  return { configurationID, created };
}
void runConfigs;
void remoteRoots;

async function workspaceServices(context: WorkspaceContext) {
  const lease: Subscription = await backend.host.workspace.retain(context);
  if (await backend.host.supports(HOST_METHODS.workspaceRetain)) {
    await lease.dispose();
  }
  await backend.host.diagnostics.read(context, { operationID: 'op-1', severity: 'error', limit: 20 });
  // @ts-expect-error operationID must be a string.
  await backend.host.diagnostics.read(context, { operationID: 42 });
  await backend.host.diagnostics.checkDocument(context, { path: 'src/a.c' });
  await backend.host.symbols.query(context, { kind: 'references', path: 'src/a.c', line: 1, column: 1 });
  await backend.host.operations.readOutput(context, { operationID: 'id', level: 'error' });
  await backend.host.run.listConfigurations(context);
  await backend.host.build.setOption(context, { instanceID: 'b', optionID: 'x', value: null });
  await backend.host.build.execute(context, { instanceID: 'b', taskID: 't', targetID: 'app' });
  await backend.host.build.execute(context, { instanceID: 'b', modelTaskID: 'm', projectID: 'p' });
  // @ts-expect-error A build execution requires taskID or modelTaskID.
  await backend.host.build.execute(context, { instanceID: 'b' });
  // @ts-expect-error A build execution cannot specify both taskID and modelTaskID.
  await backend.host.build.execute(context, { instanceID: 'b', taskID: 't', modelTaskID: 'm' });
  // @ts-expect-error A model task excludes targetID.
  await backend.host.build.execute(context, { instanceID: 'b', modelTaskID: 'm', targetID: 'app' });
  // @ts-expect-error A cursor continues an unfiltered page.
  await backend.host.operations.readOutput(context, { operationID: 'id', cursor: 'p', tailLines: 1 });
  // @ts-expect-error A definition needs a position.
  await backend.host.symbols.query(context, { kind: 'definition', path: 'src/a.c' });
}
void workspaceServices;
