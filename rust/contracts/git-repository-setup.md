# Git repository setup

`git.repositorySetup` and `git.initialize` accept `{root, scope?: "local" | "global", includeSigningKeys?: boolean}`.
`root` is an existing workspace directory. Initialization rejects directories already
inside a working tree or bare repository; it neither stages files nor creates a
commit. Git's configured initial branch is respected.

The response distinguishes `isRepository`, `hasCommits`, and nullable `branch` from
history filtering. It also returns `scope`, nullable `targetFile`, nullable
`configured*` entries (direct entries in the selected scope excluding includes, with
`configuredGpgSign` normalized as a Git boolean when valid), `effective*` values
(normal Git config inheritance, including includes), and `effective*Origin`
(`{scope, file?}` reported by Git) across:
- `user.name` (`Name` / `EffectiveNameOrigin`)
- `user.email` (`Email` / `EffectiveEmailOrigin`)
- `commit.gpgsign` (`GpgSign` / `EffectiveGpgSignOrigin`, normalized `"true"` / `"false"`)
- `gpg.format` (`GpgFormat` / `EffectiveGpgFormatOrigin`, lowercase `"openpgp"` / `"ssh"` / `"x509"`)
- `user.signingkey` (`SigningKey` / `EffectiveSigningKeyOrigin`)

When `includeSigningKeys` is true (on local, trusted workspaces), Core also populates
`availableSigningKeys: Array<{format, keyId, label}>` by running read-only GPG metadata
listing (`--batch --no-tty --list-secret-keys --keyid-format=long --with-colons`, using
only user-global `gpg.program` and never repository-local config) and scanning public
`*.pub` headers under `~/.ssh`. Remote or untrusted workspaces (`git_untrusted_workspace`)
never probe local keys or start `git`. No private key material or credentials are queried.

`git.configureIdentity` accepts `{root, scope, key, value, expected?: {value}, includeSigningKeys?: boolean}`
where `key` is `"name" | "email" | "gpgSign" | "gpgFormat" | "signingKey"`.
Each action writes one field atomically through Git's config lock (and the repository or
global configuration write lease when in a repository). `value: null` explicitly removes that scope's override;
an empty string is invalid. When `expected` is provided, Core checks the current direct
entry in `scope` (normalized with Git boolean parsing for `gpgSign`) under the setup lock
and fails with `git_identity_changed` without writing if it changed externally.

Validation rules:
- `name` and `email`: non-empty UTF-8 up to 1024 bytes, no control characters or `<` / `>`.
- `gpgSign`: `"true"` or `"false"` (case-insensitive).
- `gpgFormat`: `"openpgp"`, `"ssh"`, or `"x509"` (case-insensitive).
- `signingKey`: non-empty up to 2048 bytes, no control characters, rejects text containing `"PRIVATE KEY"`.

Arbitrary config keys, system config writes, credentials, remote configuration, and a
default-branch editor remain outside this contract. Local writes require a repository.
Global writes are explicitly selected in Settings and affect other repositories without
their own overrides.

Both products expose identity and signing configuration in Settings, not in Git Log.
Workspace/scope switches discard stale asynchronous results, and each field saves or
resets independently so partial multi-field success cannot be mistaken for an atomic save.
Samples: `rust/fixtures/git/repository-setup-v1.json`.
