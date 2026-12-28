// Check the agent-session declarations the way an agent plugin uses them.
import {
  attachmentLink,
  createBackend,
  HOST_METHODS,
  textWithLinks,
  type AgentAttachment,
  type AgentComposerItem,
  type AgentReference,
  type AgentSession,
  type AgentSessionHandle,
  type AgentSessionStart,
  type AgentUsageResult,
} from '@lithe/plugin-sdk';

const backend = createBackend();
const usageMethod: string = HOST_METHODS.agentsUsage;
void usageMethod;

backend.onAgentSessions((start: AgentSessionStart, session: AgentSessionHandle): AgentSession => {
  const resume: string | null = start.resume;
  void resume;
  const toolCommands: boolean = start.toolCommands;
  void toolCommands;
  const composerItems: boolean = start.composerItems;
  if (composerItems) {
    const items: AgentComposerItem[] = [{
      kind: 'skill', id: 'example', name: 'example', description: 'Example skill',
      argumentHint: 'topic', source: 'project',
    }];
    void session.reportComposerItems(items);
  }
  return {
    async output(lines: string[]) {
      for (const line of lines) {
        await session.report([{ kind: 'message', turn: 1, role: 'assistant', messageID: 'm1', text: line, delta: true }]);
      }
    },
    async prompt(turn: number, text: string) {
      await session.write([JSON.stringify({ type: 'user', turn, text })]);
    },
    async promptAttachments(turn: number, text: string, attachments: AgentAttachment[]) {
      const images = attachments.flatMap((attachment) =>
        attachment.type === 'image' ? [{ path: attachment.path, mimeType: attachment.mimeType }] : [],
      );
      const files = attachments.filter((attachment) => attachment.type === 'file');
      const link: string = files.length > 0 ? attachmentLink(files[0]) : '';
      void link;
      await session.write([JSON.stringify({ type: 'user', turn, text: textWithLinks(text, files), images })]);
    },
    async promptReferences(turn: number, text: string, attachments: AgentAttachment[], references: AgentReference[]) {
      await session.write([JSON.stringify({ turn, text, attachments, references })]);
    },
    async steerReferences(turn: number, input: string, text: string, attachments: AgentAttachment[], references: AgentReference[]) {
      await session.write([JSON.stringify({ turn, input, text, attachments, references })]);
    },
    async decidePermission(turn: number, permission: string, option: string) {
      await session.write([JSON.stringify({ turn, permission, option })]);
    },
    exited(exitCode: number | null) {
      void exitCode;
    },
  };
});

backend.function('usage.today', async (_params, context) => {
  const usage: AgentUsageResult = await context.host.agents.usage({ groupBy: 'day', utcOffsetSeconds: 28800 });
  return { summaries: usage.summaries.length };
});

void backend.host.agents.usage({ groupBy: 'hour', hourAnchorMs: 1 });
// @ts-expect-error session is a host-only grouping.
void backend.host.agents.usage({ groupBy: 'session' });
// @ts-expect-error a handler answers prompts.
backend.onAgentSessions(() => ({ output() {}, decidePermission() {} }));
// @ts-expect-error only command, skill and mcp references are supported.
const fileReference: AgentReference = { kind: 'file', id: 'example', name: 'example' };
void fileReference;
