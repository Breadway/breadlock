# AGENTS.md: Repo hygiene

Scope: this file covers *repo hygiene*: branching, remotes, CI, cleanup. It is not project documentation.

## Branch model
- Single-trunk: `main` only. No `dev` or `beta` branch. Land small changes directly, or use short-lived `feature/x`/`fix/x` branches for anything non-trivial and merge back to `main`.
- This replaced an earlier three-branch (`dev`/`beta`/`main`) model after `main` silently rotted across the ecosystem. Don't recreate those branches.

## Channel
- **Pacman-only, permanently.** There is no `bakery.toml` on purpose: breadlock installs root-owned PAM files (and `breadgreet` is a greetd greeter). Do not add `bakery.toml`. Bakery only delegates to pacman for it.
- Three tracks, each its own pacman repo:

| Track | Trigger | Version | Repo | Signed |
|---|---|---|---|---|
| dev | push to `main` | `X.Y.Zdev<timestamp>` | `breadway-dev` | test key, on Hestia |
| beta | tag `vX.Y.Z-rc.N` | `X.Y.ZrcN` | `breadway-beta` | test key, on Hestia |
| stable | tag `vX.Y.Z` | `X.Y.Z` | `breadway` | stable key, offline |

- A stable tag must be on the commit of a release candidate that has been in beta for 3 days (`packaging/check-promotion.sh`).
- The test key must never sign anything but `breadlock`. See `packaging/repo/`.

## Remotes
- GitHub (`Breadway/breadlock`) is the source of record: push branches and tags and open pull requests there.
- Forgejo (`git.breadway.dev`) is a mirror of GitHub. Do not push or merge there; it gets overwritten. It still runs the package workflows and hosts the Arch registry.

## CI
- `.forgejo/workflows/dev-package.yml`, `beta-package.yml` and `package.yml` build and upload one unsigned package each. CI holds no signing key for the test repos.
- `.github/workflows/ci.yml` runs the required `check` on GitHub.

## Cleanup
- Delete feature/fix branches (local + remote) once merged. Check with `git branch --merged main`.

## Don't
- Don't add `bakery.toml`.
- Don't embed credentials in remote URLs; SSH or a credential helper only.

## Persistent memory
Read `~/.knowledge.md` at the start of a task: it points to a shared memory index at `~/.claude/memory/MEMORY.md` (also used by Claude Code). Selectively read the linked entries relevant to what you're working on.
