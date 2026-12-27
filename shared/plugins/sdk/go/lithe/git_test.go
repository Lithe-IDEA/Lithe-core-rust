package lithe_test

import (
	"reflect"
	"testing"

	"github.com/Lithe-IDEA/Lithe-core-rust/shared/plugins/sdk/go/lithe"
)

func TestStagedChangesListTheNextCommit(t *testing.T) {
	backend := lithe.NewBackend("test-backend")
	git := backend.Handle().Host().Git()
	s := startSession(t, backend, []any{0})

	asking := background(func() (*lithe.StagedChanges, error) { return git.StagedChanges(testContext(), 60000) })
	request := s.take("lithe/host/git/stagedChanges")
	eq(t, request["params"], `{"context": {"contextID": "w1", "generation": 2}, "maximumCharacters": 60000}`)
	s.reply(request, map[string]any{
		"token": "token-1",
		"repositories": []any{map[string]any{"root": "/work/orders", "branch": "main", "files": []any{
			map[string]any{"path": ".env", "changeKind": "added", "omitted": "sensitive"},
			map[string]any{"path": "b.txt", "originalPath": "a.txt", "changeKind": "renamed", "diff": "@@", "originalCharacters": 40, "truncated": true},
		}}},
	})
	answer := done(t, asking)
	must(t, answer.err)
	want := &lithe.StagedChanges{Token: "token-1", Repositories: []lithe.StagedRepository{{
		Root: "/work/orders", Branch: "main", Files: []lithe.StagedFile{
			{Path: ".env", ChangeKind: "added", Omitted: "sensitive"},
			{Path: "b.txt", OriginalPath: "a.txt", ChangeKind: "renamed", Diff: "@@", OriginalCharacters: 40, Truncated: true},
		},
	}}}
	if !reflect.DeepEqual(answer.value, want) {
		t.Fatalf("staged %+v, want %+v", answer.value, want)
	}

	// Without a bound the host picks one; an answer without a token is none.
	asking = background(func() (*lithe.StagedChanges, error) { return git.StagedChanges(testContext(), 0) })
	request = s.take("lithe/host/git/stagedChanges")
	eq(t, request["params"], `{"context": {"contextID": "w1", "generation": 2}}`)
	s.reply(request, map[string]any{})
	if answer = done(t, asking); code(answer.err) != "sdk.host.invalidResult" {
		t.Fatalf("an answer without a token: %v", answer.err)
	}
}

func TestRepositoriesListTheirBranchAndWorktrees(t *testing.T) {
	backend := lithe.NewBackend("test-backend")
	git := backend.Handle().Host().Git()
	s := startSession(t, backend, []any{0})
	ask := func(answer map[string]any) ([]lithe.GitRepository, error) {
		asking := background(func() ([]lithe.GitRepository, error) { return git.Repositories(testContext()) })
		request := s.take("lithe/host/git/repositories")
		eq(t, request["params"], `{"context": {"contextID": "w1", "generation": 2}}`)
		s.reply(request, answer)
		found := done(t, asking)
		return found.value, found.err
	}

	found, err := ask(map[string]any{"repositories": []any{map[string]any{
		"root": "/work/orders", "branch": "main", "worktrees": []any{
			map[string]any{"root": "/work/orders", "branch": "main"},
			map[string]any{"root": "/work/orders-bisect"},
		},
	}}})
	must(t, err)
	want := []lithe.GitRepository{{Root: "/work/orders", Branch: "main", Worktrees: []lithe.GitWorktree{
		{Root: "/work/orders", Branch: "main"}, {Root: "/work/orders-bisect"},
	}}}
	if !reflect.DeepEqual(found, want) {
		t.Fatalf("repositories %+v, want %+v", found, want)
	}

	if found, err = ask(map[string]any{"repositories": []any{}}); err != nil || len(found) != 0 {
		t.Fatalf("outside a repository: %+v, %v", found, err)
	}
	if _, err = ask(map[string]any{}); code(err) != "sdk.host.invalidResult" {
		t.Fatalf("an answer without repositories: %v", err)
	}
}
