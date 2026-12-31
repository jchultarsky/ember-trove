# Ember Trove

[![Build Status](https://img.shields.io/github/actions/workflow/status/jchultarsky/ember-trove/ci.yml?branch=main&style=flat-square)](https://github.com/jchultarsky/ember-trove/actions)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-stable-orange.svg?style=flat-square)](https://www.rust-lang.org/)
[![Leptos](https://img.shields.io/badge/leptos-0.8-purple.svg?style=flat-square)](https://leptos.dev/)
[![PostgreSQL](https://img.shields.io/badge/PostgreSQL-16-336791.svg?style=flat-square)](https://www.postgresql.org/)

> A self-hosted, graph-centric personal knowledge management system — your second brain, written in Rust.

---

## Overview

Ember Trove is a web-based personal knowledge management (PKM) application where **nodes** (articles, projects, areas, references) are linked by **typed edges**, tagged with flexible metadata, and searchable via full-text + fuzzy search. Markdown is the primary authoring format. Files can be attached to any node and stored in S3-compatible object storage.

### Key Features

- **Graph-centric** — nodes and typed directional edges form a navigable knowledge graph with a visual graph view. Node shapes encode type; colours encode status. Click tag dots to filter the graph by tag.
- **Markdown-native** — split-pane editor with collapsible live preview (auto-hidden on mobile), rendered via `pulldown-cmark` + `ammonia`. Wiki-link `[[title]]` syntax auto-creates edges and provides autocomplete. **Drag-and-drop or paste images** directly into the editor to upload and embed them inline.
- **Full-text + fuzzy search** — PostgreSQL `tsvector` full-text search and `pg_trgm` trigram similarity, covering nodes, notes, and tasks. Length-normalised ranking with visual relevance indicator. Save and restore search presets.
- **Multi-tag filtering** — AND/OR tag filters across node list, search results, and graph view. Tags can be attached directly from the node list without opening the node.
- **S3 attachments** — bulk drag-and-drop upload; inline preview for images and PDFs. Stored in SeaweedFS (local) or Lightsail Object Storage / AWS S3.
- **Tasks & My Day** — per-node task lists with create / toggle / edit / delete. My Day, in the sidebar, has three tabs: Today, Captures and Calendar. Today aggregates today's tasks across all nodes. A task's title is one line of Markdown: a `[link](https://…)`, also one pasted escaped (`\\[link\\](…)`), and a bare web address show as links that open in a new tab.
- **Prep sheet** — before a call, one page per Project (`/nodes/{id}/prep`, or "Prep sheet" in the palette): the Brief, whose move (open tasks we owe, waiting tasks they owe), what is coming up, who is involved with their roles and companies, and what changed since the last event. Read-only and printable; built from the reads the Project page already makes.
- **Parking with a handover** — parking a project asks "what will you need to know when this wakes up?" and shows its Brief to update first. The dashboard says how many of your own active projects have gone 60 days with nothing touched, and offers a review: park each (with its note), keep it active for another 60 days, or park all shown after a confirmation.
- **Focus** — put the few projects that hold your attention at the top of the dashboard, in your own order, each with its Brief, how long it has been there and an optional "why now" line. Private to you: nobody else sees what is in your Focus.
- **Notes feed** — timestamped notes per node, editable after creation, surfaced in a global newest-first feed. On a node page each note collapses to its first line (Markdown stripped, so it doubles as a title), with Collapse all / Expand all; collapse state is saved per account.
- **History** — every node's page has one chronology of what happened about it: its notes, and between them each change of its status or state, a replaced Brief, what closing a project closed, and when it was published or archived. A note stands where it was written, or at the earlier date its author gives it (then it says when it was added); an edited note says so. Deleting a note leaves a line that says when, never what it said, and **Deleted notes** (from the Notes page) brings your own back for 30 days.
- **Notifications** — a bell with your day: tasks due today, today's events, birthdays, an API token about to expire, Data health findings (and, for the admin, a late automatic backup). Worked out for your own day when the list is read; dismiss an item or mark all as read. `GET /api/notifications?today=YYYY-MM-DD`, `POST /api/notifications/read`, `POST /api/notifications/dismiss`. From your review day (Friday unless chosen) the bell also asks for the weekly review: `GET`/`PUT /api/notifications/review-day` (1 Monday to 7 Sunday).
- **Vault references** — point at a secret in your password manager by its name, never its value: `[Router admin](vault:zoho-vault)` shows as a lock chip that copies the name and opens the vault (Zoho Vault, 1Password, Bitwarden; KeePass and a generic vault only copy). Insert one with the lock button in any editor. Add your own vaults (a name and an optional `https` address with `{name}`) on the **Vaults** page. Trove can't tell if the secret was renamed in the vault.
- **Versions** — body snapshot on every save; a timeline of earlier texts with one-click restore.
- **Activity** — per-node audit trail: who created, edited, tagged, shared or exported it. (What happened *about* the node is its History.)
- **Node pinning** — pin important nodes; pinned nodes sort first in the list and are highlighted with an amber ring in the graph. The star on a project's dashboard card pins and unpins it.
- **Node templates** — create reusable Markdown templates for each node type; "Use" pre-fills the editor body.
- **Quick capture** — `n` opens a blank sticky note; Ctrl/Cmd+Enter sticks it on the Captures wall (My Day → Captures), where each capture waits to become exactly one thing: a node, a note on a node, or a task in a Project.
- **Keyboard shortcuts** — `n` quick capture · `g` graph · `/` or Ctrl/Cmd+K command palette · `d` duplicate the open node · `?` shortcut help · `Esc` back. All suppressed inside form fields. The Captures wall and My Day have their own keys (see `?`).
- **Multi-user permissions** — nodes are **private by default**. Owners can share a node by email with Viewer / Editor / Owner roles; only an admin's invite creates a new account. Bulk permission management available in the admin panel. Admin users have full access to all nodes regardless of ownership.
- **User management** — admin UI backed by Amazon Cognito. User invite emails via AWS SES.
- **Export** — download any node as Markdown (with YAML front-matter) or JSON.
- **Light / dark mode** — class-based Tailwind v4 warm ember theme, persisted in `localStorage`.
- **Mobile-responsive** — hamburger top bar on mobile; sidebar slides in as an overlay.
- **Cognito hosted UI** — custom CSS and flame-icon logo matching the app's stone/amber palette.
- **Self-hosted** — fully Dockerised with both a local dev stack and a production AWS deployment guide. CD pipeline via GitHub Actions on `v*.*.*` tags.

---

## Tech Stack

| Layer       | Technology                              |
|-------------|-----------------------------------------|
| Backend     | Rust · Axum 0.8 · Tokio                 |
| Frontend    | Leptos 0.8 CSR/WASM · Tailwind CSS v4   |
| Database    | PostgreSQL 16 · sqlx 0.9               |
| File Store  | S3-compatible (SeaweedFS locally / Lightsail Object Storage / AWS S3) |
| Auth        | OIDC — Amazon Cognito (prod) / bundled Keycloak (local dev) |
| Markdown    | pulldown-cmark · ammonia               |
| OpenAPI     | utoipa (schema annotations)             |
| Build       | Trunk (UI) · cargo workspace            |
| Deploy      | Docker multi-stage · Kubernetes         |

---

## Workspace Structure

```
ember-trove/
├── Cargo.toml            # workspace (api, ui, common)
├── common/               # shared DTOs, error types, ID newtypes
├── api/                  # Axum REST backend  — port 3003
├── ui/                   # Leptos/Trunk WASM  — port 8003
├── migrations/           # sqlx migrations (PostgreSQL schema, 017 migrations)
├── docs/                 # Data-model ontology, deployment and operations guides
└── deploy/
    ├── Dockerfile.api
    ├── Dockerfile.ui
    ├── docker-compose.yml         # local development stack
    ├── docker-compose.prod.yml    # production AWS stack
    ├── nginx.conf                 # dev nginx config
    ├── nginx.prod.conf            # production nginx config (TLS)
    ├── .env.prod.template         # production env var template
    ├── cognito.css                # Cognito hosted UI custom stylesheet
    ├── logo.png                   # Cognito hosted UI logo
    └── app-backup.sh              # automatic app backup on the host (release + daily)
```

---

## Production Deployment (AWS)

See **[docs/deploy-aws.md](docs/deploy-aws.md)** for a complete step-by-step guide to deploying on AWS Lightsail with Amazon Cognito and Lightsail Object Storage.

**Summary of the production stack:**

| Component | Service | Cost |
|-----------|---------|------|
| Compute | AWS Lightsail (4 GB / 2 vCPU) | ~$20/mo |
| Object Storage | Lightsail Object Storage 5 GB | ~$1/mo |
| Auth | Amazon Cognito (free ≤ 50 K MAU) | $0 |
| TLS | Let's Encrypt via Certbot | $0 |
| **Total** | | **~$21/mo** |

---

## Running Locally

### Quickstart — zero AWS required

```bash
./scripts/dev-local.sh
```

That's the whole setup: the full Docker stack **plus a bundled Keycloak identity
provider** — no AWS account, no Cognito pool, no secrets file. When the build
finishes, open **http://localhost:8003** and log in as:

| User | Password | Role |
|------|----------|------|
| `admin` | `admin-devpassword` | admin (full access) |
| `user`  | `user-devpassword`  | regular user |

(Seeded by `deploy/keycloak/realm-ember-trove.json` — local-only fixtures, not
secrets. Manage local users in the Keycloak console at **http://localhost:8081**,
`admin`/`admin-devpassword`. The in-app `/admin/users` page and password change
are Cognito-backed and inactive in this stack.)

### Other ways to run

- **[Option A — Full Docker stack](#option-a--full-docker-stack-recommended)**: everything in containers, against a real Cognito pool.
- **[Option B — Native API + UI](#option-b--native-api--ui-faster-iteration)**: the app from source, backing services in Docker (faster rebuilds).

Options A and B need an OIDC identity provider for login — see **[Auth: bring your own Cognito](#auth-bring-your-own-cognito)** first (or reuse the quickstart's Keycloak by pointing `OIDC_ISSUER` at it).

### Prerequisites

| Tool | Version | Install |
|------|---------|---------|
| Docker Desktop | latest | [docs.docker.com/get-docker](https://docs.docker.com/get-docker/) |
| Rust | stable ≥ 1.91.1 | [rustup.rs](https://rustup.rs) — *native mode only* |
| wasm32 target | — | `rustup target add wasm32-unknown-unknown` — *native mode only* |
| Trunk | 0.21.14 (pinned in `deploy/Dockerfile.ui`) | `cargo install trunk --version 0.21.14 --locked` — *native mode only* |
| sqlx-cli | latest | `cargo install sqlx-cli --features postgres` — *only to author new migrations* |

> **Note:** `aws-sdk-s3` requires Rust ≥ 1.91.1. Run `rustup update stable` if your toolchain is older.
> Migrations are applied automatically at API startup (`sqlx::migrate!`), so you never run them by hand.

---

### Auth: bring your own Cognito

Ember Trove authenticates via **OIDC** and reads roles from the `cognito:groups`
claim. Production uses **Amazon Cognito**; the local quickstart bundles
**Keycloak** with a protocol mapper that emits group membership under that same
claim name (see `deploy/docker-compose.local-auth.yml`), so the API code is
identical in both setups. Use this section when you want to run against a real
Cognito pool instead of the bundled Keycloak.

- **Maintainer:** use the existing pool. Put its app-client secret and (optionally) the
  admin IAM keys into `deploy/.env.local` (below). The pool/client IDs are already the
  defaults in `deploy/docker-compose.yml`.
- **Cloned the repo?** Create your own pool (one-time; Cognito is free ≤ 50 K MAU):
  1. **Cognito → Create user pool.** Note the **Pool ID** (`<region>_xxxxx`); the issuer
     is `https://cognito-idp.<region>.amazonaws.com/<pool-id>`.
  2. Add an **app client** of type *confidential* (with a client secret). Note the
     **client ID** and **secret**.
  3. Enable the **Authorization code grant** with scopes `openid email profile`, set up a
     **Hosted UI domain**, and add the allowed **callback URL**
     `http://localhost:8003/api/auth/callback` and sign-out URL `http://localhost:8003`.
  4. Create a group named **`admin`** and add your user to it — app roles come from
     `cognito:groups`.
  5. *(Optional)* For the `/api/admin/*` user-management endpoints, create an IAM user with
     Cognito admin permissions and use its keys as `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY`.

  Then set `OIDC_ISSUER`, `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET`, `COGNITO_USER_POOL_ID`, and
  `COGNITO_REGION` to your pool's values — in `deploy/docker-compose.yml` (the non-secret IDs)
  and `deploy/.env.local` (the secrets).

---

### Option A — Full Docker stack (recommended)

Runs every service as a container: PostgreSQL, SeaweedFS (local S3, private bucket auto-created), the
API, and the UI (nginx serving the WASM SPA and proxying `/api/`).

```bash
# 1. Create your local secrets file (gitignored).
cp deploy/.env.local.example deploy/.env.local

# 2. Fill it in: OIDC_CLIENT_SECRET, the two AWS_* keys (optional, for /admin),
#    and a COOKIE_KEY. Generate the cookie key — the API rejects a weak/all-identical one:
#      openssl rand -hex 64

# 3. Build and start the whole stack.
docker compose -f deploy/docker-compose.yml --env-file deploy/.env.local up --build
```

Open **http://localhost:8003**. (First build is slow — Rust + WASM compile.)

| Service    | URL                    | Credentials                       |
|------------|------------------------|-----------------------------------|
| UI (nginx) | http://localhost:8003  | — (log in via Cognito)            |
| API        | http://localhost:3003  | —                                 |
| S3 (SeaweedFS) | http://localhost:9000 | `ember_trove` / `ember_trove_dev` |
| PostgreSQL | `localhost:5432`       | `ember_trove` / `ember_trove_dev` |

Stop with `docker compose -f deploy/docker-compose.yml down` (add `-v` to also wipe the
Postgres/S3 volumes).

---

### Option B — Native API + UI (faster iteration)

Run only the backing services in Docker and the app from source — rebuilds are much faster
than re-baking images.

**1. Start Postgres + S3 (SeaweedFS):**

```bash
# s3-init creates the private `ember-trove` bucket (idempotent) and exits.
docker compose -f deploy/docker-compose.yml up -d postgres s3 s3-init
```

**2. Build and run the API** (migrations apply automatically on startup):

```bash
export DATABASE_URL=postgres://ember_trove:ember_trove_dev@localhost/ember_trove
export S3_ENDPOINT=http://localhost:9000
export S3_BUCKET=ember-trove
export S3_ACCESS_KEY=ember_trove
export S3_SECRET_KEY=ember_trove_dev
export S3_REGION=us-east-1
# Point these at YOUR Cognito pool (see "Auth: bring your own Cognito"):
export OIDC_ISSUER=https://cognito-idp.<region>.amazonaws.com/<pool-id>
export OIDC_CLIENT_ID=<your-app-client-id>
export OIDC_CLIENT_SECRET=<your-app-client-secret>
export COOKIE_KEY=$(openssl rand -hex 64)   # must be a real 128-hex-char key
export FRONTEND_URL=http://localhost:8003
export API_EXTERNAL_URL=http://localhost:8003
export COOKIE_SECURE=false                   # local dev is plain http
export RUST_LOG=info

cargo run -p api
```

Verify: `curl http://localhost:3003/api/health` → `{"status":"ok",...}`.

**3. Build and run the UI dev server** (`ui/Trunk.toml` proxies `/api` → `localhost:3003`):

```bash
trunk serve --config ui/Trunk.toml
```

Navigate to **http://localhost:8003** and log in through your Cognito Hosted UI.

## Configuration Reference

All API configuration is provided via environment variables.

| Variable | Required | Description |
|----------|----------|-------------|
| `DATABASE_URL` | Always | PostgreSQL connection string. Across a network, end it with `?sslmode=verify-full` (and `&sslrootcert=/path/ca.crt` for a private CA): with no `sslmode`, TLS is used only if the server offers it, and its certificate is not checked. The server's certificate must be signed by the CA, not be the CA |
| `COOKIE_KEY` | Always | 128 hex chars (64 bytes) for cookie encryption; must be a real random key (rejected if weak/all-identical) — `openssl rand -hex 64` |
| `DATA_KEY` | No | 64 hex chars (32 bytes) that encrypt companies' account numbers at rest — `openssl rand -hex 32`. Unset: account numbers are switched off (nothing is stored unencrypted instead). A value that is set and malformed stops startup. **Keep a copy elsewhere**: backups hold the numbers encrypted and restore them only where the same key is set. Never reuse `COOKIE_KEY` |
| `DATA_KEY_PREVIOUS` | No | Only while rotating the data key: the key being replaced. Numbers made with it are still read, and everything is written with `DATA_KEY`. Same format and checks; set without `DATA_KEY`, or equal to it, it stops startup. See [Rotating the data key](#rotating-the-data-key) |
| `COOKIE_SECURE` | No | Cookies are `Secure` (HTTPS only) by default. Set `false` only for local HTTP development; the dev `docker-compose.yml` does |
| `FRONTEND_URL` | Always | Browser-facing URL of the UI |
| `API_EXTERNAL_URL` | Always | Browser-facing URL of the API |
| `HOST` | No | Bind address (default: `0.0.0.0`) |
| `PORT` | No | Bind port (default: `3003`) |
| `RUST_LOG` | No | Log level (default: `info`) |
| `OIDC_ISSUER` | Auth | OIDC issuer URL — Cognito (`https://cognito-idp.<region>.amazonaws.com/<pool-id>`) or any OIDC provider (the local quickstart uses Keycloak) |
| `OIDC_CLIENT_ID` | Auth | OIDC app-client ID |
| `OIDC_CLIENT_SECRET` | Auth | OIDC app-client secret |
| `COGNITO_USER_POOL_ID` | Admin | User Pool ID — enables `/api/admin/*` when set (optional) |
| `COGNITO_REGION` | Admin | AWS region of the User Pool (default: `us-east-2`) |
| `AWS_ACCESS_KEY_ID` | Admin | IAM key for Cognito admin operations |
| `AWS_SECRET_ACCESS_KEY` | Admin | IAM secret for Cognito admin operations |
| `SES_FROM_EMAIL` | Optional | From-address for node invite emails via AWS SES v2; if unset, invites work but no email is sent |
| `S3_ENDPOINT` | S3 | S3-compatible endpoint URL (omit for native AWS S3) |
| `S3_BUCKET` | S3 | Bucket name |
| `S3_ACCESS_KEY` | S3 | S3 access key |
| `S3_SECRET_KEY` | S3 | S3 secret key |
| `S3_REGION` | No | S3 region (default: `us-east-1`) |

---

## Cargo Build & Check Commands

```bash
# Backend + common (host target)
cargo check
cargo clippy -- -D warnings
cargo test

# WASM UI
cargo check -p ui --target wasm32-unknown-unknown
cargo clippy -p ui --target wasm32-unknown-unknown -- -D warnings
```

---

## Development Workflow & Standards

Ember Trove follows a **zero-panic, TDD-first, plan-before-you-change** workflow. The
full policy lives in [`.claude/POLICY.md`](.claude/POLICY.md); contributor mechanics in
[`CONTRIBUTING.md`](CONTRIBUTING.md); agent guardrails in [`CLAUDE.md`](CLAUDE.md). What the things in Trove *are* (node
kinds, edge meanings, People, Companies, Tasks, Events) is defined in
[`docs/ONTOLOGY.md`](docs/ONTOLOGY.md), which is normative for the data model.

**One-time setup — install the git hooks:**

```bash
make hooks-install      # pre-commit: cargo fmt --all --check + clippy; pre-push: tests
```

**Definition of done** (enforced by hooks locally and by CI on every push/PR):

```bash
make verify             # or ./scripts/verify.sh — runs the full suite below
#   cargo fmt --all --check          (formatting is enforced; edition 2024)
#   cargo clippy ... -- -D warnings  (api+common, and ui for wasm32)
#   cargo test --workspace --exclude ui
#   cargo test -p ui                 (the ui crate's unit tests, on the host)
#   cargo check -p ui --target wasm32-unknown-unknown
```

- **Formatting:** default `rustfmt`, edition 2024. Configure your editor to format with
  `--edition 2024` so it matches the CI gate.
- **E2E smoke tests:** `./scripts/e2e.sh` runs the Playwright suite against a dedicated
  Docker stack (auth bypassed via the `e2e-bypass` cargo feature, ephemeral DB; no local
  Node required — Playwright runs in its official image). Also a CI job. See
  [`e2e/README.md`](e2e/README.md).
- **Coverage:** `make coverage`. CI enforces a line-coverage floor with `cargo llvm-cov --fail-under-lines` (see `.github/workflows/ci.yml` for the number; the UI crate is excluded).
- **Dependencies:** [Dependabot](.github/dependabot.yml) proposes weekly `cargo` and
  `github-actions` updates against `develop`; Actions are pinned to commit SHAs.
- **Git Flow:** branch from `develop`; never commit directly to `main`/`develop`. See
  [`CONTRIBUTING.md`](CONTRIBUTING.md) for the feature/release/hotfix flow.

---

## API Reference

All routes are nested under `/api`.

### Auth (public)

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/auth/login` | Redirect to identity provider login |
| GET | `/api/auth/callback` | OIDC code exchange; sets session cookie |
| POST | `/api/auth/refresh` | Silent token refresh |

### Auth (protected)

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/auth/me` | Current user info and roles |
| POST | `/api/auth/logout` | Clear session cookies + redirect through IdP end-session endpoint |
| POST | `/api/auth/change-password` | Change the signed-in user's Cognito password |

### Health

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/health` | Service health + database connectivity |

### Nodes

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/nodes` | List nodes the caller can see. Filters: `node_type`, `status`, `project_status`, `project_state`, `tag_id`, `include_archived`. `sort`: `modified_desc` (default), `modified_asc`, `title_asc`, `title_desc`; pinned nodes first. `page`, `per_page` (default 50, at most 200); the answer has `total` and `has_more` |
| POST | `/api/nodes` | Create node (auto-grants Owner permission to creator) |
| GET | `/api/nodes/{id}` | Get node by UUID. Also `blocked_by`: how many of its own `depends_on` links lead to a node that is not met (a Project not complete, an Article not Published, an archived Reference), among those the caller can see. And `links_not_shown`: how many of its links lead to a node that neither the caller nor the node's owner can see (0 unless the caller may edit the node) |
| GET | `/api/nodes/slug/{slug}` | Get node by slug |
| GET | `/api/nodes/titles` | Every title the caller can see (id, title, slug). For full enumerations only; pickers use `lookup` |
| POST | `/api/nodes/resolve-titles` | Body `{titles: […]}`: resolve wiki-link titles (≤100) to node ids among nodes the caller can see; keys lowercased |
| GET | `/api/nodes/project-statuses` | The caller's own project statuses with counts, most used first (status picker suggestions; owner-only) |
| POST | `/api/nodes/lookup` | Body `{q, limit?, node_type?}`: title lookup for the node pickers: titles containing `q`, exact > prefix > other; own + shared nodes (admins: all); `limit` 1–20, default 8; optional `node_type` keeps one kind (the task pickers ask for `project`) |
| PUT | `/api/nodes/{id}` | Update node (snapshots version on save). Optional `expected_updated_at`: apply only if the node is still at that version, else **412** and nothing is written (the editor sends it, #161) |
| DELETE | `/api/nodes/{id}` | Delete node, with its tasks, notes and files (children it contains are kept) |
| GET | `/api/nodes/deletion-preview?ids=a,b` | What deleting these nodes would destroy: counts of tasks, notes and files, and how many are other accounts'. Only nodes the caller may delete are counted (at most 100 ids). Also `still_used_by`, a warning: how many `references` links from nodes still in use (not archived, not a closed Project) point at them, counting only nodes the caller can see |
| PUT | `/api/nodes/{id}/pin` | Toggle pinned state (owner-only) |
| PUT | `/api/nodes/{id}/project-state` | Declare a Project's state: `{ "state": "active" \| "parked" \| "complete" \| "cancelled" }`. An editor of the node; Projects only (422 otherwise). Writes a History entry; a terminal state removes the caller's own Focus entry. Closing a project that has sub-Projects or open tasks you may close needs `"confirm": "<token>"` from the plan below (412 without it, or when the plan has changed); it then closes them too. Under a closed master, making a sub-Project active, or parking a closed one, is a 422 |
| GET | `/api/nodes/{id}/project-state/cascade?state=complete\|cancelled` | What declaring that state would close: sub-Projects, tasks by project, the sub-Projects that stay open because you may not edit them, and the `token` that confirms it. An editor of the node; Projects only |
| GET | `/api/nodes/{id}/brief` | The Project's current Brief (headline, pitch, points), or `null` (viewer) |
| PUT | `/api/nodes/{id}/brief` | Save the Brief (editor, Projects only). The author's own save within 15 min of stating it updates in place; any other save moves the old Brief into History. Send `expected_updated_at` (the version edited; omit for a first Brief), else **412** |
| DELETE | `/api/nodes/{id}/brief?expected_updated_at=` | Remove the Brief (editor); its words stay in History. `expected_updated_at` is required: a missing or older version is a **412** |
| GET | `/api/nodes/{id}/neighbors` | Linked neighbour nodes |
| GET | `/api/nodes/{id}/backlinks` | Nodes that link to this node |
| GET | `/api/nodes/{id}/blockers` | What the node's unmet dependencies wait for in turn: `also` (each with its kind and standing, how many links away it is, and the node's own dependency it comes through) and `truncated` when there are more than 100 links to read (the node's own unmet dependencies count among them). A node that is out of use, or itself finished, has none. Display only. It goes only through links whose two ends the caller can see and stops at a node they can't |
| GET | `/api/nodes/{id}/edges` | The node's links whose two ends the caller can see. Each carries both titles, each end's kind, status and Project state (`source_node`, `target_node`), and `may_remove`: whether the caller may remove it |
| DELETE | `/api/nodes/{id}/edges/not-shown` | Remove the node's links whose other end neither the caller nor the node's owner can see: those made by hand from the node, and a `related_to` either way. Needs edit rights on the node. Answers `removed` and `links_not_shown` |
| GET | `/api/nodes/{id}/tags` | Tags attached to this node |
| POST | `/api/nodes/{id}/tags/{tag_id}` | Attach one of the caller's own tags (editor) |
| DELETE | `/api/nodes/{id}/tags/{tag_id}` | Detach a tag |
| GET | `/api/nodes/{id}/attachments` | List attachments |
| POST | `/api/nodes/{id}/attachments` | Upload attachment (multipart/form-data) |
| GET | `/api/nodes/{id}/permissions` | Permission grants: all of them for an owner, the caller's own otherwise |
| POST | `/api/nodes/{id}/permissions` | Grant permission to a user |
| POST | `/api/nodes/{id}/invite` | Share with an account by email (owner-only); sends SES email. An address with no account is a 422, unless the caller is an admin: then the account is created |
| GET | `/api/nodes/{id}/activity` | The node's log (viewer+). `?scope=history` is what occurred about it (status, state, cascade, Brief and Draft / Published / Archived changes); `?scope=audit` is who touched it (created, edited, tags, files, sharing, exports); without `scope`, both. The header `x-ember-more: 1` says the node has more than the answer holds. Email addresses are shown to owners only |
| GET | `/api/nodes/{id}/versions` | Saved versions of the body, newest first. `?limit=` (20, at most 50) and `?offset=` reach every one. `is_current: true` marks the newest while it is the node's current text |
| DELETE | `/api/nodes/{id}/versions/{vid}` | Delete one saved version for good (owner-only; 204). The text is removed, not hidden. The current one is a 422 |
| DELETE | `/api/nodes/{id}/versions?through={vid}` | Delete that version and every older one, never the current text (owner-only). Answers `{"deleted": n}`. Without `through` it is a 422, so a version nobody has read is never deleted |
| POST | `/api/nodes/{id}/versions/{vid}/restore` | Restore a past version |
| POST | `/api/nodes/{id}/duplicate` | Copy a node (body, type and tags) as a Draft titled "… (copy)", owned by the caller |
| GET | `/api/nodes/{id}/export?format=markdown\|json` | Download one node: Markdown with YAML front matter (default), or the JSON node (viewer+) |
| DELETE | `/api/nodes/{id}/permissions/{perm_id}` | Revoke a grant on this node |
| GET / POST | `/api/nodes/{id}/links` | A node's saved web links: list, or add one |
| PUT / DELETE | `/api/nodes/{id}/links/{link_id}` | Change or remove a saved link |

### People

A registry of people, and memberships that place a person on a node (#147).
**People are visible to their owner only** (there's no admin bypass). Someone
a node is shared with sees a membership's name and role, never contact
details.

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/companies` | The caller's companies, by name, as cards (id, names, industry, website, description). Owner only: no sharing, no admin access. Takes no search text |
| POST | `/api/companies` | Create. Only `name` is required; `website` and each key link's `url` must start with `http://` or `https://` (**422** otherwise). Never refused for its domain |
| GET | `/api/companies/{id}` | `{ company, same_domain, people }`: the company, the caller's other companies whose website has the same host (a warning only), and the caller's people linked to it. Another account's company is a **404** |
| PUT / DELETE | `/api/companies/{id}` | Replace or delete. PUT requires `expected_updated_at` (the `updated_at` as read, exactly): if the company changed since, **412** and nothing is written. DELETE gives the company's name back, as their company line, to each linked person who has none |
| POST | `/api/companies/same-domain` | Body `{ website, exclude? }`: the caller's companies at that website's host (at most 20), for a warning before a save |
| GET | `/api/companies/suggestions` | The company lines typed on the caller's people: each line, who carries it, and the caller's companies of that name. A read: nothing is made |
| POST | `/api/companies/link-line` | Body `{ line, company? }`: link everyone who carries the line to that company (absent: a new one named as the line) and take the line off them. **422** when nobody carries it |
| GET | `/api/people/company-links` | Every link of the caller's (`person_id`, `company`, `title`) |
| GET | `/api/people/{id}/companies` | The companies a person is linked to, with their title at each |
| PUT / DELETE | `/api/people/{id}/companies/{company_id}` | Link them (body `{ title? }`), or set the link's title; unlink. At most 20 companies a person. A person or company of another account is a **404** |
| GET | `/api/people?limit=` | The caller's people (a `q` here is **422**: search with the POST) |
| POST | `/api/people/search` | Body `{q, limit?}`: the caller's people whose name, company (the line, or a linked company's name), email or phone matches `q` |
| POST | `/api/people` | Create. An email address that another of the caller's people already lists refuses it: **409** with `matches` (those people: id, name, their spelling of the address). The same address twice on one person is **422**. "The same address" ignores the spaces around it and ASCII case. `?confirm=true` no longer saves anyway. `birthday` is `{ month, day, year? }` or `null`; one that is no day is **422**. A PUT that leaves the key out keeps the stored birthday |
| GET / PUT / DELETE | `/api/people/{id}` | Read, replace or delete one of the caller's people (deleting removes their memberships). PUT takes an optional `expected_updated_at` (the person's `updated_at` as read): if the person has changed since, **412** and nothing is written. PUT answers the same **409** for an address *added* that another of the caller's people lists; one the person already had never refuses it |
| PATCH | `/api/people/{id}` | Change only the fields named, at a required `expected_updated_at`; answers `{id, updated_at}`. What a `people:edit` token calls |
| GET | `/api/people/{id}/usages` | "Used in": the nodes a person appears on, with their role |
| GET | `/api/people/{id}/events` | The events the caller named this person on and can still see (their own, and those on nodes they own or were given), in calendar order. Another account's person is a 404, for an admin too |
| GET | `/api/people/{id}/mentions` | "Mentioned in": the nodes whose body or notes mention one of the caller's people (`@[name](person:id)` in the text), among those the caller can open. Another account's person is a 404 |
| GET | `/api/people/{id}/merge?from={other}` | What merging `other` into `{id}` would do: the kept person as they would be, what is added and what differs, memberships moved and joined, how many nodes mention the one who goes, any refusal, and a `token`. Nothing is written. Both must be the caller's own: otherwise **404** |
| POST | `/api/people/{id}/merge` | Body `{from, confirm}`: merge `from` into `{id}` in one transaction, if `confirm` is the token of the plan as it is now. The one who goes is deleted and their id becomes an alias of the one kept (their mentions show the kept person; no text is changed). **404** unless both are the caller's own; **412** if anything changed since the plan; **422** if the plan has a refusal; **409** if the rows are busy (try again). There is no undo |
| GET | `/api/people/birthdays?from=&to=` | The caller's own people whose birthday falls between two days (`YYYY-MM-DD`, both included, at most 800 apart): `person_id`, `display_name`, `on_day`, and `age` when the year is known. 29 February falls on the 28th in a year without one. No admin access |
| GET | `/api/people/roles` | The caller's roles with counts (suggestions) |
| GET | `/api/nodes/{id}/people` | A node's people, redacted per viewer. Open to a `people:read` token, which always gets name and role only |
| POST | `/api/nodes/{id}/people` | Add one of the caller's people to a node (the node's owner only; the node must be a Project, else **422**) |
| PUT / DELETE | `/api/nodes/{id}/people/{membership_id}` | Change a membership's role/note, or remove it (the node's owner only) |

### Edges

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/edges` | Edges whose two ends the caller owns (admins: all edges) |
| POST | `/api/edges` | Create edge. Refused (**422**) when the kinds don't allow it: a `contains` outside the containment table, a `depends_on` or a `derived_from` whose target is an Area, a `wiki_link` |
| DELETE | `/api/edges/{id}` | Delete edge. A `wiki_link` is refused (422): it follows `[[Title]]` in the text |
| GET | `/api/nodes/{id}/home` | The node's one home; one the caller can't see is shown unnamed, and only to the node's editors |
| PUT | `/api/nodes/{id}/home` | Set the home (`parent_id`), or remove it (`null`) |
| POST | `/api/edges/{id}/convert` | Turn a link into a `references` or `related_to` link, keeping its label (Data health fix). `reverse: true` also turns it round: the new `references` link runs from the old target, which the caller must be able to edit |

### Tags

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/tags` | List all tags |
| POST | `/api/tags` | Create tag |
| PUT | `/api/tags/{id}` | Update tag |
| DELETE | `/api/tags/{id}` | Delete tag |

### Search

| Method | Path | Description |
|--------|------|-------------|
| POST | `/api/search` | Body `{q, fuzzy?, node_type?, status?, tag_ids? ("uuid,uuid"), tag_op? ("or"/"and"), sort?, updated_after?, updated_before?, page?, per_page?}`: full-text + fuzzy search across nodes, notes, and tasks. Typed text is never taken in a query string |

### Search Presets

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/search-presets` | List saved search presets (owner-scoped) |
| POST | `/api/search-presets` | Save a search preset |
| DELETE | `/api/search-presets/{id}` | Delete a search preset |

### Attachments

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/attachments/{id}/download` | Stream attachment bytes from S3 |
| DELETE | `/api/attachments/{id}` | Delete attachment |

### Graph

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/graph` | Everything the graph view draws in one response: the visible nodes without bodies (title, kind, status, pinned, tag ids and colours, a 100-character plain-text preview), the edges and the saved positions. Also (S13) the caller's own `people` and `companies` (names only), `tasks` still to do on the nodes drawn, `links` (`member` person→Project with the role, `works_at` person→company with the title, `task_of` task→node) and `vertex_positions` (the caller's kept places). People and companies are never another account's, an admin's included |
| GET | `/api/graph/positions` | List saved node positions |
| PUT | `/api/graph/positions/{node_id}` | Save / update a node position |
| PUT | `/api/graph/vertex-positions` | Body `{ "positions": [{ "kind": "person" \| "company" \| "task", "id", "x", "y" }] }` (at most 2000): keep where the caller put People, Companies and Tasks in their own graph. A person or company that isn't the caller's, or a task on a node they can't view, is dropped without a word. **204** |

### Tasks

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/nodes/{id}/tasks` | List tasks for a node. Each carries `blocked_by`: how many tasks it still waits for, among those the caller can see |
| POST | `/api/nodes/{id}/tasks` | Create task (the node must be a Project, else **422**) |
| PATCH | `/api/tasks/{id}` | Update task: only the fields sent change (toggle, rename, set focus date). `status` is `open`, `waiting`, `done` or `cancelled`. `completed_at` is set only while a task is done; a task completed before v3.20 is done with none. `node_id` moves the task to another Project (edit rights on both; to a Project of another account, only the owner of the Project it leaves, else **403**); `node_id: null` (taking it off its Project) is **422**. `decision: true` marks an Open task "Decision needed" (`decision_since`, the caller's `today`; with `today` sent), `false` clears it; leaving Open clears it, and `true` on a task that is not Open is **422**. A bad title is **422** |
| DELETE | `/api/tasks/{id}` | Delete task (soft delete — restorable for 30 days) |
| POST | `/api/tasks/{id}/restore` | Un-delete a task (backs the UI's undo toast) |
| GET | `/api/tasks/{id}/waiting` | Who a Waiting task waits on and since when, as the caller may be told: `null` for a task that is not Waiting or has no day; `{since, on?}`, where `on` is `{kind: "person"|"company", name, id?}` (the id only to the party's owner) or `{kind: "someone"}` when its owner can no longer open the Project. A task the caller can't view is **404** |
| POST | `/api/nodes/{id}/debrief` | The debrief after a call (#457), in one transaction: `{"event_id"?, "note", "we_owe": [{title, due?}], "they_owe": [{title, "on": {"person": id} \| {"company": id}}], "brief"?: BriefInput, "today"}`. The note is headed "**Debrief: {call}, {day}**"; "they owe" tasks are Waiting since the call's day. Needs edit rights on a Project (**403** / **422**); a call the caller can't see, or on another node, is **404**; a party not the caller's own is **404**; a stale Brief is **412**; nothing to save, more than 20 tasks or a call after `today` is **422**. Answers **201** `{note?, we_owe: [ids], they_owe: [ids], brief: bool}`. Not open to API tokens |
| PUT | `/api/tasks/{id}/waiting` | Set it: `{"on": {"person": id} \| {"company": id} \| null, "since": "YYYY-MM-DD", "today": "YYYY-MM-DD"}`. Needs edit rights on the task, and the task Waiting (**422** otherwise); the party must be the caller's own (**404** otherwise). A day after `today` or over ten years back is **422**. A `PATCH /api/tasks/{id}` that changes the status may carry `today`, the day a task that becomes Waiting is stamped with |
| GET | `/api/tasks/{id}/dependencies` | The tasks this one waits for (`blocked_by`), the tasks that wait for it (`blocks`), and whether the caller may change them (`may_edit`). Only live tasks on nodes the caller can view are listed. `not_shown` tells someone who may edit the task how many more prerequisites it has that they aren't shown (in the trash, or on a node they can't view); it is 0 for anyone else. `also` lists what the prerequisites wait for in turn, through tasks the caller is shown that are still to do (`also_truncated` past 100 links) |
| POST | `/api/tasks/{id}/dependencies` | Make the task wait for another: `{"depends_on": "<task id>"}`. Needs edit rights on the task and view rights on the other; a task the caller can't see answers **404**, like one that doesn't exist. A loop, a task waiting for itself, or a 51st prerequisite (every link counts) is **422**; a repeat, or the lock not had within two seconds, is **409**. Answers with the fresh lists. A prerequisite holds the task back until it is done; nothing is enforced |
| DELETE | `/api/tasks/{id}/dependencies/{other}` | Stop the task waiting for `other`. Needs edit rights on the task. No such link, or one to a task the caller can't see, is **404**. Answers with the fresh lists |
| DELETE | `/api/tasks/{id}/dependencies/not-shown` | Remove every prerequisite of the task that the caller isn't shown and that the owner of the task's Project can't see either (or that is in the trash on a Project the caller can see). Needs edit rights on the task. Answers with the fresh lists |
| GET | `/api/tasks/{id}/dependencies/candidates?q=` | What the picker offers: up to 8 tasks still to do on Projects the caller owns or was given, the same Project's first, never one that would make a loop |
| GET | `/api/my-day?date=YYYY-MM-DD` | The caller's tasks focused on that day, plus open tasks carried over from an earlier day; a waiting, done or cancelled task doesn't carry over (default: today in UTC; the UI sends the local date). Each carries `blocked_by`, as do the backlog and the calendar |
| GET | `/api/tasks/done-count?from=…&to=…` | How many of the caller's tasks were completed from `from` until before `to` (UTC timestamps, a day apart at most): My Day's "accomplished today". The browser sends its own midnights |
| GET | `/api/tasks/all` | Every open task of the caller, with its node's title (the My Day backlog) |
| POST | `/api/tasks` | Create a task on the Project its body names in `node_id`. A body that names none is refused (**422**): a task needs a Project, and loose input is a capture |
| PUT | `/api/tasks/reorder` | Set `sort_order` on several tasks; tasks the caller may not edit are skipped |
| GET | `/api/calendar?year=YYYY&month=M` | The tasks due in that month on nodes the caller owns or was given, whoever wrote them (the events' rule) |
| GET | `/api/dashboard/projects` | The caller's Projects with task counts (open, waiting, done, cancelled), project status, the current Brief and the top tasks still to do (open before waiting). Also `blocked_by` (the Project's own unmet dependencies) and `blocked_tasks` (its tasks still to do that wait for a task not done), both counted from what the caller can see. With `?today=YYYY-MM-DD` (the caller's own day), `next_milestone`: the project's earliest event labelled `milestone` on that day or later (`title`, `on_day`, `at_time`), else `null`; without it, always `null` |
| GET | `/api/dashboard/activity?since=&limit=` | Recent activity on the caller's nodes (the dashboard recap) |
| GET | `/api/dashboard/quiet` | The caller's **own** active, non-archived Projects with no touch (an edit, a note, a task, the Brief or an event, by anyone) for `after_days` (60), longest quiet first: `node_id`, `title`, `last_touch`, `brief_updated_at`. No admin bypass; not reachable with an API token |
| PUT | `/api/dashboard/quiet/{node_id}/keep` | Keep one of the caller's own Projects active: it leaves the review for another 60 days. Answers the review. Someone else's or a missing project is the same **404** |
| GET | `/api/review/kept-tasks` | The tasks the caller kept undated in the weekly review's sweep, and when (`task_id`, `kept_at`). Their own only; not reachable with an API token |
| PUT | `/api/review/kept-tasks/{task_id}` | Keep one of the caller's own tasks out of the sweep for 28 days. Answers the caller's keeps. Someone else's, a hidden, trashed or missing task is the same **404** |

### Focus

The caller's own Focus: private to each account, with no admin bypass.

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/focus` | The caller's Focus in their order: each entry (`node_id`, `why_now`, `added_at`) with the project's dashboard card, its `blocked_by` and `blocked_tasks` counted for the caller. Archived projects, and ones the caller can no longer view, are left out. `?today=YYYY-MM-DD` fills each card's `next_milestone`, as on the dashboard |
| GET | `/api/focus/{node_id}` | The caller's entry for that project, or `null` |
| PUT | `/api/focus/{node_id}` | Put a Project the caller can view in their Focus (last), or change its why-line. `why_now` absent keeps the why-line, `null` clears it, a string (one line, at most 200 characters) sets it. A project the caller can't see is a **404**, like one that doesn't exist; not a Project, or archived, is **422** |
| PUT | `/api/focus/{node_id}/why` | Body `{ "why_now": ... }`: change the why-line of a project that is in the caller's Focus (`null` or blank clears it). It never adds one: a project that isn't there is a **404** |
| PUT | `/api/focus/order` | Body `{ "node_ids": [...] }`: the caller's Focus in that order (at most 500). Ids that aren't in it are skipped; an entry left out (one the list doesn't show) keeps its place |
| DELETE | `/api/focus/{node_id}` | Take the project out of the caller's Focus. **204** whether or not it was there |

### Notes

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/nodes/{id}/notes` | List notes for a node (newest first). By each note's date: `dated_at` when its author gave it one, else `created_at`. Each carries `edited_at` (when its words last changed, or null) and, for the caller, `may_edit` and `may_remove` |
| POST | `/api/nodes/{id}/notes` | Append a note. An optional `dated_at` (RFC 3339) files it under the date it is about; a date in the future or before 1900 is a 422 |
| PATCH | `/api/notes/{id}` | Edit a note: its author only, while they may still edit its node. `dated_at` is its date: absent keeps it, null puts the note back to when it was written, a value sets it (the create's rule). `created_at` never changes; `edited_at` is set when the words change, not for a date |
| DELETE | `/api/notes/{id}` | Delete a note (soft delete — restorable for 30 days). The node's History says so (`note_deleted`), without the note's words |
| GET | `/api/notes/trash` | The caller's own deleted notes that they could restore, last deleted first (at most 200): `{notes, more}`, each note with its `node_title` and `deleted_at`. No token reaches it |
| POST | `/api/notes/feed` | Body `{node_id?, from?, to?, q?, sort?, page?, per_page?}`: the notes feed, filtered and sorted; `from`, `to` and the newest and oldest orders go by each note's date (`dated_at`, else `created_at`). `from` and `to` are a UTC day (`YYYY-MM-DD`, both included) or an instant (RFC 3339; `to` not included) |
| POST | `/api/notes/{id}/restore` | Un-delete a note (the undo toast and the Deleted notes page); History says so (`note_restored`) |
| POST | `/api/notes` | A note on the node named in the body (`node_id` required; every note has a node); takes `dated_at` too |
| GET | `/api/notes/feed` | Global notes feed (all accessible nodes, newest first; `sort=updated` is most recently edited first) |

### Captures

A capture is unclassified input waiting on the Captures wall
(`/tasks/captures`, ONTOLOGY §9.1; the Inbox until S4c, and `/tasks/inbox`
still redirects there).
Captures are owner-only: no other account, the admin included, can list or
change them. They are in backups, and not in search, export or webhooks.

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/captures` | The caller's captures, newest first |
| POST | `/api/captures` | Capture some text (`{body}`, up to 10,000 characters) |
| PATCH | `/api/captures/{id}` | Reword a capture |
| DELETE | `/api/captures/{id}` | Delete a capture (soft delete, restorable for 30 days) |
| POST | `/api/captures/{id}/restore` | Un-delete a capture (backs the Undo toast) |
| POST | `/api/captures/{id}/convert` | Turn a capture into exactly one thing, then delete it, in one transaction: `{"into":"node", node_type, title, body?, home?}`, `{"into":"note", node_id, body}`, `{"into":"task", node_id, title, due_date?, priority?}` (the node must be a Project). Needs editor rights on the node or home; answers `{"into", id, node_id?}`. Also `{"into":"event", title, on_day, at_time?, label?, body?, node_id?}`: an event, on a Project or an Area the caller edits or on no node |
| GET | `/api/events?from=&to=` | The caller's calendar between two days (`YYYY-MM-DD`, both included, at most 800 apart): their own events on no node and those on nodes they own or were given. `{ events, more }`, at most 500. An admin's is their own too |
| POST | `/api/events` | Create: `{ title, on_day, at_time?, label?, body?, node_id? }`. `node_id` must be a Project or an Area the caller edits (**403**, then **422** for another kind). The day and the time are stored as written, no time zone |
| GET | `/api/events/{id}` | One event with `node_title` and `may_edit`. On a node: for whoever can view the node. On no node: its author only, no admin access. Anyone else: **404**, as for a missing id |
| PUT / DELETE | `/api/events/{id}` | Replace (the whole event, its node included) or delete, for an editor of its node or the author of one on no node. PUT requires `expected_updated_at` (**412** if it changed). Moving it to another account's node needs the owner of the node it leaves; taking it off its node needs its author on their own node (**403**) |
| PUT / DELETE | `/api/events/{id}/people/{person_id}` | Name one of the caller's own People on an event they can see, or take one off. Answers the caller's people on it. Each account's are its own: nobody else is shown them, an admin included. Another account's person is a **404**, as a missing one; at most 20 per account per event (**422**) |
| PUT / DELETE | `/api/events/{id}/no-debrief-needed` | Mark a call "No debrief needed" for the caller alone, or take the mark off (**204**); the weekly review stops asking them. Reached like the event: a hidden one is the same **404** as a missing one. Every event answer carries `debriefed` (a live note on its node debriefs it) and the caller's own `no_debrief_needed`. Closed to API tokens |
| GET | `/api/nodes/{id}/events` | A node's events, for whoever can view the node (the newest 500 when there are more), with `may_add`: whether the caller may add one there |
| POST | `/api/inbox/quick` | Quick capture: `{title?, body?}` joined into one capture. A share from another app opens the capture box with its text; the app calls this when Capture is pressed |

### Editor prefs (per-user UI state)

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/editor-prefs` | The caller's saved per-item prefs (editor heights, note collapse state) |
| PUT | `/api/editor-prefs` | Save one item's prefs; only the fields sent (`height`, `collapsed`) change |
| PUT | `/api/editor-prefs/collapsed` | Collapse / expand up to 500 notes at once |

### Data health (#208)

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/data-health` | The caller's own data that breaks the data model (`docs/ONTOLOGY.md`), per rule: an exact count, the first 200 items, each naming only nodes the caller can read. Admins get their own data too (no bypass) |
| GET | `/api/admin/data-health` | Admin only: each rule's count across every account; counts only, never titles, ids or content |

### Permissions (standalone)

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/permissions` | List all grants for the caller (optionally filtered by `?node_id=`) |
| PUT | `/api/permissions/{id}` | Update role on an existing grant |
| DELETE | `/api/permissions/{id}` | Revoke a grant |

### Templates

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/templates` | List node templates (owner-scoped) |
| POST | `/api/templates` | Create a template |
| GET | `/api/templates/{id}` | Read one template |
| PUT | `/api/templates/{id}` | Update a template |
| DELETE | `/api/templates/{id}` | Delete a template |
| PUT | `/api/templates/{id}/set-default` | Make it the default for its node type |

### Favorites

| Method | Path | Description |
|--------|------|-------------|
| GET / POST | `/api/favorites` | The caller's sidebar favorites: list, or add one |
| DELETE | `/api/favorites/{id}` | Remove a favorite |
| GET | `/api/recent` | The caller's Recent list: the last 10 nodes opened or created that they can still open |
| PUT | `/api/recent/{node_id}` | Record that the caller opened a node (needs view rights); answers the list |
| POST | `/api/recent/seed` | Send a browser's old list once (`node_ids`, at most 10, newest first); answers the list |
| PATCH | `/api/favorites/reorder` | Save the favorites' order |

### Webhooks

| Method | Path | Description |
|--------|------|-------------|
| GET / POST | `/api/webhooks` | The caller's webhooks: list, or create one (URL, events, optional signing secret). At most 20 per account |
| PUT / DELETE | `/api/webhooks/{id}` | Change or delete one of the caller's webhooks |

### Export

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/export` | Download a ZIP of every node the caller can see (admins: all nodes), one Markdown file each |

### Admin (admin role required)

| Method | Path | Description |
|--------|------|-------------|
| GET | `/api/admin/users` | List users |
| POST | `/api/admin/users` | Create user |
| DELETE | `/api/admin/users/{id}` | Delete the account **and its data** (answers counts). Earlier backups keep the data until they are deleted: an admin's until removed by hand, automatic ones until they fall out of the newest 10 (or the number an admin chose) |
| GET | `/api/admin/users/{id}/deletion-preview` | What deleting the account would remove (counts only) |
| GET | `/api/admin/users/roles` | List available roles |
| PUT | `/api/admin/users/{id}/roles` | Set roles for a user (not your own admin role) |
| POST | `/api/admin/users/{id}/suspend` | Suspend: no sign-in, open sessions refused at once, data kept |
| POST | `/api/admin/users/{id}/reactivate` | Lift a suspension |
| GET / POST | `/api/admin/backups` | List backups, or create one (optional comment) |
| DELETE | `/api/admin/backups/{id}` | Delete a backup and its archive |
| GET / PUT | `/api/admin/backups/settings` | How many automatic backups are kept: `{automatic_kept, chosen, default_kept}`; PUT `{automatic_kept: 1..100 \| null}` (null: the default, 10). Applied by the next automatic backup |
| GET | `/api/admin/backups/{id}/download` | Download a backup's archive |
| GET | `/api/admin/backups/{id}/preview` | What restoring it would do: counts and warnings, nothing written |
| POST | `/api/admin/backups/{id}/restore` | Replace the live data with the backup's |
| GET | `/api/metrics` | Operational metrics snapshot: version, uptime, pool stats, row counts, request counts, and latency per route since start (`routes`: count, total, mean, p50, p95, p99, max). Shown on **Admin → Performance** (`/admin/performance`) |
| GET | `/api/admin/usage?days=N` | The anonymous usage counts of the last N days (1 to 400, default 90): pages opened, steps between pages, actions done, and calls made with API tokens by route and outcome. Shown on **Admin → Usage** (`/admin/usage`) |
| GET | `/api/metrics/db` | The database's 15 slowest statements by total time, from `pg_stat_statements` (`enabled: false` when it isn't preloaded or created). Reading and writing statements only, as Postgres normalised them (`$1` for every value), with comments stripped |

### API tokens (#412)

A person can make a **personal API token** on the **API tokens** page
(`/tokens`) for a script or an assistant. Send it as
`Authorization: Bearer et_pat_…`. A token acts as its owner **with no
role** (an admin's token is an ordinary account) and only on the routes
of its scopes; every other route answers 403.

On a Mac, `scripts/save-token.sh` saves a token to the Keychain. Install it
once with `install -m 755 scripts/save-token.sh /opt/homebrew/bin/save-token`.
After that, press Copy beside a new token and type `save-token claude` (saved
as `ember-trove-api-token`) or `save-token codex` (`ember-trove-codex`). It
refuses anything that isn't a token, checks it with the server, and refuses
one whose name doesn't start with "Claude" or "ChatGPT" to match the tool.
Then it saves the token and clears the clipboard. `TROVE_URL` names another
installation.

| Scope | Routes |
|-------|--------|
| `nodes:read` | `GET /api/nodes`, `/nodes/titles`, `/nodes/slug/{slug}`, `/nodes/{id}` and its `neighbors`, `backlinks`, `edges`, `blockers`, `home`, `tags`, `activity`, `versions`, `notes`, `tasks`, `brief`; `POST /api/search`, `/nodes/lookup`, `/nodes/resolve-titles`; `GET /api/graph`, `/api/tags` |
| `notes:write` | `POST /api/nodes/{id}/notes`, `POST /api/notes`: add a note to a node the owner may edit, under an earlier date with `dated_at` if wanted. Nothing can be changed or deleted. The note says "via API token" in History (the token's name to its author only) |
| `notes:edit` | `PATCH /api/notes/{id}` with `{"body", "expected_updated_at"}` and an optional `dated_at`: change the text, and the date, of a note the owner wrote, typed in the app or with a token, on a node the owner may still edit, at the version it read (the note's `updated_at`; none is a 422, a stale one a 412). Any other note answers 404, like a missing one. A colour is refused (422) and stays as it is. **A note has no versions**: the replaced words are gone. The note shows "edited" when its words changed, and its mark names the editing token. Its own scope, which no other implies; nothing is deleted. To read a note it needs `nodes:read` |
| `notes:delete` | `DELETE /api/notes/{id}?expected_updated_at=…`: delete a note the owner may delete in the app, typed there or written with a token (their own on a node they may edit, anyone's on a node they own), at the version it read (the note's `updated_at`; none is a 422, a stale one a 412). Any other note answers 404, like a missing one. The note goes to the trash and is removed for good after 30 days; until then its author can bring it back in the app, from Notes → Deleted notes. No token can restore one or list the trash. History says that a note was deleted with a token, and not what it said. Its own scope, which no other implies. To read a note it needs `nodes:read` |
| `nodes:write` | `PUT /api/nodes/{id}` with `{body, expected_updated_at}` only (anything else is 422; a stale version is 412), and `PUT /api/nodes/{id}/brief`, on a node the owner may edit. The old body stays in Versions, an old Brief goes to History; both writes are marked "via API token". `PUT /api/nodes/{id}/project-state {"state": "parked" \| "active"}` parks or re-opens a Project (a `PUT /api/nodes/{id}` that names `project_state` is 422). A `title` in that save needs `nodes:rename` too, and a `status` `nodes:publish`. No create or delete |
| `projects:close` | With `nodes:write`: `PUT /api/nodes/{id}/project-state {"state": "complete" \| "cancelled"}` closes a Project the owner may edit. **No confirmation**: what is still open under it closes too (open tasks cancelled, open sub-Projects closed), and re-opening brings none of it back. History marks it "via an API token" |
| `tasks:write` | `POST /api/nodes/{id}/tasks`, `POST /api/tasks`, `PATCH /api/tasks/{id}`: add a task to a Project the owner may edit, and change one. The fields are `title`, `status` (`open`, `waiting`, `done`, `cancelled`), `priority` (`low`, `medium`, `high`), `due_date` and `focus_date` (`YYYY-MM-DD`; `null` clears, in a `PATCH`) and `node_id` (a creation through `POST /api/tasks` names it). A task has no body. An unknown field is ignored, not refused: older open tabs still send one. Deleting a task is `tasks:delete`. No restore, reorder or dependency route |
| `tasks:delete` | `DELETE /api/tasks/{id}`: delete a task on a node the owner may edit, as in the app (204). Its own scope, which no other implies. No token restores a task and the app has no list of deleted ones: to put one back, add it again. Tasks that waited for it stop waiting. A task has no History: nothing on the Project records the delete. To find a task's id, `GET /api/nodes/{id}/tasks` (`nodes:read`). No restore, reorder or dependency route |
| `nodes:create` | `POST /api/nodes`: create a node; its Activity says "via an API token". No delete, and no rename or status change of an existing node |
| `edges:write` | `POST /api/edges`: link two nodes (a home included) under the app's rules. No convert; removing a link is `edges:delete` |
| `edges:delete` | `DELETE /api/edges/{id}`: remove a link the owner could remove in the app (one that starts at a node they may edit; a home or a `related_to` link from either end). Never a wiki link (422): it follows the text. To move a node to a new home, delete its `contains` link, then `POST /api/edges` the new one (`edges:write`). Its own scope, which no other implies. A link has no History: nothing records a removed one, so read it (`GET /api/nodes/{id}/edges`, `nodes:read`) before removing it. No convert, no home route, no bulk clear |
| `people:write` | `POST /api/people`, `POST /api/nodes/{id}/people`: add a person, put one on a node you own. A creation takes every field of the card (`company`, `position`, `emails`, `phones`, `addresses`, `notes`, `birthday {month, day, year?}`), so an import needs one call. No delete of a person, no change of a membership |
| `people:details` | `GET /api/people/{id}`: one person's whole card, with phones, postal addresses, birthday and notes. The list of cards (`/api/people`) stays closed: find the id with `people:read` |
| `people:edit` | `PATCH /api/people/{id} {expected_updated_at, …}`: change the fields it names. One left out stays; `null` clears it (not the name); a list given is the whole new list. The version is required (a stale one is 412), an unknown field is 422, and the answer is `{id, updated_at}` only. A person has no versions to go back to. The `PUT`, delete and merge stay closed |
| `events:read` | `GET /api/events?from=&to=`, `GET /api/events/{id}`, `GET /api/nodes/{id}/events` |
| `events:write` | `POST /api/events`, `PUT /api/events/{id}/people/{person_id}`. `POST /api/nodes/{id}/debrief {event_id, note, today}` writes the debrief of a call on that Project: the event then reads `debriefed`, and the note is marked "via API token". `we_owe` and `they_owe` in it also need `tasks:write`; a `brief` is refused (use its own route). `PUT` / `DELETE /api/events/{id}/no-debrief-needed` sets or clears that mark. No change or delete of an event |
| `files:read` | `GET /api/nodes/{id}/attachments`, `GET /api/attachments/{id}/download`: the files of a node the owner may read |
| `files:write` | `POST /api/nodes/{id}/attachments` (multipart, one `file` field): attach a file of up to **50 MB**, the app's own limit, to a node the owner may edit. It doesn't open reading (`files:read`) or deleting (`files:delete`) |
| `files:delete` | `DELETE /api/attachments/{id}`: delete a file from a node the owner may edit. **It can't be undone**: there is no trash for files. Its own scope, which no other implies; Activity says "via an API token". It doesn't open reading: a file's id comes from `files:read` |
| `versions:delete` | `DELETE /api/nodes/{id}/versions/{vid}` and `DELETE /api/nodes/{id}/versions?through={vid}`: delete saved versions of a node the account **owns** (an editor's rights are not enough), never the current text. **It can't be undone.** Its own scope, which no other implies; with `nodes:write` it can replace a body and leave no way back, so give it only to a token that cleans up. Activity says how many went, "via an API token". Reading the versions needs `nodes:read` |
| `nodes:rename` | With `nodes:write`: `PUT /api/nodes/{id}` may carry `title` (alone, or with `body`), still with `expected_updated_at`. A title has no versions: Activity keeps the old one in a `renamed` line marked "via an API token", written with the rename or not at all. `[[links]]` to the old title stop leading to the node, as after a rename in the app |
| `nodes:publish` | With `nodes:write`: `PUT /api/nodes/{id}` may carry `status`, `"draft"` or `"published"` (alone, or with `body`), still with `expected_updated_at`. Both are labels and change nobody's access. `"archived"` is a 422: it hides a node from every list, so it stays in the app. Setting an archived node to draft or published brings it back to the lists. History says the change was made "via an API token" |
| `people:read` | `GET /api/people/directory`, `POST /api/people/directory/search {q}`, `GET /api/people/directory/{id}`, and `GET /api/nodes/{id}/people` (who is on a node, by name and role only, for any node the account can read): each person's name, company line, position and email addresses, to match a name or an address. Never phones, postal addresses, birthdays or notes; the search never matches a phone. `/api/people` itself stays closed, and its 403 names these three routes |
| `favorites:write` | `GET /api/favorites`, `POST /api/favorites {node_id, label}`, `DELETE /api/favorites/{id}`, `PATCH /api/favorites/reorder {ids}`: the account's sidebar Favorites, **node favorites only**. A token's list leaves the web links out, adding a link is 422, removing one is the same 404 as a missing favorite, and a reorder names each node favorite once (the links keep their places). The node-wide pin (`PUT /api/nodes/{id}/pin`) stays closed to every token |
| `tags:write` | `POST /api/tags {name, color}`, `POST /api/nodes/{id}/tags/{tag_id}`, `DELETE /api/nodes/{id}/tags/{tag_id}`: create a tag, and put one of the account's own tags on a node it may edit or take it off. Someone else's tag comes off only a node the account owns; elsewhere it is the same 404 as a missing tag. Activity says the token did it. An account holds at most 1,000 tags (a create past that is 422). No token renames or deletes a tag (a delete takes it off every node), and reading the tags (`GET /api/tags`, `GET /api/nodes/{id}/tags`) needs `nodes:read` |

**Recording a call** (#453): a call is an event on its Project. With
`events:write`, `POST /api/events` with `{"node_id": <project>, "title":
…, "label": "call", "on_day": "YYYY-MM-DD", "at_time": "HH:MM"}`, then
`PUT /api/events/{id}/people/{person_id}` for each of the caller's People
on it (ids from `people:read`'s directory). It shows on My Day's Agenda
for today and the next three working days, with a link to the Project's
prep sheet, and in History once its day has passed. Trove reads no
calendar: the caller decides what to record.

Every error is JSON, `{"error": "…"}`; a request the API can't read
(a missing query field, a wrong JSON field, an id that isn't one) says
what is wrong, with a 400 or a 422. A refused token answers 401 with `token_invalid`, `token_expired` or
`token_revoked`. Tokens expire after 7, 30 or 90 days; at most 10 are
active per account. Only the SHA-256 of the secret is stored, and the
secret is shown once. Tokens are managed with a session only:

| Method | Path | Description |
|--------|------|-------------|
| GET / POST | `/api/tokens` | The caller's tokens (never a secret), or make one `{name, note?, scopes, days}`; the answer holds the secret once |
| GET | `/api/tokens/{id}` | One token |
| POST | `/api/tokens/{id}/revoke` | Revoke it (instant) |
| POST | `/api/tokens/revoke-all` | Revoke every active token of the caller |
| DELETE | `/api/tokens/{id}` | Delete the record of a revoked or expired token |
| POST | `/api/tokens/{id}/renew` | `{days, scopes?}`: a new secret for an active or expired token, with its name and note, and its scopes unless `scopes` names others (the only way to change a token's scopes); the old one is revoked at once. The answer holds the new secret once. A revoked token is not renewed (422) |

One route answers a **token's** call instead, whatever its scopes: `GET /api/tokens/current`, the calling token's own name, prefix, scopes, `expires_at`, `days_left` and `renew_soon` (under 7 days left). It shows no note, no last call and no other token; with a session it is 404.

### Usage counters

The app counts, per day, how often each page is opened (by its route:
`/nodes/:id` is "Node", whichever node), which page leads to which, and a
short list of actions (a note added, a task done, a palette command, a
shortcut…). The browser sends the counts about once a minute and when the
page is hidden, to `POST /api/usage` (any signed-in person; the body is at
most 16 KiB and unknown names are dropped). **Nothing else is recorded**: no
account, no time of day, no id, no title, nothing typed. On an installation
with one person the daily counts are that person's: they say how often a
page was opened on a day, never what was on it. Two small tables
(`usage_daily`, `usage_paths`) keep 400 days; the daily sweep deletes older
days. They are installation statistics, so they are in no backup and no
account purge. The list of names is `common::usage`.

Calls made with personal API tokens (#470) are counted by the API itself,
per day, by the route's pattern in the token scope table (`PUT
/nodes/{id}`, whichever node; a route no scope opens is "closed") and by
outcome: ok (2xx), refused (4xx) or failed (5xx). The same rule applies: no
token, account, id, path or time of day. They are held in memory and
written once a minute, so a restart can lose up to a minute of them; a
browser can't send them. **Admin → Usage** lists them under "API calls
with tokens".

What a token did is counted too, under the same names as the app's own
actions (stored as `token_action:<action>`: a note added, a task done, a
node saved, a Project parked, a debrief…), once per successful call.
**Admin → Usage** shows each action as one row, "In the app" beside "With a
token", so work done through an agent can be compared with work done by
hand. An action no token route does shows a dash. Above the tables the
page reads the counts over time: actions per week from each side, the days
of use, and each feature with when it was last used ("quiet" after 30
days). The report's `daily` series and its `today` are the database's own
days (UTC), like every count. Counts from before
2026-12-21 hold no token actions, and their token calls are all "closed" (the
route was not recognised behind the `/api` prefix).

### Automatic backups

An app backup is made **after every deploy** (the release workflow) and
**every day** at 07:43 UTC (`.github/workflows/backup.yml`). Both run
`deploy/app-backup.sh` on the host over SSH, which runs a command the API
binary has instead of serving:

```bash
docker exec deploy-api-1 ember-trove-api backup create --comment "Daily"
```

- It's the same backup as **Admin → Backup → Create**, listed there with an
  **Automatic** badge, and it restores the same way.
- A backup is one read-only snapshot of every account's data: nodes and
  everything on them, captures, people, templates, saved searches, editor
  sizes and webhooks, plus each attachment's file.
  - **Not in it:** webhook addresses and signing secrets (a restored
    webhook keeps them if it still exists; otherwise it comes back
    switched off, and its owner enters them again), the trash
    (deleted items kept 30 days for Undo), sessions, and the list of
    suspended accounts, which a restore never changes.
- Only the **newest 10 automatic backups** are kept, daily and after-deploy
  together (about ten days); each run deletes older ones (archive and row).
  An admin can choose another number, from 1 to 100, under **Admin →
  Backup → Automatic backups** (or go back to the default). It applies at
  the next automatic backup, never on save. Backups an admin makes are
  never deleted this way.
- The schedule is a GitHub Actions workflow, not the host's crontab: a
  failed backup turns the run red and GitHub emails the maintainer. Run it
  by hand from **Actions → Daily Backup → Run workflow**. (The old nightly
  `pg_dump` cron, `deploy/backup.sh`, never ran: its log path wasn't
  writable. It was removed on 2026-11-02.)
- It needs no sign-in: running it takes a shell on the server, which already
  has the database and storage credentials. Nothing new listens on the
  network.
- The Actions log is public, so the script echoes only the summary
  (backup id and counts). The command's full output stays on the server in
  `~/ember-trove-backups.log` (owner-only). In command mode the binary logs
  errors only and skips OIDC discovery.
- If storage refuses to delete an old archive, its key goes to the
  `object_deletions` queue, which the daily task retries, so no archive
  outlives its row unnoticed.

### Rotating the data key

`DATA_KEY` encrypts companies' account numbers. Never just replace it:
numbers stored under the old key would become unreadable. Rotate instead.
At no point is a number unreadable in the app.

1. **Snapshot the server** and make sure you hold a copy of the current
   key.
2. In `deploy/.env.prod`, move the current key to `DATA_KEY_PREVIOUS` and
   put a new one (`openssl rand -hex 32`) in `DATA_KEY`. **Keep a copy of
   the new key** off the machine. Then recreate the API:

   ```bash
   docker compose -f deploy/docker-compose.prod.yml --env-file deploy/.env.prod up -d --force-recreate api
   ```

   The app now reads numbers made with either key and writes with the new
   one.
3. Re-encrypt, then check:

   ```bash
   docker exec deploy-api-1 ember-trove-api data-key rotate
   docker exec deploy-api-1 ember-trove-api data-key status
   ```

   `rotate` prints counts only. It writes a row only if it still holds
   what was read, so a number edited meanwhile is left to that edit; run it
   again until `status` says `0 under the previous key`. It fails, and
   keeps the row, for a number the previous key can't open.
4. Empty `DATA_KEY_PREVIOUS` and recreate the API again.

Backups made before the rotation hold numbers under the old key. A
restore of one shows them as unreadable (the preview counts them) until
the old key is put back in `DATA_KEY_PREVIOUS` and `data-key rotate` is
run once more. So keep the old key as long as you keep those backups.

---

## Domain Model

### Node Types

| Type | Description |
|------|-------------|
| `article` | Long-form writing: an essay, a write-up, documentation |
| `project` | Active initiative with tasks and references |
| `area` | Sphere of responsibility (ongoing) |
| `reference` | Material you keep and cite: a paper, bookmark, asset or external source. (Resource merged into it in 3.0.0.) |

### Edge Types

| Type | Meaning | Graph style |
|------|---------|-------------|
| `references` | Node A cites / links to Node B | Amber, solid |
| `contains` | Node A structurally contains Node B | Green, solid, thicker |
| `related_to` | Bidirectional semantic relationship | Purple, dashed |
| `depends_on` | Node A requires Node B | Orange, dotted |
| `derived_from` | Node A was derived from Node B | Pink, long-dash |
| `wiki_link` | Auto-created from `[[title]]` syntax in body | Blue, short-dash |

`POST /api/edges` enforces the data model's edge rules (`docs/ONTOLOGY.md`
§6, §14). Each refusal is a 422 with the reason, and no message names a
node:
- `wiki_link` is never created by hand;
- a node has at most one `contains` home (the database enforces it since
  migration 042), and adding one needs edit rights on both nodes. A node's
  page sets its home directly (`PUT /api/nodes/{id}/home`);
- an Area holds Areas, Projects and Articles, a Project holds
  sub-Projects, and a Reference is never contained;
- nothing `depends_on` an Area;
- `contains`, `depends_on` and `derived_from` can't form a loop;
- `related_to` has no direction: it is stored once per pair (the reverse
  is a 409 duplicate), and an editor of either end may delete it.

Data from before these rules stays as it is; the Data health page lists it,
with fix buttons. `POST /api/edges/{id}/convert` turns a link into a
`references` or `related_to` link in one step. The caller must be allowed
to delete the old link and to create the new one; a `related_to` runs from
whichever end they edit.

### Node Statuses

| Status | Meaning |
|--------|---------|
| `draft` | Work in progress, not yet published |
| `published` | Visible in published-only search/filter |
| `archived` | Hidden from default list; accessible by direct link |

### Permission Roles

| Role | Permissions |
|------|-------------|
| `viewer` | Read node and all sub-resources |
| `editor` | Read + write node, notes, tasks, tags, edges |
| `owner` | Full access including invite, pin, delete, and share |

Nodes are **private by default** — only the creating user can see a node until they explicitly grant access. The `POST /api/nodes/{id}/invite` endpoint looks up the Cognito account for the email and grants it the specified role. An address with no account is refused; an admin's invite creates the account first. Revoking a grant ends all of that person's access to the node, including to the notes and tasks they wrote on it, which stay with the node.

---

## Keyboard Shortcuts

| Key | Action |
|-----|--------|
| `n` | Quick capture (lands on the Captures wall) |
| `g` | Go to graph view |
| `/` or Ctrl/Cmd+K | Open the command palette (search and commands) |
| `d` | Duplicate the open node |
| `?` | Toggle keyboard shortcuts help overlay |
| `Esc` | Back to node list / close modal |

On the Captures wall: `j`/`k` or the arrows move across the cards, `Enter` or
`c` converts the focused capture, `e` edits it, `d` deletes it (Undo in the
toast), `Esc` drops the focus. They do nothing while a dialog is open.

---

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## Changelog

See [CHANGELOG.md](CHANGELOG.md).

## License

MIT — see [LICENSE](LICENSE).
