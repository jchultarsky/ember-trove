# Contributing to Ember Trove

Thank you for your interest in contributing! Please read this guide before opening
a pull request.

---

## Code of Conduct

This project follows the [Contributor Covenant](CODE_OF_CONDUCT.md). Be
respectful and constructive; harassment of any kind is not tolerated.

## Security Issues

**Never report security problems in a public issue or PR.** Use
[private vulnerability reporting](https://github.com/jchultarsky/ember-trove/security/advisories/new)
instead — see [SECURITY.md](SECURITY.md).

---

## Development Setup

### Prerequisites

```bash
rustup target add wasm32-unknown-unknown
cargo install trunk --version 0.21.14 --locked  # match deploy/Dockerfile.ui
cargo install sqlx-cli --features postgres
```

### Local Stack

```bash
# Backing services only (the API auto-applies migrations on startup):
docker compose -f deploy/docker-compose.yml up -d postgres s3 s3-init
```

See [README.md](README.md#running-locally) for the full guide — both the Docker and native
flows, plus the Cognito ("bring your own pool") auth setup needed for local login.

---

## Guardrails (see [`.claude/POLICY.md`](.claude/POLICY.md) for the full policy)

- **Plan first** for anything beyond a one-line fix; **reuse** existing code (grep before writing).
- **Zero panics** — no `.unwrap()`/`.expect()`/`panic!` in non-test code. Use `?` everywhere.
- **`thiserror`** for library error types; **`anyhow`** for application glue.
- **TDD** — write a failing test first; new code and bug fixes land with tests.
- **Research crates** (docs.rs, MSRV, license, advisories) before adding one; prefer `std`
  and existing `[workspace.dependencies]`. Track the latest **stable** Rust.

**Install the git hooks once**, then they run the gates for you:

```bash
make hooks-install   # pre-commit: cargo fmt --all --check + clippy; pre-push: cargo test
```

Formatting is enforced (default `rustfmt`, edition 2024). Run the full suite anytime with
`make verify` (or `./scripts/verify.sh`):

```bash
cargo fmt --all --check && cargo clippy -- -D warnings && cargo check && cargo test
```

A change to a shell script or to a file in `.github/workflows/` is checked by
`./scripts/lint-scripts.sh` (shellcheck and actionlint, in Docker); CI runs it on
every push.

---

## Git Flow

This project follows [Git Flow](https://nvie.com/posts/a-successful-git-branching-model/).
`v1.0.0` is the first production tag on `main`.

External contributors: fork the repo, branch from `develop` (e.g.
`feature/<your-initials>/<name>`), and open the pull request against `develop`.
Release and hotfix branches are cut by the maintainer.

| Branch type | Pattern                    | Branched from | Merges into       | Notes                                      |
|-------------|----------------------------|---------------|-------------------|--------------------------------------------|
| Feature     | `feature/<initials>/<name>`| `develop`     | `develop`         | `--no-ff`; delete branch + worktree after  |
| Release     | `release/<semver>`   | `develop`     | `main` + `develop`| Tag `v<semver>` on `main` after merge      |
| Hotfix      | `hotfix/<name>`      | `main`        | `main` + `develop`| Tag patch bump on `main` after merge       |

### Rules

- **Never commit directly to `main` or `develop`** — all changes must go through a branch.
- **Feature branches**: branch from `develop`, merge back to `develop` with `--no-ff`, then delete.
- **Release branches**: bump version in `Cargo.toml`, update `CHANGELOG.md`, merge into `main` (tag) and back into `develop`, then delete.
- **Hotfix branches**: branch from the tagged commit on `main`, fix, merge into `main` (tag patch bump) and back into `develop`, then delete.
- Never force-push `main` or `develop`.

### Example: shipping a feature

```bash
# 1. Branch from develop
git checkout develop
git pull origin develop
git checkout -b feature/jc/my-feature

# 2. Work, commit, push
git add <files>
git commit -m "feat(api): add my feature"

# 3. Merge back to develop (no fast-forward)
git checkout develop
git merge --no-ff feature/jc/my-feature -m "chore: merge feature/jc/my-feature into develop"

# 4. Clean up
git branch -d feature/jc/my-feature
git push origin develop
```

### Example: cutting a release

```bash
# 1. Branch from develop
git checkout develop
git checkout -b release/1.1.0

# 2. Bump version, update CHANGELOG.md, commit
git commit -am "chore(release): prepare v1.1.0"

# 3. Merge into main and tag
git checkout main
git merge --no-ff release/1.1.0 -m "chore: merge release/1.1.0 into main"
git tag -a v1.1.0 -m "v1.1.0"

# 4. Merge back into develop
git checkout develop
git merge --no-ff release/1.1.0 -m "chore: merge release/1.1.0 back into develop"

# 5. Clean up and push
git branch -d release/1.1.0
git push origin main develop --tags
```

Pushing the tag runs `release.yml`. Its first job waits for CI on the
tagged commit (`scripts/wait-for-ci.sh`), and every other job hangs on it:
no GitHub Release, image or deploy for a commit whose tests have not
passed. So a release takes about as long as CI plus the build. If CI
fails, fix or re-run it, then re-run the Release run's failed jobs.

Besides the GitHub Release and the
images, it closes the issues the release ships
(`scripts/close-shipped-issues.sh`): each issue a merged PR names with
`Fixes #n`, `Closes #n` or `Resolves #n` gets a "Shipped in vX.Y.Z."
comment and is closed. GitHub doesn't do this itself, because PRs merge
into `develop`. Preview it with `./scripts/close-shipped-issues.sh v1.1.0 --dry-run`.

### Example: applying a hotfix

```bash
# 1. Branch from main at the tagged release
git checkout main
git checkout -b hotfix/fix-auth-cookie

# 2. Fix, commit
git commit -am "fix(auth): correct cookie expiry calculation"

# 3. Merge into main and tag
git checkout main
git merge --no-ff hotfix/fix-auth-cookie -m "chore: merge hotfix/fix-auth-cookie into main"
git tag -a v1.0.1 -m "v1.0.1"

# 4. Merge back into develop
git checkout develop
git merge --no-ff hotfix/fix-auth-cookie -m "chore: merge hotfix/fix-auth-cookie into develop"

# 5. Clean up and push
git branch -d hotfix/fix-auth-cookie
git push origin main develop --tags
```

---

## Pull Request Checklist

- [ ] Tests pass (`cargo test`)
- [ ] Clippy clean (`cargo clippy -- -D warnings`)
- [ ] Formatted (`cargo fmt`)
- [ ] CHANGELOG.md updated under `[Unreleased]`
- [ ] New environment variables documented in README.md
- [ ] The issue is linked with `Fixes #n` if this PR completes it (the release
      closes it), or `Refs #n` if it should stay open (a partial fix, or one
      still waiting for a manual re-test)

---

## Commit Message Style

```
<type>(<scope>): <short description>

[optional body]

Co-Authored-By: <name> <email>
```

Types: `feat`, `fix`, `refactor`, `test`, `docs`, `chore`, `ci`.

Example:

```
feat(api): add node CRUD endpoints with permission checks
```
