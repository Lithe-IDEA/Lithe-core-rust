# AI global provider list and four-protocol probes

Version: 1. Behavioral fixtures: `rust/fixtures/ai/provider-probes-v1.json` and
`rust/fixtures/agents/ai-providers-v1.json`.

Lithe keeps one global list of custom model providers (`aiProviders.*`, in
`lithe-agent-runtime`) shared by every agent, and plans/decodes provider checks
across all four base wire protocols (`ai.providerProbe.*` and
`ai.providerModels.families`, in `lithe-ai`).

Credentials never cross into Core for either family:

- `aiProviders.*` stores `ai-providers.json` owner-only in the agent library
  directory (`agentLibrary.configure`), with each account represented by an ID
  and optional label/protocol. The host keeps each secret under
  `(providerId, accountId)` in its own credential storage.
- `ai.providerProbe.*` plans credential-free HTTP requests and decodes HTTP
  responses into closed categories, short error tokens and model metadata. The
  host attaches the secret header, sends HTTP without following redirects or
  cookies, enforces the response byte cap and timeout, and never passes raw
  keys to Core.

## Provider checks (`lithe-ai`)

Wire protocols are the four base protocols of `lithe-ai`:
`responses`, `chatCompletions`, `anthropicMessages`, and
`geminiGenerateContent`.

### `ai.providerProbe.plan`

Request:
`{ protocol, baseUrl, probe: "listModels" | "testModel", model?, pageToken?, allowsInsecureHttp?, chatTokenLimitField? }`.

- Validates `baseUrl` with the shared `provider_request` rules (HTTPS unless
  `allowsInsecureHttp: true`, host required, no userinfo, query or fragment)
  and strips any pasted protocol suffix (`/chat/completions`, `/responses`,
  `/messages`, `/models`, `/models/<id>:generateContent`).
- `listModels`: `GET` with 20 s timeout and 8 MiB response cap. Anthropic
  adds `anthropic-version: 2023-06-01` and `?limit=1000` (with optional
  `after_id`); Gemini adds `?pageSize=1000` (with optional `pageToken`).
  `pageToken` is refused for `responses` and `chatCompletions`.
- `testModel`: `POST` with 20 s timeout and 64 KiB response cap, sending the
  smallest completion request (`16` output tokens) for `model`.
- `chatTokenLimitField` is `max_tokens` (default) or `max_completion_tokens`:
  the output-limit field the host's Chat Completions server reads, encoded as in
  [AI generation requests](ai-generation-requests.md). It only affects the body
  of a `chatCompletions` `testModel`; the other protocols carry their own limit.
- Result:
  `{ protocol, method, url, headers, credential: { header, scheme }, body?, maximumResponseBytes, timeoutMilliseconds }`.
- Error codes (`invalid_request`): `AI_PROVIDER_PROBE_INVALID_REQUEST`,
  `AI_PROVIDER_PROBE_UNKNOWN_PROTOCOL`, `AI_PROVIDER_PROBE_INVALID_ENDPOINT`,
  `AI_PROVIDER_PROBE_INSECURE_ENDPOINT`, `AI_PROVIDER_PROBE_INVALID_MODEL`.

### `ai.providerProbe.detect`

Request: `{ baseUrl, endpoints?: [{ protocol, baseUrl }], model?, allowsInsecureHttp?, chatTokenLimitField? }`.

- Plans one candidate per protocol in preference order (`responses`,
  `chatCompletions`, `anthropicMessages`, `geminiGenerateContent`), using a
  protocol's entry from `endpoints` when present and `baseUrl` otherwise.
- With a nonblank `model`, every protocol plans `testModel` (which distinguishes
  `responses` from `chatCompletions`). Without `model`, `chatCompletions`,
  `anthropicMessages` and `geminiGenerateContent` plan `listModels`, and
  `responses` is returned in `needsModel`.
- Each candidate matches `ai.providerProbe.plan` plus its normalized `baseUrl`
  (pasted protocol path stripped, trailing `/` trimmed) so the host can display
  and adopt it directly. `chatTokenLimitField` reaches the `chatCompletions`
  candidate as it reaches `ai.providerProbe.plan`.
- Result: `{ candidates, needsModel }`.

### `ai.providerProbe.decode`

Request: `{ protocol, probe, failure?, status?, body?, durationMs? }`.

- Either `failure` (a host transport failure: `responseTooLarge`, `timeout`,
  `dnsFailed`, `connectFailed`, `tlsFailed`, `noKey`, `redirected`) or an HTTP
  `status` in `100..600` is required.
- Non-`2xx` statuses map to `redirected` (3xx), `unauthorized` (401/403),
  `notFound` (404), `rateLimited` (429), `requestRejected` (other 4xx) or
  `serverError` (5xx), keeping only a short safe server error token
  (`error.code`, `error.type` or `error.status`) and never free-text messages.
- `2xx` responses must match the protocol's shape (`data[]` / `models[]` for
  `listModels`, `output[]` / `choices[]` / `content[]` / `candidates[]` for
  `testModel`); otherwise the category is `invalidResponse`. An Anthropic list
  also needs Anthropic's own evidence, the boolean `has_more` beside `data[]`
  and, for nonempty pages, at least one entry with `type: "model"` (other entries are skipped): a compatible gateway answers the same request
  with an OpenAI list, which carries neither, and a shared list shape alone is
  not a protocol detection.
- Result: `{ result: { category, status?, code?, durationMs }, models?, nextPageToken? }`.

### `ai.providerProbe.iconCandidates`

Request: `{ baseUrl, allowsInsecureHttp? }`.

- Returns `{ urls, maximumResponseBytes: 262144, timeoutMilliseconds: 10000 }`.
- Orders candidate URLs (`/apple-touch-icon.png`, `/favicon.ico`) with the
  registrable site host before the API host (for example `example.com` before
  `api.example.com`), keeping ports only on the original host and skipping the
  site derivation for IP addresses or two-label hosts.

### `ai.providerModels.families`

Request: `{ models: string[] }` (at most 4096 valid model IDs).

- Groups model IDs by word-token family (preserving vendor prefixes such as
  `openai/`) in first-seen family order, sorting each family's models newest
  first by numeric version then date (`latest` highest, undated lowest).
- Result: `{ families: [{ family, models }] }`.

## Global provider list (`lithe-agent-runtime`)

All `aiProviders.*` commands require `agentLibrary.configure` first. Every
mutating command (`save`, `remove`, `reorder`, `setIcon`) requires a user
request (`origin.source == "user"`), otherwise failing with
`permission_denied` (`aiProviders.userActionRequired`).

The list is stored in `<libraryDirectory>/ai-providers.json` (version `0`,
owner-only) and custom icon images in `<libraryDirectory>/ai-provider-icons/`.

### Provider shape

```json
{
  "id": "my-relay",
  "name": "My Relay",
  "baseUrl": "https://api.example.com/v1",
  "protocol": "responses",
  "enabled": true,
  "endpoints": [{ "protocol": "anthropicMessages", "baseUrl": "https://api.example.com" }],
  "accounts": [{ "id": "primary", "label": "Work", "protocol": "responses" }],
  "activeAccount": "primary",
  "icon": { "kind": "builtin", "name": "sparkles" },
  "iconPath": "/abs/path/to/ai-provider-icons/my-relay-d50fa20968cd71f8.png",
  "skipTlsVerify": false,
  "fetchModels": true,
  "trialModel": "gpt-5",
  "models": [
    { "id": "gpt-5", "name": "GPT-5", "contextWindow": 200000, "protocol": "responses", "selected": true }
  ]
}
```

Validation rules:
- At most 256 providers; file at most 8 MiB.
- `id` and `accounts[].id`: 1–128 ASCII `[A-Za-z0-9._-]`; unique across
  providers / accounts.
- `baseUrl` and `endpoints[].baseUrl`: `http` or `https` URL with host, no
  userinfo, query, fragment, whitespace or control characters (≤ 2048 bytes),
  spelling out the URL syntax `ai.providerProbe.plan` parses, so an address the
  probe refuses as invalid (`https://relay.example.com:844x/v1`) cannot be
  saved. Version 0 files retain the original address checks on read so users can correct or remove legacy addresses. Whether plain HTTP may carry a request stays the probe request's
  decision (`allowsInsecureHttp`).
- `protocol`, `endpoints[].protocol`, `accounts[].protocol`, `models[].protocol`:
  one of the four wire protocols. `endpoints` holds at most 3 additional
  protocols, none duplicating `protocol` or each other.
- `activeAccount` is required and must name an account when `accounts` is
  non-empty, and must be omitted when `accounts` is empty.
- `icon`: `{ "kind": "builtin", "name": <id> }` or `{ "kind": "file", "format": "png" | "jpeg" | "ico" | "webp" | "gif" }`.
  Only `aiProviders.setIcon` writes an icon file; `aiProviders.save` preserves
  an existing file icon or removes it when switched to builtin/none, and ignores
  a file icon on a newly added provider.
- `iconPath` is derived, not stored: `aiProviders.list` returns it for a file
  icon, and `aiProviders.save` accepts a listed row as it came, dropping the
  path without reading it. Every other field a provider does not store is
  refused (`aiProviders.invalidPayload`).
- `models`: at most 4096 unique model IDs, each 1–128 characters with no
  whitespace or control character: a model of the list is written into an
  agent's configuration, whose model IDs follow the name rule, so every
  model the list saves is one `agentProviders.*` can select, write and read
  back; optional `contextWindow` in `1..=1_000_000_000`. Version 0 files
  may still contain model and trial IDs up to 256 bytes without whitespace
  or controls. Reading and removing those records works; a new save or
  activation must meet the current limit.

Icon files are named `<readable ID prefix>-<digest of the ID>.<extension>` in
`ai-provider-icons/`, all lowercase ASCII. The digest keeps two IDs that differ
only in case apart, so a case-insensitive volume never folds them into one
file. Existing file records fall back to a regular `<id>.<extension>` image when the digest path is missing. Replacing or renaming writes the digest path.

### Commands

- `aiProviders.list`: `{}` → `{ providers }` (each provider with `iconPath`
  when `icon.kind == "file"`).
- `aiProviders.save`: `{ provider, previousId? }` → `{ providers }`. Updates in
  place (moving the icon file when renamed) or appends; refuses duplicate IDs
  (`entry_exists`, `aiProviders.duplicateId`) and unknown `previousId`
  (`entry_not_found`, `aiProviders.unknownProvider`). A listed row goes back in
  whole, `iconPath` included.
- `aiProviders.remove`: `{ id }` → `{ providers }`. Removes the provider and
  its icon files. The host deletes any stored keys for its accounts.
- `aiProviders.reorder`: `{ ids }` → `{ providers }`. `ids` must name every
  provider in the list exactly once (`invalid_request`,
  `aiProviders.invalidOrder`).
- `aiProviders.setIcon`: `{ id, data? }` → `{ providers }`. `data` is standard
  base64 of a PNG, JPEG, ICO, WebP or GIF image (≤ 256 KiB; SVG is refused);
  omitting `data` removes the icon (`invalid_request`,
  `aiProviders.invalidIcon`).

Same-format replacements atomically publish the new image without rewriting
unchanged list metadata. For renames and format changes, Core publishes the new
image first, retains the original until the list commits, and removes the new
copy if the list write fails. Clearing an icon commits the list before deletion.
