package lithe

import "encoding/json"

// AI is the host's ai service: one-shot text generation with the AI provider
// the user configured for Lithe's own AI features (plan API-34). Generate
// needs the ai.generate grant; the provider, model, endpoint and credential
// stay with the host.
type AI struct{ host *Host }

// AI returns the ai service of one-shot text generation (plan API-34).
func (h *Host) AI() *AI { return &AI{host: h} }

// Generate answers { text } for { prompt, system? }: the generated text,
// trimmed, with one Markdown fence wrapping the whole answer removed. prompt
// is at most 32000 UTF-8 bytes and must not be blank; system is optional and
// at most 16000 UTF-8 bytes.
func (a *AI) Generate(context WorkspaceContext, params any) (json.RawMessage, error) {
	return a.host.scoped(methodAIGenerate, context, params)
}
