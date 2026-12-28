# GitHub Integration Contract

Lithe connects a GitHub identity directly; it does not require or create a
Lithe account. macOS currently implements the platform adapters. A future
Windows implementation consumes the same Rust Core JSON commands.

## Ownership

- Rust Core parses GitHub remotes, validates operation inputs, builds trusted
  request plans, normalizes responses, orders lists, and translates errors.
- Platform adapters execute HTTPS, open the verification page, and store the
  OAuth token in the operating system credential store.
- The service coordinates authorization and pull-request workflows.
- The application feature model owns UI state. Views never receive an OAuth
  token or call GitHub directly.

Rust Core never performs GitHub network I/O. A request plan selects only `api`
(`https://api.github.com`) or `web` (`https://github.com`); platform adapters
must not accept an arbitrary host from application input.

## Authorization

The preferred flow is GitHub OAuth Device Flow:

1. `deviceCode` creates a device authorization request using the configured
   public OAuth client ID and the `repo read:user` scope needed by the supported
   pull-request mutations.
2. The UI displays `userCode` and opens `verificationURI`.
3. `github.deviceAuthorizationTransition` decides when to poll based on elapsed
   monotonic time and the normalized response. `slowDown` increases the
   interval by five seconds; `pending`, `expired`, and `denied` are explicit.
   Waits stop at the local deadline, and the platform checks the deadline again
   after waking before making another network request. An authorization already
   accepted by the server remains authoritative if the response arrives late.
4. The platform stores an authorized token in Keychain or Credential Manager.
5. `currentUser` validates the token before connected state is published.

An OAuth client secret, personal access token, and GitHub password are never
requested from the user. Tokens are never placed in Rust requests, logs,
fixtures, user defaults, or error details.

The macOS product reads `LitheGitHubOAuthClientID` from `macos/Resources/Info.plist`.
The checked-in public client ID identifies Lithe's product-owned GitHub OAuth
App for every installation. It is not a credential or secret. Development runs
may override it with `LITHE_GITHUB_CLIENT_ID`; an empty configuration leaves
GitHub sign-in unavailable rather than asking the user for a personal token.

## Rust Commands

- `github.parseRemote` accepts `{ "remoteUrl": string }` and supports canonical
  GitHub HTTPS and SSH remotes. It returns `{ "owner", "name" }`.
- `github.requestPlan` accepts an `operation` and typed operation fields. It
  returns `host`, uppercase `method`, absolute `path`, ordered `query`, optional
  JSON `body`, and `requiresAuthentication`.
- `github.normalizeResponse` accepts `operation`, HTTP `status`, raw UTF-8
  JSON `body`, and, for `listReleases`, the optional `tagPrefix` the request was
  planned with. It returns a normalized value or the standard Core error.
- `github.deviceAuthorizationTransition` accepts `event`, `expiresIn`,
  `interval`, `elapsedMilliseconds`, and optional `suggestedInterval`. It
  returns `action`, `intervalSeconds`, and `waitMilliseconds`; it accepts no
  device code, access token, or other credential. Events and responses are
  specified by `rust/fixtures/github/device-authorization-transition-v1.json`.
  Expiration is bounded to one day and intervals are bounded to that maximum
  lifetime. The maximum cannot cause early polling: by the time it elapses,
  the authorization has expired. This preserves the mandatory cumulative
  `slow_down` delay even after the previous 60-second limit. See
  [RFC 8628 §3.5](https://datatracker.ietf.org/doc/html/rfc8628#section-3.5)
  and [GitHub's device-flow documentation](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps#device-flow).
- `github.pullRequestCheckoutPlan` accepts a pull-request `number`, `headRef`,
  and a `branchExists` fact. It returns the proposed branch, an explicit
  conflict, and ordered actions; see `rust/fixtures/github/pr-checkout-plan-v1.json`.
- `git.pullRequestCheckoutPreview` inspects the repository and returns that
  plan with its current HEAD, symbolic branch, and a process-salted fingerprint
  of the effective origin URL; the URL and its possible credentials are not
  returned. A caller displaying a GitHub repository also provides
  `expectedRepository` so Core verifies that the configured origin still names
  that repository. A conflicting local ref returns `git_branch_exists` before
  prompting. The client presents the
  actions and branch to the user. `git.pullRequestCheckout` rechecks the
  reviewed HEAD, branch, repository and origin fingerprint, plus target-ref conflicts, under the Git write
  lease. It fetches from origin, rechecks after network I/O, and creates the
  local branch without resetting an existing ref. A conflict or changed checkout
  requires a new review, reported as `git_branch_exists` or
  `git_checkout_changed` respectively. Errors after a subprocess may be carried
  in the Git result's `operationError` rather than the outer envelope. External
  Git can still operate outside Lithe's lease.

Supported operations are `deviceCode`, `deviceToken`, `currentUser`,
`listBranches`, `compareBranches`, `listPullRequests`, `getPullRequest`, `createPullRequest`, `updatePullRequest`,
`listPullRequestFiles`, `listPullRequestComments`,
`createPullRequestComment`, `createPullRequestReview`, `mergePullRequest`,
`updatePullRequestMetadata`, `listReviewComments`, `listCheckRuns`,
`getCombinedStatus`, `latestCommit`, `listReleases`, `listRepositoryInbox`,
`pullRequestReviewHistory`, `getIssue`, `listIssueComments`, and `createIssueComment`.

Issue operations use authenticated REST on `api`, with `repository` and a
positive `pullNumber` (the issue number). The base path is
`/repos/{owner}/{name}/issues/{number}`.

- `getIssue` uses GET on the base path. A `pull_request` key identifies a PR
  and rejects the response. Output is `{number,title,state,body,url,author:
  {login},createdAt,updatedAt,commentsCount}`; a null body becomes `""`.
- `listIssueComments` uses GET on `/comments` relative to that path. Optional
  `page` (positive, default 1) and `perPage` (1–100, default 30) map to
  `page` and `per_page`. Each page has the same array shape and ascending ID
  order as `listPullRequestComments`.
- `createIssueComment` posts a required nonblank `body` as JSON `{body}` to
  the same comments path and returns the same object as `createPullRequestComment`.

See `rust/fixtures/github/issue-v1.json` for offline examples.

`listRepositoryInbox` and `pullRequestReviewHistory` plan authenticated `POST /graphql`
on `api` with a fixed query and validated `owner` and `name` variables from
`repository`. History additionally requires `pullNumber` (1 through 2147483647)
as `number`. GraphQL errors reject even HTTP 200 partial results.

- `listRepositoryInbox` returns a flat array (empty: `[]`) of the most recently
  updated open PRs and issues (up to 100 each), newest first. Common fields are
  `{kind: "pullRequest" | "issue", number, title, url, author, updatedAt}`;
  author is a user object or null. Each entry also carries `viewer` (signed-in
  login), `assignees` (first 10 logins), `labels` (first 20 names), and
  `requestedReviewers` (individual user logins among the first 100 PR review
  requests, excluding teams; `[]` for issues). Lists are string arrays, empty
  when unmatched. Truncating labels or assignees sets `partial` on that item
  without changing review status. Issues add `assignedToViewer`; PRs add
  `isDraft`, `headRef`, `baseRef` and the review summary below.
- `pullRequestReviewHistory` returns the review summary plus `viewer` (login)
  and `reviews: [{id, state, submittedAt, commitSha, body, url}]`, oldest first,
  limited to the viewer's submitted reviews among the last 100 PR reviews.
  `baseSha` and `threads` include the base revision and up to 60 review threads
  (`id`, `path`, `line`, `isResolved`, `isOutdated`, `comments.nodes` with up to
  15 records containing `author.login`, `body`, `url`). `partial` flags bounded
  results for history and affected inbox entries; an incomplete repository page
  marks all returned entries as partial.
- Summary: `{headSha, reviewStatus, reviewRequested, lastReviewSha, lastReviewState,
  lastReviewedAt, updatedSinceReview}`. Match viewer logins case-insensitively;
  ignore pending reviews, other users and team requests. A direct request among
  the first 100 requests yields `reviewRequested` without prior review or
  `reReviewRequested` with one, even on the same SHA. Drafts report `draft`.
  Without a request, changed commits report `updatedSinceReview`, an outstanding
  change request on the same commit reports `waitingForAuthor`, and other
  reviews report `reviewed` (not approval or merge eligibility). A subsequent
  comment does not withdraw a decision. Missing or incomplete evidence can
  report `unknown`; `none` means no personal review or request was found.
  Missing last-review fields are null. The change flag is independent of requests.

`latestCommit` and `listReleases` read public data, so their plans set
`requiresAuthentication: false` and work without a signed-in account.
`latestCommit` (`GET /repos/{owner}/{name}/commits?sha={ref}&per_page=1`) needs
`ref` (`HEAD`, a branch or tag name, or a `refs/...` name; whitespace, `..`, a
leading `-` and the revision operators `~ ^ : ? * [ \` are refused) and returns
`{ sha }`, the ref's newest commit as a full lowercase SHA-1 or SHA-256 name.
Hosts use it to pin a marketplace index to a commit, because raw file URLs of a
branch are cached for minutes (see `plugins.marketplace.resolveSource`).
`listReleases` (`GET /repos/{owner}/{name}/releases`, first page of 20) returns
`[{ tagName, version, name, body, publishedAt, prerelease, url }]` newest
publication first, ties ordered by tag; drafts are dropped, an empty title is
`null` and missing notes are `""`. `version` is the `MAJOR.MINOR.PATCH` the tag
ends with, or `null`: the major number takes every digit before it and a
prefix ending in `.` has no split, so `v1.2.0`, `codex-v1.2.0` and `1.2.0` all
read `1.2.0` while `x1.2.3.4` and `v1.2.0-beta.1` read `null`. Hosts compare it
with an installed plugin version.

A repository that publishes several plugins tags each plugin's releases with
its own prefix (`codex-v0.1.0`, `claude-code-v0.1.0`). Pass the plugin's prefix
as `tagPrefix` (the marketplace entry's `releaseTagPrefix`) to both
`github.requestPlan` and `github.normalizeResponse`: the plan reads one page of
100, and normalization keeps only tags that split into exactly that prefix and
a version, newest first, at most 20. The empty prefix keeps bare
`MAJOR.MINOR.PATCH` tags; an absent `tagPrefix` keeps every release. A prefix
ending in a digit or `.`, or containing whitespace or a control character, can
never match and is refused with `invalid_request` (details `tagPrefix`).

`listReviewComments` (`GET /repos/{owner}/{name}/pulls/{number}/comments`, first
page of 100) needs `pullNumber` and returns a flat array of
`{ id, path, line, side, body, author, inReplyTo, createdAt, url }` sorted by `id`.
`line` is null for an outdated anchor, `side` is `LEFT` or `RIGHT`, and `inReplyTo`
is the parent comment ID for replies (null for thread roots). Threads are built by
the host from `inReplyTo`.

`listCheckRuns` (`GET .../commits/{sha}/check-runs`) and `getCombinedStatus`
(`GET .../commits/{sha}/status`) need `commit`, a hexadecimal SHA of at least four
characters: the pull request's head commit, which normalized pull requests carry as
optional `headSha` (GitHub's `head.sha`, omitted when GitHub does not report it). Both
return a flat array of `{ name, status, conclusion, detailsUrl }`
sorted by `name`, so one list can show check runs and legacy statuses together.
A pending legacy status becomes `status: "in_progress"` with `conclusion: null`;
any other legacy state becomes `status: "completed"` with that state as
`conclusion`. Only the first page of 100 check runs is requested.

PR lists are sorted by descending number. Labels, assignees, comments, and
files are deterministically ordered as demonstrated by
`rust/fixtures/github/pull-request-v1.json`.
Branch lists are sorted by branch name and duplicate names are removed before
they cross the Rust boundary. The first page is capped at 100 branches, which
matches the current creation workflow's bounded picker.
Branch comparisons preserve GitHub's commit order and sort changed files by
repository-relative path. Branch names are percent-encoded by Rust Core before
they enter the trusted compare request path.

## Product Scope

The first macOS surface supports connect/disconnect, repository resolution
from `origin`, PR list/detail/create/update, files, conversation comments,
comment creation, review submission, merge/squash/rebase, close/reopen,
labels/assignees, and argument-based checkout of the PR head branch.
Pull-request creation can send the normalized comparison's textual patches and
commit messages to the user's configured AI provider to draft an editable title
and Markdown description. Sensitive-file filtering and the configured diff
character limit are shared with commit-message generation. AI output never
creates or submits a pull request without the user's explicit action.
When the opened workspace has a detached HEAD or commits not present on its
upstream, creation is blocked until the user explicitly publishes the branch.
Rust Core suggests a branch name and likely base branch, validates the name,
and performs the branch creation/push mutation; the platform UI reports that
uncommitted working-tree changes are retained locally and are not part of the
pull request. A failed push retains the new local branch for a safe retry.
Line-level review threads, merge queues, and auto-merge are outside this
contract version.
