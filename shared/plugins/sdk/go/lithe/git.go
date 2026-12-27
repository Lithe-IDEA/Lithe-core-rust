package lithe

import "encoding/json"

// What the user's next commit contains, and the repository it goes into (plan API-42).
//
// Contract: contract/v1/README.md, "Staged changes and commit actions" and
// "Repositories and worktrees".

const (
	methodGitStagedChanges = "lithe/host/git/stagedChanges"
	methodGitRepositories  = "lithe/host/git/repositories"
)

// Git reads the host's built-in Git (plan API-42).
func (h *Host) Git() *Git { return &Git{host: h} }

// Git is the read-only Git service.
type Git struct{ host *Host }

// StagedChanges is what the commit panel would commit now.
type StagedChanges struct {
	Repositories []StagedRepository `json:"repositories"`
	// Token stands for this state. Return it with a commit message, so the
	// host does not put the message on other changes.
	Token string `json:"token"`
}

// StagedRepository is one repository of the commit.
type StagedRepository struct {
	// Root is the absolute path of the checkout.
	Root string `json:"root"`
	// Branch is "" when no branch is checked out.
	Branch string       `json:"branch"`
	Files  []StagedFile `json:"files"`
}

// StagedFile is one file of the commit.
type StagedFile struct {
	// Path is relative to the repository.
	Path string `json:"path"`
	// OriginalPath is the source of a rename or copy, otherwise "".
	OriginalPath string `json:"originalPath"`
	// ChangeKind is added, modified, deleted, renamed or copied.
	ChangeKind string `json:"changeKind"`
	// Diff is Git's patch of the file, cut to its share of the characters.
	Diff string `json:"diff"`
	// OriginalCharacters is the length of the whole patch.
	OriginalCharacters int `json:"originalCharacters"`
	// Truncated says that Diff is only the start of the patch.
	Truncated bool `json:"truncated"`
	// Omitted says why there is no Diff: "binary", or "sensitive" for a file
	// that may hold credentials.
	Omitted string `json:"omitted"`
}

// StagedChanges answers what the next commit in the workspace of context
// contains. maximumCharacters bounds the diffs together, 1000 to 120000; 0
// leaves it to the host. Permission git.staged.read.
func (g *Git) StagedChanges(context WorkspaceContext, maximumCharacters int) (*StagedChanges, error) {
	params := map[string]any{}
	if maximumCharacters != 0 {
		params["maximumCharacters"] = maximumCharacters
	}
	result, err := g.host.scoped(methodGitStagedChanges, context, params)
	if err != nil {
		return nil, err
	}
	var changes StagedChanges
	if json.Unmarshal(result, &changes) != nil || changes.Token == "" {
		return nil, newSdkError("sdk.host.invalidResult", methodGitStagedChanges+" answered without the staged changes.")
	}
	return &changes, nil
}

// GitRepository is one repository of a workspace.
type GitRepository struct {
	// Root is the absolute path of the checkout the workspace is in, which may
	// lie above the workspace.
	Root string `json:"root"`
	// Branch is "" while HEAD is detached.
	Branch string `json:"branch"`
	// Worktrees are all checkouts of the repository, the main one first and this
	// one among them.
	Worktrees []GitWorktree `json:"worktrees"`
}

// GitWorktree is one checkout registered with a repository. Its directory may be
// gone.
type GitWorktree struct {
	// Root is the absolute path of the checkout.
	Root string `json:"root"`
	// Branch is "" while HEAD is detached.
	Branch string `json:"branch"`
}

// Repositories answers the repositories the workspace of context is in, with
// their branch and worktrees as Git has them now; none outside a repository.
// Permission git.repositories.read.
func (g *Git) Repositories(context WorkspaceContext) ([]GitRepository, error) {
	result, err := g.host.scoped(methodGitRepositories, context, map[string]any{})
	if err != nil {
		return nil, err
	}
	var answer struct {
		Repositories []GitRepository `json:"repositories"`
	}
	if json.Unmarshal(result, &answer) != nil || answer.Repositories == nil {
		return nil, newSdkError("sdk.host.invalidResult", methodGitRepositories+" answered without the repositories.")
	}
	return answer.Repositories, nil
}
