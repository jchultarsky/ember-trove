# Changelog

All notable changes to Ember Trove are documented in this file.
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.0.0/).
Versioning follows [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- **An API token can delete a task, with the new `tasks:delete` scope**
  (#572). `DELETE /api/tasks/{id}` was closed to every token, so an
  automation that made tasks for a plan could only cancel them when the
  plan changed. A token with `tasks:delete` deletes a task on a node its
  owner may edit, as the app does. No migration.

### Security

- **`tasks:delete` is its own scope, and no other scope brings it.**
  `tasks:write` still only adds and changes, so no token made before this
  release can delete a task: it is given at creation or at a renewal. The
  scope opens the one route, under the app's own rule (an editor of the
  task's node; a task on a node the owner can't see reads as missing).
  Restore, reorder and the dependency routes stay closed to tokens. The
  app has no list of deleted tasks and a task has no History, so a leaked
  token with this scope can delete tasks that then have to be added again.

## [4.14.0] - 2026-12-30

An API token can remove a link, and the libraries are up to date. No migration.

### Added

- **An API token can remove a link, with the new `edges:delete` scope**
  (#567). `DELETE /api/edges/{id}` was closed to every token, so a node
  that already had a home could not be moved through the API: the second
  home is refused, and the first could not be taken away. A token with
  `edges:delete` removes a link its owner could remove in the app, then
  `edges:write` gives the node its new home. No migration.

### Security

- **`edges:delete` is its own scope, and no other scope brings it.**
  `edges:write` still only creates, so no token made before this release
  can remove a link. The scope opens the one route, under the app's own
  rules: the owner must edit the link's source (either end for a home or a
  "related to" link), a wiki link is never removed by hand, and a link
  between nodes the owner can't see reads as missing. Converting a link,
  the home route and the bulk "links not shown" clear stay closed to
  tokens. A link has no History, so a removed link leaves no line on the
  node: a leaked token with this scope can take links away, and they have
  to be made again.

### Tooling

- Library updates: tokio 1.55, uuid 1.30, axum-extra 0.12.7, thiserror
  2.0.24, zip 9.10 and three AWS SDK crates (#560).
- The local and e2e stacks run SeaweedFS 4.59 and a newer build of Keycloak
  26.8; the e2e suite runs Playwright 1.66.1 in its matching image; CI's
  `install-action` is 2.91.7 (#529, #531, #551, #552).

## [4.13.1] - 2026-12-27

Links out of Trove no longer tell the other site where you came from. No migration.

### Security

- **Trove no longer tells other sites its address.** The `Referrer-Policy`
  header is now `same-origin` (it was `strict-origin-when-cross-origin`), so
  a link to another site carries no `Referer`. A favorite web link also opens
  with `noopener,noreferrer`, as Trove's other links do: it was the one way
  out that sent the address and gave the opened page a handle on the Trove
  tab. Some sites refuse a visit that names a site they don't know: a
  firewall's admin page opened from a favorite did.

## [4.13.0] - 2026-12-27

The sidebar says "My Day" instead of "Tasks". No migration.

### Changed

- **"Tasks" in the sidebar is now "My Day", and its first tab is "Today"**
  (owner decision, 2026-12-27). The entry always opened My Day, and nothing
  behind it listed every task. Captures and Calendar are still its other two
  tabs, and no address changed: bookmarks and installed shortcuts work.

## [4.12.0] - 2026-12-27

My Day counts the tasks you accomplished today. No migration.

### Added

- **My Day says how many tasks you accomplished today.** The line in the
  header ("5 tasks accomplished today") counts every task of yours completed
  since midnight by your own clock: on My Day or not, ticked in the app or by
  an API token. Reopening a task takes it off the count, and with none
  finished yet the line is not there. "X / Y done" beside it is still about
  the tasks marked for today. New read: `GET /api/tasks/done-count`. No
  migration.

## [4.11.0] - 2026-12-26

Saved versions of a node can be deleted for good. No migration.

### Added

- **Saved versions can be deleted** (owner decision, 2026-12-25). Text taken
  out of a node, an old password for example, stayed readable in its
  Versions section with no way to remove it. The node's owner can now delete
  one version, or all the old ones in one step. The text is removed from the
  database, not hidden, and can't be brought back. The node's current text
  can't be deleted this way. Activity says how many versions were deleted
  and by whom, never what they said. No migration.
- Versions show their text, so you can tell which one to restore or delete,
  and "Show older versions" reaches all of them. The section stopped at the
  newest 20.
- **API tokens can delete saved versions** with the new scope
  `versions:delete`, on a node their owner owns:
  `DELETE /api/nodes/{id}/versions/{version_id}` for one, and
  `DELETE /api/nodes/{id}/versions?through={version_id}` for that one and
  every older one. No existing token gains it: tick it on a new token or at a
  renewal.

### Security

- `versions:delete` is implied by no other scope. Versions are the way back
  from what a `nodes:write` token does to a body, so a token that holds both
  can change a text beyond recovery.
- The browser no longer keeps a copy of a node's versions for offline
  reading, and drops the copies it had: a deleted version must not live on
  in a cache.

### Known limits

- Deleting a version reaches only that node's versions. The same words can
  remain in a copy of the node, a template, a note, a replaced Brief in
  History, and in backups and snapshots made before the delete.

### Tooling

- `save-token` takes the tool's name: `save-token claude` or `save-token
  codex`. Alone it saves nothing, and it refuses a token whose name belongs
  to the other tool.

## [4.10.0] - 2026-12-24

The API tokens page sets old tokens apart from active ones. No migration.

### Changed

- The API tokens page lists active tokens first. Expired and revoked ones
  are in their own group below, so a renewal's old record no longer sits
  among the tokens that work. A revoked token no longer says how many
  days it has left.

## [4.9.0] - 2026-12-24

The API tokens page leads with your tokens. No migration.

### Changed

- The API tokens page leads with your tokens. The form for a new one opens
  from a "New token" button at the top, and Cancel or Escape closes it.

### Tooling

- `scripts/save-token.sh` saves an API token from the clipboard to the macOS
  Keychain, after checking it with the server. A wrong clipboard never
  replaces a working token, and the secret is never shown.

## [4.8.0] - 2026-12-24

A permission that lets an API token set a node to Draft or Published. No
migration.

### Added

- **API tokens can set a node to Draft or Published** (owner decision,
  2026-12-24). With `nodes:write` and the new scope `nodes:publish`,
  `PUT /api/nodes/{id}` may carry `status` as `draft` or `published`, alone
  or with the body, at the version that was read. History says the change
  was made via an API token. Archiving stays in the app (422), because an
  archived node is hidden from every list. Neither label changes who can
  see a node. No existing token gains the scope: tick it on a new token or
  at a renewal. No migration.

### Security

- `nodes:publish` is implied by no other scope and opens no route alone. A
  refusal for its absence is decided from the token's scopes and the
  request, so it says nothing about the node.

## [4.7.0] - 2026-12-23

A page to restore your deleted notes from, and a line in History when a
note is deleted or brought back. No migration.

### Added

- **Deleted notes** (owner decision, 2026-12-23). A page, reached from the
  Notes page's header, lists your own notes in the trash with when each was
  deleted and how long it is kept, and restores one with a press. Until now
  the only way back in the app was the Undo message. It lists the notes you
  wrote and could still restore; one that a node's owner deleted is in its
  author's list. In the API it is `GET /api/notes/trash`. No migration.

### Changed

- **History says when a note was deleted, and when one was brought back**
  (owner decision, 2026-12-23; it reverses the rule that a note's delete is
  logged nowhere). The line gives who, when and the date the note stood at,
  and says when it was done with an API token. Deletes from before this
  release have no line. Writing and editing a note still add none.

### Security

- The History line of a deleted note never holds its words: everyone who can
  open the node reads that line. It is written in one transaction with the
  delete, so a token can't delete a note without a trace. The list of
  deleted notes is the caller's own, for an admin too, and no API token
  reaches it.
- `ammonia`, which sanitizes rendered Markdown, is 4.2.7 (RUSTSEC-2026-0716,
  published 2026-12-22). The app was not exposed: the flaw needs the `math`
  and `set` tags allowed, and no renderer allows either.

## [4.6.0] - 2026-12-23

A note can carry the date it is about, and an API token can delete a note
and correct any note its owner wrote. One migration (083), which adds a
column and changes no note.

### Added

- **API tokens can delete a note** (owner decision, 2026-12-23). A new
  scope, `notes:delete`, opens `DELETE /api/notes/{id}` to a token for any
  note its owner may delete in the app, typed there or written with a
  token: the owner writes through an assistant, so who typed a note says
  nothing about whose it is. The request carries the note's `updated_at`
  as read, as `?expected_updated_at=` (422 without it, 412 when the note
  changed since), so a token never deletes words it has not seen. The note
  goes to the trash for 30 days, as a delete in the app does; no token can
  restore it, and nothing in History says it was there. No other scope
  implies this one and no existing token holds it: tick it on a new token
  or at a renewal. A session's delete is unchanged. No migration.
- **A note can carry a date of its own** (owner decision, 2026-12-23;
  migration 083, backup format 29). Something remembered late is filed when
  it took place: set the date when adding or editing a note in History, or
  when adding one on the Notes page. The note takes its place there, in
  History and in the Notes feed (its order and its date filter). When it
  was written is kept, and a dated note says "added <day>" to every reader.
  A date is never in the future (that is an event) nor before 1900, and
  setting one is not an edit of the words: no "edited" mark. In the API it
  is `dated_at` on `POST /api/notes`, `POST /api/nodes/{id}/notes` and
  `PATCH /api/notes/{id}` (absent keeps it, null clears it), with a token
  too (`notes:write` to add, `notes:edit` to correct). The migration
  changes no note. An older release refuses a format 29 archive.

### Changed

- **`notes:edit` corrects any note its owner wrote** (owner decision,
  2026-12-23), typed in the app or written with a token; until now only
  the latter. The version stays required, the colour stays closed, and an
  edited note names the token in its mark. **A token that already holds
  `notes:edit` gains this** without a renewal. It was the only token rule
  that asked how the content was written.

### Fixed

- The Notes page's From and To dates are the reader's own days. They were
  read as UTC days, so a note written late in the evening was missing from
  its own day. `POST /api/notes/feed` takes an instant (RFC 3339) in `from`
  and `to` as well as a day; a plain day still means a UTC day.

### Security

- `notes:delete` is deny-by-default like every scope, and a token has no
  role, so an admin's token deletes only as an ordinary account. The
  rights check and the version are in the one statement that writes, the
  same one a session's delete uses. **The tradeoff taken**: a leaked token
  with this scope can delete hand-typed notes too, and once 30 days have
  passed they are gone. With `notes:edit` it can overwrite them, and a
  note has no versions: those words are gone at once.
- Only a note's author, while they may still edit its node, sets its date:
  it is written by the same statement, under the same check, as the words.
  On a shared node the "added" day shows that a note was filed back, so
  nobody slips a line into the past unseen. A restore leaves out a date the
  API would refuse.

## [4.5.1] - 2026-12-22

No change to the app. A release now waits for CI, the scripts and workflows
are linted, and every image is named by digest. No migration; the deploy
recreates the database's container on the current `postgres:16-alpine`.

### Security

- **Every image is named by digest** (owner decision, 2026-12-22): the
  Dockerfiles' bases (`rust`, `debian:trixie-slim`,
  `nginx-unprivileged:alpine`) and the compose files' images (Postgres,
  the proxy's nginx, SeaweedFS, Keycloak), each as `tag@sha256:…`. A build
  is the same base every time, a changed upstream image can't arrive
  unseen, and a newer one is a Dependabot PR that CI builds and tests.
  The tradeoff: a base image's security patches no longer arrive by
  themselves with the next build; they wait for that PR to be merged and a
  release to be cut.
- Production's Postgres image had never been re-pulled: it ran the build
  of February 2026 (16.13). The pin names the current `16-alpine`, so the
  next deploy recreates the database's container on it (a restart of a few
  seconds). **Take the VM snapshot before that release.**

### Tooling

- **CI lints the shell scripts and the workflow files** (owner decision,
  2026-12-22). A new job runs `scripts/lint-scripts.sh`: shellcheck over
  every tracked shell script and the git hooks, and actionlint over
  `.github/workflows/`, both from images pinned by digest. Until now a
  mistake in `release.yml` or `app-backup.sh` showed only when the release
  or the backup failed. The existing files passed as they were. Run it
  locally with Docker: `./scripts/lint-scripts.sh`.
- **A release waits for CI** (owner decision, 2026-12-22: a reliable
  release over a fast one). The Release workflow's first job waits for the
  CI run on the tagged commit and passes only if it passed
  (`scripts/wait-for-ci.sh`); the GitHub Release, the "Shipped in" comments,
  the images and the deploy all hang on it. Before, a tag push started both
  workflows at once and production was updated about ten minutes ahead of
  the tests' result. A release now takes about as long as CI plus the
  build. It fails closed: no CI run for the commit, a failed one, or one
  that does not finish in 90 minutes stops the release.

## [4.5.0] - 2026-12-22

My Day is one list of what to do next: the Agenda. No migration.

### Changed

- **My Day is one list of what to do next** (owner decisions,
  2026-12-22). The Agenda is now the page's main list: overdue tasks
  first, then Today (every task marked for today whatever its due date,
  tasks due today, and today's events), then each of the next three
  working days (it was two). Every task on it is a full row: tick it,
  mark it for today or take it off, edit it. The separate "Today" zone
  and the folding Overdue section are gone, since the Agenda holds both;
  Decisions stay pinned above, and the Backlog below holds everything
  else. Dropping a task on the Agenda marks it for today.

## [4.4.0] - 2026-12-22

A usage report over time, a token scope to correct a token-written note,
and an Agenda that lists a task on its due day and says when it has
nothing. No migration.

### Fixed

- My Day's Agenda lists a task on the day it is due. A task due today
  that was not in the focus list was shown nowhere above the Backlog: the
  Agenda listed it under "Tomorrow" the day before and dropped it on the
  day itself.

### Changed

- My Day's Agenda stays on screen when it has nothing to list and says
  how far it looked ("Nothing on the agenda through Thursday."). It used
  to disappear, which read as broken the morning after its only tasks
  came due. It is still not shown while loading, or when the tasks could
  not be read.

### Added

- **Admin → Usage is a report over time.** Above the tables it now shows
  three views of the same anonymous counts: actions each week done in the
  app beside those done with an API token; the days of the window on which
  the app and a token were used; and every feature by purpose (journal,
  planning, readiness, people, finding things) with how often it was used
  from each side, on how many days, and when last. A feature not used in
  the window, or not for 30 days, is marked quiet. `GET /api/admin/usage`
  answers the window day by day for it (`today`, `daily`), still names and
  counts only; a day's token calls are one row.

- **API tokens can correct a note** (#520, owner decision 2026-12-21). A
  new scope, `notes:edit`, opens `PATCH /api/notes/{id}` to a token for
  the text of a note that was written with a token, on a node its owner
  may still edit. The request carries the note's `updated_at` as read
  (422 without it, 412 when the note changed since), so a token never
  writes over an edit it has not seen. A note typed in the app is never
  changed by a token: it answers 404, like a missing one. The colour
  stays, and a request that sends one is refused. The note shows
  "edited" and its mark names the editing token. A note has no versions,
  so the replaced words are gone; that is why it is a scope of its own
  that no other implies and no existing token holds. A token still
  deletes no note. No migration.

### Security

- `notes:edit` (#520) is deny-by-default like every scope: the rights
  check, "written with a token" and the version are all in the one
  statement that writes, and a changed version is told apart from a
  missing note only for a note the caller could have corrected.

## [4.3.0] - 2026-12-21

The usage counts see what an agent does through the API: token calls are
counted by route again, and what a token did is counted under the app's own
action names and shown beside the app's count. No migration.

### Fixed

- Usage: a call made with an API token is counted under its route. Every
  such call was counted as `closed` in production, because the counter
  compared the matched route with its `/api` prefix while the scope gate
  compared it without. Counts stored before this stay `closed`: they hold
  no route to re-attribute.

### Added

- Usage counts what an API token did under the same names as the app's
  own actions (a note added, a task done, a node saved, a Project parked,
  a debrief…), once per successful call. Admin → Usage shows each action
  as one row, "In the app" beside "With a token", so work done through an
  agent can be compared with work done by hand. Still names only: no
  token, no id, no account. An action no token route does shows a dash,
  not a zero.

### Changed

- Usage counts three more pages (the weekly review, the prep sheet and
  Vaults, which were all "other") and four more actions: a Project parked,
  a debrief saved, who a Waiting task waits on set, and a task marked
  "Decision needed". Names only, as before: no id, no text, no account.

### Tooling

- The e2e birthday privacy test compares the sharee's whole answer instead
  of searching its text for the birth year: the fixture's name holds a
  timestamp, and the search misfired while its digits held "1815"
  (2026-12-19, a red CI run on `develop`).

## [4.2.0] - 2026-12-19

API tokens can delete a file and rename a node, each with a scope of its
own, and a token uploads up to the app's 50 MB. No migration.

### Added

- **API tokens can delete a file** (#517). A new scope, `files:delete`,
  opens `DELETE /api/attachments/{id}` under the app's own checks (an
  editor of the file's node). It is a scope of its own that no other
  implies, because the delete can't be undone: there is no trash for
  files. Activity says who deleted which file, and "via an API token"
  when a token did; a delete in the app is now in Activity too. The line
  is written with the delete or the delete is not made.
- **API tokens can rename a node** (#517). With `nodes:write` and the new
  scope `nodes:rename`, `PUT /api/nodes/{id}` may carry a `title`, alone
  or with the body, still at the version that was read. A title has no
  versions, so Activity keeps the old one in a "renamed" line, written
  with the rename or not at all. There is no `PATCH /api/nodes/{id}`.
  Neither scope is given to an existing token: each is ticked at a create
  or a renewal.

### Security

- **A token's upload limit is the app's 50 MB** (#517, owner decision
  2026-12-19); it was 10 MB. The tradeoff: a leaked `files:write` token
  can fill storage five times faster. `files:write` stays a scope nothing
  else implies, and the file is still cut off while it is read.
- `files:delete` and `nodes:rename` widen what a token can do in the two
  directions the scopes had avoided: destroying, and a change with no
  version to go back to. Both are off unless chosen; the first is marked
  in Activity, the second keeps the old title there.

## [4.1.0] - 2026-12-19

API tokens can tag, taking a tag off a node follows whose tag it is, and an
account's tags have a bound. No migration.

### Added

- **API tokens can tag** (#507). A new scope, `tags:write`, opens
  `POST /api/tags`, and `POST` and `DELETE /api/nodes/{id}/tags/{tag_id}`:
  create a tag, and put one of your own tags on a node you can edit or take
  it off. Each is the app's own route with its own checks; Activity says
  "via an API token". No token renames or deletes a tag, and reading the
  tags stays with `nodes:read`. An existing token gets the scope by a
  renewal, as for every scope.

### Changed

- **Taking a tag off a node** follows whose tag it is (#507): you take off
  your own tags from a node you can edit, and any tag from a node you own.
  An editor of a node shared with them could take off its owner's tags
  before; now that tag's remove button is not shown to them. A node's
  owner still clears a tag a co-editor put there.

### Fixed

- `GET /api/nodes/{id}` gave `edge_count: 0` whatever links the node had
  (#507): only the node list filled it. It is now the list's number: every
  link, wiki links included, whose other end the reader can see.

### Security

- `tags:write` is a scope of its own and no other scope implies it. A
  token's tag is its owner's (a token has no admin role), someone else's
  tag still reads as a missing one, and a tag's rename and delete stay
  closed to every token (#507).
- `DELETE /api/nodes/{id}/tags/{tag_id}` checked only that the caller may
  edit the node, so an editor of a shared node could take off a tag that
  belongs to another account, and `tags:write` would have let a token do
  the same. It now holds the rule attaching has: a tag that isn't the
  caller's answers like one that doesn't exist, unless the caller owns the
  node (#507, found in the review of #509).
- An account holds at most 1,000 tags (#507). The tag list and every tag
  picker read all of an account's tags, and a token can create tags but
  never delete one, so a leaked `tags:write` token could have filled the
  list without end. A create at the bound is a 422; a restore still brings
  back what its archive holds.

### Tooling

- The local and e2e stacks run SeaweedFS 4.58 and Keycloak 26.8, and the
  e2e suite Playwright 1.66.0 in its matching image (#514 to #516).

## [4.0.2] - 2026-12-19

Workflow and library housekeeping. Nothing changes in the app itself, and
there is no migration.

### Changed

- Dependencies: the AWS SDK crates for S3, Cognito and SES with their
  runtime crates, `tracing` 0.1.45 and `tar` 0.4.47.

### Security

- The release workflow's jobs each get only the permissions they use. Every
  job used to hold `contents: write` and `packages: write`, the deploy job
  included, and that job passes its token to the production server for
  `docker login`. Now the workflow grants nothing by default: the release
  job may write contents, the build job may push packages, and the deploy
  job may only read packages. The token is GitHub's short-lived one and
  ends with its job.

### Tooling

- CI: every job has a time limit, about three times its slowest recent
  run (e2e goes from 30 to 45 minutes: it had taken 26). A push to a pull
  request ends the run of the commit it replaces; pushes to `main` and
  `develop` are still each tested to the end. The workflow states its
  read-only permissions.
- Dependabot also watches the images in `deploy/` (Dockerfiles and compose
  files) and the Playwright runner in `e2e/`. A Playwright PR needs the
  image tag in `scripts/e2e.sh` bumped with it. Postgres majors and nginx
  minors are left to be done by hand.
- Workflow cleanups. `cert-monitor.yml` is gone: it and `cert-check.yml`
  both read the live certificate every day, and `cert-check.yml` (the
  documented one, which also verifies the chain) stays, now with a
  five-minute limit. CI's `check` job no longer has a matrix of one. The
  unused cargo-dist setup (`dist-workspace.toml`, the `dist` build profile)
  is removed: no workflow has used it since releases became Docker images.
- The daily macOS workflow is gone (`macos.yml`). Production is Linux,
  Linux CI runs every step it ran, and the pre-commit and pre-push hooks
  run the same gates on the Mac the code is written on. GitHub had no arm64
  Mac runner for it on 2026-12-07, -17 and -18, and each of those runs was
  red though nothing had run. To build on a clean Mac, run
  `./scripts/verify.sh` in a fresh clone.
- `target-wt/`, a build directory, is no longer in Git. Its 1,741 files of
  compiler output (about 805 MiB) were committed by mistake on 2026-12-06,
  and `.gitignore` now keeps it out. They stay in the history: a clone is
  no smaller.

## [4.0.1] - 2026-12-17

Library updates only. Nothing changes in the app itself, and there is no
migration.

### Changed

- Dependencies: tokio 1.54.2, aws-lc-rs 1.20.0 and the AWS SDK crates for
  S3, Cognito and SES.

### Tooling

- A Postgres test of two people being merged during a save no longer fails
  on a slow CI runner: it asks the database what each side holds instead of
  measuring how long one waited.

## [4.0.0] - 2026-12-17

A major version for self-hosters who reach PostgreSQL over TLS with
`sslmode=verify-ca` or `verify-full`: read the TLS entry below before
upgrading. Nothing changes in the app itself.

### Security

- **sqlx 0.9.1** (from 0.8.6). A query built as a string no longer compiles
  unless it is wrapped in `AssertSqlSafe`. Every such query in the app was
  read: what they write into the SQL is constants, table aliases,
  placeholder numbers and names from fixed lists, never text from a
  request.
- **TLS to the database is rustls with aws-lc-rs**, as for AWS, instead of
  OpenSSL, which has left the build and the API image's install list. It
  still trusts the host's CA store. What changes for an installation that
  connects to PostgreSQL over TLS: only TLS 1.2 and 1.3 are spoken, and
  with `sslmode=verify-ca` or `verify-full` a self-signed CA certificate
  served as the server's own is refused (`CaUsedAsEndEntity`): give the
  server a certificate signed by that CA. What each `sslmode` promises is
  the same: with none given (the default), TLS is used when the server
  offers it and its certificate is not checked; `verify-full` checks it.
- Two advisory exceptions are gone from `.cargo/audit.toml`:
  RUSTSEC-2026-0459 (SQLite) and RUSTSEC-2023-0071 (`rsa`). Neither crate
  was ever compiled here.

### Tooling

- CI's `sqlx-cli` is 0.9.1, the library's version. The stored checksums of
  applied migrations are unchanged, so an existing database starts as
  before.
- Dependabot no longer proposes tower-http 0.7. It waits until reqwest
  moves off 0.6, so the API doesn't build both; the rule in
  `.github/dependabot.yml` says when to remove it.

## [3.78.0] - 2026-12-16

### Added

- **Tokens can read a person's full card and change a person** (#494),
  with two new scopes. `people:details` opens `GET /api/people/{id}`:
  phones, postal addresses, birthday and notes too. `people:edit` opens
  the new `PATCH /api/people/{id}`, which changes only the fields it
  names, at a required `expected_updated_at`. A person's creation already
  takes every field, and the README says so now.

### Security

- The two are scopes of their own (owner decision, 2026-12-16), so no
  token made earlier gains phones, addresses, birthdays or notes. The
  `PUT`, which erases what it leaves out, stays closed to tokens, as do
  deleting and merging people and the list of cards. A change answers the
  new version and none of the card, so `people:edit` alone reads nothing.

## [3.77.0] - 2026-12-16

### Changed

- **A failed upload says which file and why.** A file over 50 MB is
  refused before it is sent, and the Attachments section names each file
  that didn't go with its reason ("film.mp4 (the file is over the 50 MB
  limit)") instead of "1 file(s) failed to upload". The editor's image
  upload does the same. The API's refusal names the limit too.

### Documentation

- The roadmap's current state covers everything up to 3.76.0, and its
  backlog no longer lists work that has shipped.

## [3.76.0] - 2026-12-15

### Added

- **A token's row says what it can't do** (#485), such as "Can't: close
  Projects", so a missing scope is seen before a call is refused. Renew
  can add the scope.
- **Tokens can write a call's debrief** (#487). With `events:write`,
  `POST /nodes/{id}/debrief` takes a note on a named call, marked as made
  with a token, and `PUT` / `DELETE /events/{id}/no-debrief-needed` says
  that a call needs none. Tasks in a debrief also need `tasks:write`; a
  Brief keeps its own route.
- **Tokens can attach and read files** (#488), with two new scopes that
  are off by default: `files:write` uploads a file of up to 10 MB to a
  node, and `files:read` lists and downloads them. Neither implies the
  other. Activity says when a token attached the file.

### Security

- Tokens you have already made hold neither file scope; only a renewal
  adds one. **A token that holds `events:write` can now write debriefs**
  and set "No debrief needed", without a renewal. No token can delete a
  file.

### Fixed

- **Parked projects stay out of the bell and the weekly review** (#485).
  A task of a parked or closed project no longer says "Due today" in the
  bell, and is no longer listed in the review under "They owe" or in the
  week ahead. It is back as soon as the project is active. Events and
  milestones stay listed: they still take place. My Day, the Agenda and
  the review's overdue and undated lists already did this.

## [3.75.0] - 2026-12-15

### Added

- **Renew can change a token's scopes** (#481), so `projects:close` can
  be added to a token that already parks projects, without making a new
  token by hand. Renew now shows the token's scopes ticked; change them
  and press Renew. The new token keeps the name and note. Through the
  API, `POST /tokens/{id}/renew` takes an optional `scopes` list; without
  one the scopes are kept, as before.
- On the token form, ticking `nodes:write` also ticks `projects:close`
  (owner decision, 2026-12-15). Untick it for a token that may park but
  not close.

### Changed

- **The Agenda lists every task in My Day** (#482). A task marked for My
  Day (focused today, or carried from an earlier day) is now on the
  Agenda's Today whatever its due date: due today, past due, later, or
  none. A carried one shows "carried Dec 14". Completing it, or taking
  it off My Day, takes it off the Agenda; the date never does. The short
  Today list is unchanged, so these tasks show in both (accepted).
  Rules in `common::agenda` (`in_focus`, `carried_from`, `task_day`).

### Security

- A token's scopes change **only** by a renewal, which makes a new secret
  and stops the old one at once. A secret that may have leaked never
  gains a power. A token still can't renew a token, itself included.

## [3.74.0] - 2026-12-14

### Added

- **Favorites: Move to top and Move to bottom** (#473). Each row in the
  sidebar's Favorites has two more controls beside the one-place arrows,
  so a new favorite reaches the top of a long list in one click. A move
  stays inside its group (Web Links or Nodes), the other group keeps its
  places, and the order is saved through the existing
  `PATCH /favorites/reorder`, so it persists as before. The rule is
  `common::favorite::move_favorite`, with unit tests; the one-place moves
  now use it too, unchanged in behaviour. The new glyphs are in the icon
  font subset.
- **API tokens can manage Favorites** (#472) with a new scope,
  `favorites:write`: list, add, remove and reorder the account's sidebar
  favorites. It is its own scope (owner decision, 2026-12-14), not part of
  `nodes:write`: a favorite changes no node.

### Changed

- **A parked project's tasks wait in a closed fold on My Day** (#478).
  Under the Backlog, one line ("3 tasks on parked projects") opens them;
  they are no longer mixed into the Backlog. The fold is closed on every
  load, like the dashboard's Parked group. The tasks are unchanged, stay
  on the project's page and in search, and are back in the Backlog as
  soon as the project is active again. The same goes for an open task
  left on a closed project.

### Fixed

- The Agenda on My Day no longer lists tasks due soon on a parked or
  closed project (#478). Today, Overdue, Decisions and the weekly
  review's undated sweep already left them out.
- The favorites' move controls show while the keyboard is in a row, not
  only on hover, each is named for its row, and the keyboard stays on the
  moved row (#473 follow-up).
- Quick moves of favorites are saved one at a time, the latest last:
  they could land out of order and leave the server with an older order
  than the screen. A failed save reads the list again instead of showing
  an order that was not saved.

### Security

- A token works with **node** favorites only. Its list leaves out the web
  links, whose addresses can hold something private. It can't add one,
  which would plant a look-alike link in the owner's sidebar. Removing one
  reads as a missing favorite, and a reorder leaves the links where they
  are. A node favorite still needs view rights on the node. The node-wide
  pin stays closed to every token.

## [3.73.0] - 2026-12-14

### Added

- **Admin → Usage counts calls made with API tokens** (#470), so the work
  done through Muse shows beside the app's own. One count per day for
  each route in the token scope table (`PUT /nodes/{id}`, never a path)
  and outcome (ok, refused, failed); a route no scope opens is counted as
  "closed". Written once a minute from memory: a restart can lose up to a
  minute of counts.

### Security

- The token counts are as anonymous as the rest of the usage counters: no
  token, account, id, path or time of day. A browser's `POST /usage`
  can't write one (`tally` drops `api:` names). A call that doesn't
  authenticate as a token is not counted.

## [3.72.0] - 2026-12-13

### Added

- **A token can park, re-open and close a Project** (#465). With
  `nodes:write`, `PUT /api/nodes/{id}/project-state {"state": "parked"}`
  (or `"active"`) works for an API token. Complete and Cancelled also
  need the new scope **`projects:close`**. A token's close has no
  confirmation step: what is still open under the project closes with it,
  as in the app's cascade. History marks each change "via an API token".

### Fixed

- **A node save that names `project_state` is refused** (#465). `PUT
  /api/nodes/{id}` used to answer 200 and drop the field, so a client
  believed the change had worked. It now answers 422 and names the
  state route.

### Security

- **Closing a Project is its own token scope** (#465). Closing cancels
  the open tasks and sub-Projects under a project, re-opening brings none
  of them back, and a token gets no confirmation, so `nodes:write` alone
  can't do it. The check runs before the rights check and says nothing
  about the node.

## [3.71.0] - 2026-12-13

### Added

- **Decisions on My Day** (#467; migration 081, backup format 28). An
  Open task can be marked "Decision needed" in the task editor. It is
  then pinned to a Decisions zone at the top of My Day (and shown nowhere
  else there) while its Project is active, with a "Decision · 3d" badge.
  The mark is for Open tasks only: making a task Waiting, Done or
  Cancelled clears it, and the database refuses it on any other state.
  Captures don't carry it.
- **Tasks due on the Agenda's later days** (#467). The Agenda on My Day
  now lists the tasks still to do that are due on tomorrow or the next
  working day of its window, beside the events.
- **The undated sweep in the weekly review** (#467; migration 082). The
  Review page ends with your open tasks that have no date and no next
  step, oldest first. Each can be dated, marked as a decision, or kept
  undated for four weeks (`GET /api/review/kept-tasks`,
  `PUT /api/review/kept-tasks/{task_id}`).
- **A suggested due date for a new task** (#467). On a Project with
  events, the add-task form offers the next milestone within two weeks
  (else the next event within one) as a one-tap due date.

### Fixed

- **A Waiting day typed right after choosing who** (#455 follow-up): the
  section dropped a change made while the person's save was on its way,
  and the first answer then put the day back to today. The latest change
  is now kept and sent when that save answers.

### Security

- "Keep undated" marks are yours alone: no admin bypass, a task that is
  not yours (or on a node you no longer see) reads as missing, they are
  removed with the account and never put in a backup. The decision mark
  follows the task's rights: only an editor of its Project sets it.

## [3.70.0] - 2026-12-09

### Added

- **The weekly review, slice 3: the weekly nudge** (#460, D6; migration
  080). From your review day (Friday unless you choose another on the
  Review page) to the end of the week, the bell says "Your weekly
  review" and leads to `/review`. "Reviewed" there takes it off the list
  for that week. `GET`/`PUT /api/notifications/review-day`.

## [3.69.0] - 2026-12-09

### Added

- **The weekly review, slice 2: calls not debriefed** (#460; migration
  079, backup format 27). The Review page lists the calls of the last two
  weeks on your Projects that have no debrief yet, oldest first, each
  with Debrief and "No debrief needed" (with Undo). Milestones are left
  out. A debrief now records which call it was about, so a call it
  covers leaves the list; one put in the trash brings it back. The mark
  is yours alone (`PUT`/`DELETE /api/events/{id}/no-debrief-needed`).

### Security

- "No debrief needed" is reached like its event: a call the caller can't
  see is the same 404 as a missing one, and nothing is written. The mark
  is per account, told to nobody else, purged with the account and not
  backed up. Whether a call is debriefed is told to whoever can read the
  event, who can read the node's notes as well. A restore links a note
  only to a call on its own node, whatever the archive says.

## [3.68.0] - 2026-12-09

### Added

- **Readiness, slice 5: the debrief after a call** (#457; no migration,
  no backup change). A call on a Project that has taken place offers
  "Debrief": from its line in History, from the Agenda (where Prep
  becomes Debrief once the call's time has passed) and from the prep
  sheet ("Debrief the last call"). One dialog holds what was said (a
  note headed by the call, with the @ picker), what we owe (tasks, with a
  due day), what they owe (Waiting tasks on one of your People or
  Companies, the call's People first, waiting since the call) and, when
  asked for, the Brief. One save writes all of it or nothing
  (`POST /api/nodes/{id}/debrief`). What was typed is kept on the device
  until it is saved or discarded.

- **API tokens: who is on a Project** (#451; owner decision of
  2026-12-09). A `people:read` token may read `GET /api/nodes/{id}/people`
  for any node its account can read. It is answered name and role only
  (with the person's id, for a mention), never the card, even on the
  account's own Project. Adding someone stays `people:write`.

- **The weekly review, slice 1** (#460; no migration, no new route). A
  Review page in the sidebar, read once a week:
  - **They owe, waiting longest:** Waiting tasks on someone for 7 days or
    more, by person or company, the longest waiting first; younger ones
    are one line.
  - **We owe, overdue:** My Day's Overdue rule, in one list.
  - **Next week:** milestones, events and tasks due over the next seven
    days, with a Prep link per Project.
  - **Quiet projects:** the quiet review, also still on the dashboard.

  Each read fails on its own. Calls not debriefed and the weekly nudge
  follow in later slices.

### Security

- The debrief adds no rule of sight: each part keeps its own. Rights on
  the node come before anything about the call; a hidden call, or one on
  another node, is the same 404 as a missing one; a party must be the
  caller's own (another account's is a 404 and nothing is written); the
  Brief carries its version (412). The route is closed to API tokens.

- The members read widens what a `people:read` token can see by name and
  role only, the shape someone a Project is shared with already sees.
  The node's own rights check still comes first.

## [3.67.0] - 2026-12-09

### Added

- **Readiness, slice 2: who a Waiting task waits on, and since when**
  (#455; migration 078, backup format 26). A task that becomes Waiting
  is stamped with the reader's own day; its editor has a "Waiting on"
  line to name one of the reader's own People or Companies and to change
  the day. Rows on My Day and the Project page say "on Ada · 12 days";
  the prep sheet's "They owe" says it too and lists the longest waiting
  first. Leaving Waiting forgets it. Tasks already Waiting get no day
  (none is made up); the prep sheet then says when they last changed.
  Routes: `GET`/`PUT /api/tasks/{id}/waiting`. A merge of two people
  moves it; a backup carries it.

### Security

- A task's party is always the setter's own person or company, checked
  in the statement that writes it (another account's is a 404) and held
  by the database's keys. It is named to anyone else only while its
  owner can still open the task's Project, and never with its id:
  otherwise it reads "someone". The new routes are closed to API tokens.

## [3.66.0] - 2026-12-09

### Added

- **Readiness, slice 4: the Agenda on My Day** (#453; no migration, no
  route). Above Today, the reader's events for today and the next two
  working days (so on a Friday, Monday is in view), by day, untimed
  first, then by time. Each row has its time, title, label, the reader's
  own People and its node, and **Prep**, a link to the Project's prep
  sheet. Not there while loading or when the window is empty; a failed
  read is one line and a retry. The rules are `common::agenda`.
  An event's answer now carries `node_kind` beside `node_title`, read
  from the same join and under the same check, so nothing new is
  revealed. The README says how a token records a call with
  `events:write`.

## [3.65.1] - 2026-12-09

### Fixed

- **A token refused a read of people is told where the directory is**
  (#451). `GET /api/people`, a person's routes, `POST
  /api/people/search` and `GET /api/nodes/{id}/people` stay closed to
  every token (they give the whole card), but the 403 now names the
  routes `people:read` opens to find a person: `GET
  /api/people/directory`, `POST /api/people/directory/search` and `GET
  /api/people/directory/{id}`. It said only "no token may call it", which
  read as "there is no way in". Access is unchanged.

## [3.65.0] - 2026-12-09

### Added

- **A prep sheet for a Project** (#449, readiness slice 3): one page to
  read before a call, at `/nodes/{id}/prep`. It opens from a button in a
  Project's header or the palette's "Prep sheet". On it:
  - the Brief;
  - whose move: open tasks (we owe, overdue first) and waiting tasks
    (they owe, with when each last changed);
  - the next events and milestones;
  - who is involved, with roles, and for your own people their companies
    and titles;
  - what changed since the last event on the Project (or in the last 30
    days).
  It is read-only, each part loads and fails on its own, and it prints
  without the app around it. No new route or migration: it is built from
  the reads the Project page already makes, each with its own rights, so
  someone a project is shared with sees names and roles only.

## [3.64.2] - 2026-12-09

### Documentation

- README: the quiet review's two endpoints, parking with a handover, and
  links in task titles.

### Tooling

- Dependencies refreshed to their latest compatible versions (195
  crates, among them the AWS SDK, ammonia and serde). serde 1.0.229,
  which the lockfile held, was yanked; it is now 1.0.230.
- The coverage floor rises from 41% to 69% of lines (measured 71.59% on
  2026-12-09), so it catches a real regression again.

## [3.64.1] - 2026-12-09

### Fixed

- **Links in task titles work** (#445). A link written `[text](url)` in
  a task's title shows its words as a link, also when it was pasted from
  a tool that escapes Markdown (`\\[text\\](url)`, which showed as raw
  syntax: every link title in production was stored that way). The
  stored title is not rewritten. A web address typed bare is a link too.
  Links in titles look like links and open in a new tab, and in My Day
  clicking one (or a person's name) no longer also opens the task's
  project.

## [3.64.0] - 2026-12-08

### Added

- **A handover note when you park a project** (#443, readiness slice 1).
  Parking a project, from its state chip or from its dashboard card, now
  asks "What will you need to know when this wakes up?" and shows the
  project's Brief to update. "Park" saves the Brief when you changed it
  and then parks; "Park without changing the Brief" only parks. If the
  park fails after the Brief was saved, you are told the project is not
  parked. Data health's "Park" fix for a label that already says so does
  not ask.
- **Review quiet projects** (#443). When any of your own active projects
  has gone 60 days with nothing touched (no edit, note, task, Brief or
  event change, by anyone), the dashboard says how many and offers a
  review: each project shows when it was last touched and how old its
  Brief is, with Park… and Keep active. Keep active takes it off the
  review for another 60 days. "Park all shown, without notes" parks the
  list after a confirmation. Migration 077 adds `project_review_kept`.

### Security

- The quiet review lists the caller's own projects only, with no admin
  bypass, and keeping a project active is the same 404 for another
  account's project as for a missing one. API tokens can't reach it.
  What was kept is screen state: purged with the account, not backed up.

## [3.63.0] - 2026-12-08

### Added

- **Mention people in captures and templates** (#426, third slice). Type
  `@` when you write or edit a capture, in Quick capture, or in a
  template's body, to pick someone from your People. A capture's card and
  a template's preview show their current name, as a link to their card.
  Converting a capture, or making a node from a template, mentions them
  in the result as if you had typed it there. A capture is not listed
  under a person's "Mentioned in".

### Security

- **Templates are written by their owner only** (#426, third slice): an
  admin can still read every account's templates, but no longer change
  or delete them (403). An admin could otherwise put a mention of
  another account's person into that account's template, and the
  owner's next node made from it would make that mention real and tell
  the admin the person's name. A capture's or a template's names are
  read only from the reader's own People: nothing is stored for them.

## [3.62.0] - 2026-12-08

### Added

- **Mention people in a Project's Brief** (#426, second slice). Type `@`
  in the Brief's headline, pitch or points to pick someone from your
  People. The Brief then shows their current name, as a link to their
  card for you, on the Project page and on the dashboard card. A
  person's page lists the Projects whose Brief mentions them under
  "Mentioned in". History's line for a replaced Brief shows a mention as
  `@name`.

### Security

- Brief mentions follow the rules a body's mentions have. A mention is
  real only when the save that adds it is made by the person's owner, so
  a co-editor can't plant one that the owner's next edit makes real.
  Someone else is told the name only while the person's owner can still
  open the Project. "Move Status section into Brief" carries over only
  the mentions that were already real in the body: a token a co-editor
  planted in the Status section stays unresolved in the Brief, though
  the owner pressed the button. The rows are their own table
  (`brief_mentions`, migration 076) and join the people merge and the
  backup (format 25).

## [3.61.0] - 2026-12-08

### Added

- **Mention people in a task's title** (#426, first slice). Type `@` in a
  task's title, when you add a task or edit one, to pick someone from your
  People, as in a node's text and notes. The task's row then shows their
  current name, as a link to their card for you, on the Project page, in
  My Day, on the dashboard and Focus cards, in the Plan and on the
  Calendar. The bell's line for a task due today names them too. A
  person's page counts the tasks that mention them under "Mentioned in".

### Security

- Task-title mentions follow the rules mentions in text already have. A
  title's mention is real only when the save that adds it is made by the
  person's owner, so a co-editor can't plant a token that the owner's
  next edit makes real. Someone else is told the name only while the
  person's owner can still open the task's Project, and a task in the
  trash names nobody. Where nobody may be named, the title shows
  `@label`, never the raw token. The rows are their own table
  (`task_mentions`, migration 075), join the people merge, the backup
  (format 24) and the restore, and go with the task or the person.

## [3.60.2] - 2026-12-08

### Changed

- **The notifications bell is in the sidebar's header** (#437), in both
  sidebar states, so the search box has its full width again. The light
  and dark switch moved to the sidebar's footer, beside your name, to
  make room.

## [3.60.1] - 2026-12-08

### Fixed

- **The notifications panel is whole again on desktop** (#435). Opened from
  the bell beside the sidebar's search, it was cut to a narrow strip at the
  sidebar's edge, so its items and buttons couldn't be read or clicked with
  a mouse. It now opens over the page, under the bell, and stays inside the
  window at any width.

## [3.60.0] - 2026-12-07

### Added

- **Notifications** (#433): a bell in the sidebar (and the phone's top bar)
  with a count of what is unread, opening a plain list of your day:
  - **To do today:** tasks due today and still to do; today's events (your
    private ones and those on nodes you own or were given); for the admin,
    a late automatic backup (none for over a day).
  - **For your information:** your People's birthdays today; an API token
    of yours that expires within a week; Data health findings in your data.
  - Every item leads to what it is about. Dismiss one, or mark all as read.
  - The list is worked out for your own day, from your browser's date, each
    time it is read (on load, every ten minutes, and when the bell opens).
    Nothing is sent or generated in the background, so a task moved or
    done leaves the list at once. An item of a day you never opened Trove
    is not kept.
  - Only what you did with an item is stored (migration 074,
    `notification_marks`), for 30 days.

### Security

- Notifications are each account's own, with no admin bypass: every item
  comes from a read that already holds its reader's rule of sight, and a
  write marks only items on the list as it is. No API token can reach
  them. The marks are deleted with the account and are not in a backup.

## [3.59.2] - 2026-12-07

### Security

- `xxhash-rust` 0.8.15 → 0.8.16 (GHSA-6g2r-675j-hx59, low), found once
  Dependabot alerts were turned on. Reached only through Leptos's `server_fn`
  (xxh64), not the affected xxh3 custom-secret API.

## [3.59.1] - 2026-12-07

### Fixed

- The node page's Markdown download now writes a vault reference as plain
  text (`Zoho Vault: "name"`), in the words of your own vaults, as the full
  export does. It wrote the stored `[name](vault:slug)` form. The JSON
  download keeps the stored form (#417).

### Security

- `serde_json` 1.0.154 → 1.0.157 for RUSTSEC-2026-0649 and RUSTSEC-2026-0650
  (published 2026-12-06), which failed `cargo audit`.

## [3.59.0] - 2026-12-07

### Added

- **Your own vaults** (#417, part B). A **Vaults** page (sidebar, `/vaults`)
  adds a vault Trove doesn't have built in: a name and, optionally, the
  `https` address a click on a reference opens (`{name}` becomes the
  secret's name). Its slug is made from the name once (`My Vault` →
  `vault:my-vault`) and never changes, so a rename keeps every reference
  working. Your vaults are offered in the insert dialog after the presets,
  their names and slugs convert in Data health like `zoho:"…"`, and the
  export writes their names. API: `GET`/`POST /api/vaults`,
  `PUT`/`DELETE /api/vaults/{id}` (migration 073, backup format 23).

### Security

- A vault is its owner's alone: no admin bypass and no API-token route, and
  another account's id is the same 404 as a missing one. Every reader's
  chips use **their own** registry, so a shared text can't send anyone's
  click somewhere they didn't choose. An address must be `https`, with no
  user name or password, and is never logged; a restore lands only vaults
  that pass the same rules. Deleting a vault leaves the texts alone; its
  references show in Data health as naming an unknown vault.

## [3.58.0] - 2026-12-06

### Added

- **Vault references (#417).** A note, a node's body or a Brief can point
  at a secret in your password manager by the secret's **name**, never its
  value: `[Example Service Admin](vault:zoho-vault)`. It shows as a lock
  chip ("Zoho Vault: Example Service Admin"), not a link and not a
  mention. A click (or Enter) copies the name and opens the vault's web UI
  in a new tab. Insert one with the lock button in the body editor and in
  every note editor; a name that looks like a pasted value (an access key,
  a long random string) is warned about first. Vaults: Zoho Vault,
  1Password, Bitwarden, KeePass and a generic "Vault" (the last two only
  copy). The export writes a reference as `Zoho Vault: "name"`.
- **Data health: vault references.** "Vault names written as plain text"
  lists your nodes that use the old `zoho:"Name"` / `Zoho: name` habit,
  with a one-click Convert (an ordinary save: the old text stays in
  Versions, and a node changed meanwhile is not written over). "Vault
  references that can't be used" lists an unknown vault or an empty name.
  Trove can't tell whether a named secret still exists, or was renamed in
  the vault.

### Security

- A reference holds no address: where its click goes is looked up in the
  app's own list of vaults by name, never read from the text. A co-editor
  can't make a lock chip that opens a look-alike sign-in page. Only a chip
  the page drew acts on a click; the same markup typed into a text gets
  plain words. No value is stored, fetched or sent anywhere.

## [3.57.0] - 2026-12-06

### Changed

- **Recent is kept for your account, not the browser (#422).** The
  sidebar's Recent list and the palette's top five are the nodes you last
  opened or created, on every device you sign in on, each with its title
  as it is now. A node you can no longer open drops off. New routes:
  `GET /api/recent`, `PUT /api/recent/{node_id}` (after the node's view
  check), `POST /api/recent/seed`. The first start of 3.57 sends this
  browser's old list once (nodes you can't open are skipped, and the old
  entries go behind anything already on the account's list), then removes
  it from the browser.

### Security

- The list is the caller's own, with no admin bypass for whose it is, and
  answers only nodes the caller may open now. No API token may read or
  write it. It is not in a backup or the export; it goes with the account
  when it is purged (and is counted in the deletion preview).

## [3.56.0] - 2026-12-06

### Fixed

- **A request the API can't read says why, in JSON (#412).** A missing
  query field (`GET /api/events` without `from`), a wrong JSON field
  (`POST /api/edges`), an id that isn't one, or a body that isn't JSON
  was answered in plain text, which a JSON client read as an empty body.
  It is now `{"error": "…"}` like every other error ("missing field
  `from`"), with the same 400 or 422. An unknown path is still a bare 404.

### Documentation

- The README's token table names the fields a task takes, and says an
  unknown one is ignored rather than refused (older tabs send one).

## [3.55.0] - 2026-12-06

### Fixed

- **A node's owner holds their Owner grant again (#412, friction entry
  5).** Some nodes had no grant for their own owner. Rights on a node are
  read from its grants, while the lists read who owns it, so those nodes
  were listed to their owner and refused by every node route. An admin's
  role passes those checks, so the browser never showed it; an API token
  carries no role and was refused. Migration 071 gives each such node its
  owner's Owner grant (the statement of migration 011) and changes no
  grant that exists. A restore now does the same after putting back the
  archive's grants, so an archive without them can't bring this back.
- **Search finds a word while it is typed (#420).** The last word of a
  full-text search is read as the start of a word (two letters or more),
  so "kickoff analy" finds "Kickoff with Analytical Engines". Before, a
  word matched only once it was complete, and one unfinished word emptied
  a query whose other words matched. The earlier words read as before
  (quotes, `or`, `-word`, stemming). The last word is matched stemmed and
  as typed, and against the title's words as typed, so a prefix longer
  than the word's stem ("analyti") still finds a title; in a body such a
  prefix finds the word once it is complete. The last word is never
  written into a query: only letters and digits are read as a prefix, and
  both parts are bound.
- **The header search says when nothing matches**, instead of closing its
  list, and says when the search failed. Results still on screen from the
  previous, shorter query are dimmed until the new answer lands.

## [3.54.0] - 2026-12-06

### Added

- **Tokens can create, never change or delete (#412).** Five new scopes
  (owner decision, 2026-12-06), each off until ticked:
  - `nodes:create`: `POST /api/nodes`. The creation says "via an API
    token" in the node's Activity.
  - `edges:write`: `POST /api/edges`, a home included, under the app's
    link rules.
  - `people:write`: `POST /api/people` and `POST /api/nodes/{id}/people`
    (a person you own, on a node you own).
  - `events:read`: `GET /api/events`, `GET /api/events/{id}`,
    `GET /api/nodes/{id}/events`.
  - `events:write`: `POST /api/events`, and
    `PUT /api/events/{id}/people/{person_id}`.

- **A token can add and change tasks (#412).** A new scope,
  `tasks:write` (owner decision, 2026-12-06), opens
  `POST /api/nodes/{id}/tasks`, `POST /api/tasks` and
  `PATCH /api/tasks/{id}`, under the same rights checks as the app: a
  Project the owner may edit, and a move to another account's Project
  only from one the owner owns.

### Changed

- A token's 403 for a route outside its scopes names the scope that
  would open it ("it needs tasks:write"), or says no token may call it.

### Security

- The create scopes change and delete nothing: deleting or renaming a
  node, removing or converting a link, editing or deleting a person,
  changing or removing a membership, and changing or deleting an event
  all answer a token 403. Each route keeps its own rights checks. Links,
  people, memberships and events a token makes carry no mark (none of
  them has History); the token's log line records each call.
  `events:read` answers the people you named on each event, by name;
  `people:write` answers a collision's 409 with your people who have
  that address, as the app does.
- `tasks:write` never deletes, restores or reorders a task, and never
  changes what a task waits for: those routes answer a token 403. A
  task a token made or changed carries no mark of it (tasks have no
  History); the token's own log line records each call.

### Fixed

- **A refused Brief save says what to send (#412).** A first Brief saved
  with the node's version, which an assistant tried first, got "the brief
  changed since you opened it", with no hint. A 412 now says which case it
  is: there is no Brief now (send `expected_updated_at` as null, or leave
  it out), there is one (send its `updated_at`), or it changed since it was
  read (`common::brief::version_refusal`).

## [3.53.0] - 2026-12-06

### Added

- **A token can look up your People (#412).** A new scope, `people:read`,
  opens a directory: `GET /api/people/directory`,
  `POST /api/people/directory/search {q}` and
  `GET /api/people/directory/{id}`. An assistant can match a name or an
  email address to the right person, for a mention or an event, instead
  of guessing.

### Security

- `people:read` is its own scope, not part of `nodes:read`, so a token
  that reads your notes does not also read your contacts. It answers
  each person's name, company line, position and email addresses only:
  never a phone number, a postal address, a birthday or the notes, and
  the search never matches a phone (a token could otherwise learn a
  number one digit at a time). Your People cards and every other People
  route stay closed to every token.

## [3.52.0] - 2026-12-06

### Added

- **Renew a token in one step (#412).** Each active or expired token on
  the API tokens page has **Renew**: it asks first, then makes a new
  secret with the same name, note and scopes, for as many days as the
  token was made for, and revokes the old one in the same transaction.
  The new secret is shown once, as on create. A revoked token is not
  renewed. `POST /api/tokens/{id}/renew {days}`.
- **A token can read its own expiry.** `GET /api/tokens/current` answers
  the calling token's name, scopes, expiry, days left and whether it is
  time to renew, so an assistant can ask for a renewal before it meets a
  401.

### Security

- Renewing needs a signed-in session, like creating: a token never
  makes or renews a token, or a stolen one could keep itself alive.
  `GET /api/tokens/current` is the one token route outside the scope
  table (`SELF_ROUTE`, checked by `token_may_call`), and it answers only
  the calling token's own record, without its note or last call.

## [3.51.0] - 2026-12-06

### Added

- **API tokens may save a node's body or its Brief (#412, stage 3).** A
  new scope, `nodes:write`, opens `PUT /api/nodes/{id}` and
  `PUT /api/nodes/{id}/brief` on nodes the token's owner may edit. A
  body save must carry the body and `expected_updated_at` (the version
  it read), and nothing else: a title, status, metadata or project
  status is refused (422); a version that is no longer current is 412.
  The body before the save is kept in Versions, and the new one is
  marked there "via API token “name”". A Brief saved with a token always
  replaces the old one into History (never in place), and is marked
  under its age line. Every token save writes an "edited" line to the
  node's Activity, "via an API token". Migration 070 adds the marks to
  `node_versions` and `project_briefs`.

### Security

- `nodes:write` writes a body or a Brief, nothing else: creating,
  deleting, renaming, changing a status, state or home, links, a
  restore of a version and a Brief's removal all stay closed to every
  token (`nodes:delete` is not built). Each write is reversible by its
  owner: the old body is in Versions, the old Brief in History. The mark
  comes from the authenticated token, never the request; the token's
  name is shown only to the one who made the change (the version's
  saver, the Brief's author), and History and Activity say only "via an
  API token". Backups leave the marks out.

## [3.50.0] - 2026-12-06

### Added

- **API tokens may add notes (#412, stage 2).** A new scope,
  `notes:write`, lets a token add a note to a node its owner may edit
  (`POST /api/nodes/{id}/notes`, `POST /api/notes`). It can't change or
  delete a note, or write anything else. A note added with a token says
  so in History and on the Notes page ("via API token “name”"); the
  token's name is shown to the note's author only, everyone else reads
  "via an API token". Migration 069 adds the mark to `node_notes`.

### Security

- `notes:write` is the first scope that writes, and it adds only: no
  route that edits, deletes or restores a note is open to a token. The
  mark is set by the API from the authenticated token, never from the
  request body. Backups leave the mark out (a restored note loses it).

## [3.49.0] - 2026-12-06

### Added

- **Personal API tokens, read-only (#412).** On a new **API tokens**
  page (sidebar, under your name) a person makes a token for a script
  or an assistant: a name, an optional note, a scope and an expiry of
  7, 30 (default) or 90 days. The secret is shown once, with Copy and an
  "I've stored it" check before Done. The list shows each token's
  prefix, status, expiry (marked when under a week is left) and last
  call. Revoke asks first; a record can be deleted once revoked or
  expired; **Revoke all tokens** stops every one at once. The one scope
  so far, `nodes:read`, reads nodes, their links, notes, tasks and
  History, search and the graph (migration 068).

### Security

- **What a token can't do.** A token acts as its owner **with no
  role**: an admin's token is an ordinary account and sees what that
  account owns or was given. It reaches only the routes its scope lists;
  everything else is refused (403), routes added later included. The
  export, people, companies, events, files, webhooks, permissions,
  admin, backups and the token routes themselves stay closed. A bearer
  value with the token prefix is checked as a token and nothing else (a
  bad one is a 401 naming why: `token_invalid`, `token_expired`,
  `token_revoked`), and goes through the same suspension check and rate
  limit as a session. Only the SHA-256 of the 256-bit secret is stored;
  the secret is in the create answer alone, never in a log, a backup or
  the list. Tokens are deleted with their account. At most 10 active
  per account.

## [3.48.0] - 2026-12-06

### Added

- **Anonymous usage counters and Admin → Usage.** The app counts, per
  day, which pages are opened (by route, never by path or id), which
  page leads to which, and a short list of actions (note added, task
  done, task put in My Day, palette command, shortcut…), so features
  and click paths can be weighed over time. An admin reads the totals
  over 7, 30, 90 or 365 days. Two small tables, kept 400 days
  (migration 067).

### Security

- **What the usage counters do not record:** no account, no time of
  day, no id, no title, nothing typed. Only names from a closed list
  are stored; anything else a browser sends is dropped. The send is
  authenticated and capped at 16 KiB; the report is admin only. On a
  one-person installation the daily counts are that person's activity
  by page and day, which the owner accepted (2026-12-05). The counts
  are in no backup and no account purge: they belong to no account.

## [3.47.1] - 2026-12-05

### Security

- **Hardening from the review of 3.43.0 to 3.47.0** (no high or medium
  findings):
  - Opening an account number no longer leaves a copy of it in the
    clear in freed memory: the decrypt buffer is wiped when dropped.
  - The key rotation writes a row only if its company and owner are
    still the ones it was read and sealed for, as well as its bytes.

### Fixed

- **The dashboard's read of every project can't show one twice or skip
  one edited mid-read**: it pages by title and keeps each project once.

## [3.47.0] - 2026-12-05

### Changed

- **The Calendar shows the tasks due on shared Projects**, as it already
  showed their events: every task due on a node you own or were given,
  whoever wrote it. It showed only the tasks you wrote, so a shared
  Project's events were on your calendar and its deadlines were not.
  Security: nothing new is shown; these tasks were already on the
  Project's page for you. A share that ends takes them off. An admin's
  calendar still holds only their own nodes.

### Fixed

- **The dashboard shows every project, past 200.** It asked the node list
  for 500 projects in one page, and a page holds at most 200: anything
  past that was left off without a word. It now reads every page
  (`repo::node::every_page`).
- **A shared editor can add a note from the node page.** The API always
  let an editor of a shared node add notes, but the page offered the box
  to the node's owner only. The node's answer now says whether its reader
  may write on it (`may_edit`, the check every write makes), and the box
  follows that; a viewer still sees none.

## [3.46.0] - 2026-12-05

### Added

- **The delete confirmation says when tasks elsewhere wait for this
  node's tasks.** Deleting a node takes its tasks, and with them every
  "waits for" link from a task on another node. The preview now counts
  those links (`waited_on`) and the dialog warns of them. Counted only
  for waiting tasks the reader can see, as the "still used" warning is.

## [3.45.0] - 2026-12-05

### Added

- **A person's page lists the events they are named on**: the events you
  added them to that you can still see (your own, and those on nodes you
  own or were given), in calendar order, with the usual controls. A share
  that ends takes its event off the list. New route
  `GET /people/{id}/events`, owner only: someone else's person is a 404,
  for an admin too.

## [3.44.0] - 2026-12-05

### Added

- **Rotating the data key.** `DATA_KEY_PREVIOUS` holds the key being
  replaced. While it is set the app reads account numbers made with either
  key and writes with the new one, so nothing is unreadable during a
  rotation. `ember-trove-api data-key rotate` re-encrypts every number the
  previous key made under the new one, for the same row and account, and
  `data-key status` counts the numbers by key. Steps in the README,
  "Rotating the data key".

### Security

- The rotation runs only as a server command, never through a route. It
  prints and logs counts and row ids only, holds each number in the clear
  for one row at a time in a buffer that is wiped, writes a row only if it
  still holds what was read (an owner's edit meanwhile wins), and keeps and
  reports any number the previous key can't open. A previous key set
  without `DATA_KEY`, or equal to it, stops startup.

## [3.43.2] - 2026-12-05

### Security

- `jsonwebtoken` 11 → 12 (#402). It now rejects tokens with unknown
  critical header extensions and fixes a remaining type confusion in
  `sub`/`iss`/`aud`. Our use is unchanged: Cognito tokens are checked
  with RS256 against the pool's JWKs, with no HMAC key and no encoding
  outside tests, so the breaking changes (empty HMAC keys refused, new
  crypto dependencies) don't reach us. Still built on `aws_lc_rs`.

### Tooling

- Dependency updates: `sha2` 0.11.3, `aws-lc-rs` 1.19.0, `zeroize`
  1.9.2, `time` 0.3.55, `zip` 9.9.0 (#400); `gloo-net` 0.8 in the UI
  (#401); `taiki-e/install-action` 2.90.12 in CI (#399).

## [3.43.1] - 2026-12-04

### Tooling
- The macOS build left CI for its own daily workflow (`macos.yml`, also
  runnable by hand). As a CI job on every push it was cancelled before a
  runner took it whenever two pushes overlapped (a release pushes
  `develop` and `main` together), and a cancelled job turns its run red
  even with `continue-on-error`: three red runs on good releases this
  week. A capacity hiccup now reddens only that workflow. CI's `check`
  job is Linux only; its name, a required check, is unchanged.

## [3.43.0] - 2026-12-04

### Added
- **How many automatic backups are kept is now a setting** (Admin →
  Backup → Automatic backups): from 1 to 100, or the default of 10. The
  daily backup and the one after each release delete the automatic
  backups past it; an admin's own backups are never deleted that way. A
  change applies at the next automatic backup, never on save, so a typo
  deletes nothing at once. If the setting can't be read, the run prunes
  nothing and fails (a red run and an email), rather than guess.
  `GET`/`PUT /api/admin/backups/settings`, admin only; migration 066.

## [3.42.5] - 2026-12-04

### Security
- The data key (`DATA_KEY`) is decoded straight into a buffer that is
  wiped once the cipher holds it, and the text read from the
  environment is wiped too, so no copy of the key is left in freed
  memory (from the 2026-12-03 security review). `zeroize`, already in
  the tree, is now a direct dependency.

## [3.42.4] - 2026-12-04

### Security
- `chrono` is gone (RUSTSEC-2026-0543: unmaintained). Dates and times
  are `time` 0.3, behind `common::when`: `Timestamp` (always UTC),
  `TimeOfDay`, and `time::Date`. Nothing on the wire changes: a
  timestamp is still written as chrono wrote it (`…T…Z`, with 0, 3, 6
  or 9 digits of fraction), a time of day as `HH:MM:SS`, and both read
  what chrono read (`HH:MM` included). Backups and older tabs are
  unaffected. `time` holds years -9999 to 9999 only: a request with a
  date beyond that is now refused as malformed instead of stored.

## [3.42.3] - 2026-12-04

### Security
- The old GET forms of the six searches are gone: `GET /search`,
  `/nodes/lookup`, `/nodes/resolve-titles`, `/notes/feed` and
  `…/dependencies/candidates` answer 405, and `GET /people` refuses a `q`
  (422) rather than answer a stale tab's search with everyone. Nothing
  reads typed text from a query string any more. The app has used the
  POSTs since 3.42.2; a tab still open from before then is told to reload.

## [3.42.2] - 2026-12-03

### Security
- What a person types into a search no longer goes in a URL. The global
  search, the People filter and pickers, the node pickers, the notes
  feed's filter, the task dependency picker and wiki-link resolution now
  send it in a POST body (`POST /search`, `/people/search`,
  `/nodes/lookup`, `/notes/feed`, `/tasks/{id}/dependencies/candidates`,
  `/nodes/resolve-titles`). A query string reached the proxy's error log,
  the browser's history and the service worker's cache keys. Each POST
  applies its GET's checks and scope (route tests hold them together);
  the GETs stay for one release for tabs opened before it. Searches are
  no longer answered from the offline cache.

## [3.42.1] - 2026-12-03

### Security
Fixes from the security review of everything since the 2026-11-10 audit
(v3.17.0 to v3.42.0). Nothing high was found; the access rules of People,
Companies, mentions, events and the graph hold.
- A restore leaves out an attachment whose storage key is not the one the
  app makes for it (`<node>/<uuid>/<file name>`), and writes no file to such
  a key. An edited archive could otherwise have overwritten a backup, served
  one to a node's viewers, or had it deleted with the attachment. The
  preview counts them.
- A restore brings back a node's member only where the person belongs to
  the node's owner, a link only when it is a web address, and an older
  archive's webhook address only when the create route would take it
  (otherwise switched off, as one with no address).
- The service worker no longer keeps account exports, node exports or
  attachment files on the device (cache v25 drops the copies kept before).
- A node's link is shown as a link only when it is a web address.
- An image in rendered text keeps no `width` or `height`: one huge empty
  image inside a link made the page one click to the writer's address.
- The logs no longer quote an archive's values when it fails to parse, and
  a sign-in token's key id is logged escaped and cut to 64 characters.

### Tooling
- `pin-project-lite` 0.2.17 (yanked) → 0.2.19. RUSTSEC-2026-0543 (`chrono`
  unmaintained, no fix) is recorded as reviewed in `.cargo/audit.toml`, not
  ignored: chrono is a direct dependency.

## [3.42.0] - 2026-12-03

### Added
- **The mixed graph** (S13, #390; ONTOLOGY §6; owner decisions of
  2026-12-03). The graph draws your People (a small circle), your
  Companies (a rounded square) and the tasks still to do on its nodes (a
  small square), with the relations that already exist as links: a
  person's membership of a Project (with the role), a person's link to a
  company (with the title), and a task to its node. Nothing new is stored
  as a relation.
  - Tasks are hidden until "Tasks" is turned on in the legend, so a busy
    graph looks as before. A waiting task says so on its icon.
  - A person, a company or a task keeps the place you drag it to, in your
    own graph; the nodes' layout is unchanged. Double-click, Enter or a
    tap opens its page (a task opens its row on its Project).
  - The tag filter and "Orphans only" are about nodes: while either is on,
    the new kinds stand aside.

### Security
- The graph shows only **your own** People and Companies, with no admin
  bypass: an account a Project is shared with sees its tasks and none of
  its owner's people, and an admin's graph holds only the admin's own. A
  membership is drawn only where the person is yours and the Project is
  one you can view. A task is drawn only with its node, under the nodes'
  rule of sight. A kept place for a person or a company is tied to its
  account by the database's keys, and one for a task is written only for
  a task you can view.

### Changed
- Backup format 22: an archive carries the places kept in each account's
  graph. Archives of 3 to 21 still restore, and keep the live places where
  their person, company or task comes back.
- Migration 065 (`graph_vertex_positions`).

## [3.41.0] - 2026-12-01

### Added
- **A Project's next milestone on its card** (S12b, #388; ONTOLOGY
  §10). The dashboard's Project cards and the Focus cards say the
  project's next milestone in one line: its title, its day and how far
  off it is ("Fri 11 Dec, in 10 days"). A project with no milestone to
  come has no such line. Parked projects show theirs too.
  - "Next" is counted from the reader's own day: the page sends it
    (`?today=YYYY-MM-DD` on `GET /dashboard/projects` and `GET /focus`).
    A request that names no day is answered no milestone: the server
    never guesses a reader's day.
  - No new rule of sight: a milestone is an event on the project, read
    by whoever can view the project, and the cards are only of projects
    the reader can view.

## [3.40.0] - 2026-12-01

### Added
- **The Project Plan** (S12, #386; ONTOLOGY §10; owner decisions of
  2026-11-30). A Project's page has a Plan section in place of Events:
  its events still to come and its tasks still to do that have a due
  date, in time order under month headings. Overdue tasks lead. Tasks
  with no due date are counted in one line, and events that have passed
  are in History as before. An Area keeps its Events section.
  - It is a timeline of days, not bars: an event has no end and a task
    no start, and that stays so.
  - Nothing is stored for it and no new request is made: the Plan and
    the Tasks section read one answer, so a task ticked in Tasks leaves
    the Plan at once. A failed read of events leaves the due dates on
    screen, and the reverse.
- **Milestones** (§10: a milestone is an event labelled `milestone`).
  The event form has a Milestone switch that writes the label. In the
  Plan a milestone leads its day and says how many tasks are still to
  do and due by then. The Calendar and every event row mark a milestone
  with a flag and say "Milestone" to a screen reader.

## [3.39.0] - 2026-11-30

### Added
- **A person's birthday** (S11b, #383; ONTOLOGY §11; owner decision of
  2026-11-30: a month and a day, with the year when it is known). The
  person editor has a Birthday field and the card shows it. Half of one
  (a day with no month) and a day its month doesn't have are refused in
  words. A birthday is never stored as an event: the days it falls on
  are worked out from the person (`GET /api/people/birthdays`), the 29th
  of February on the 28th in a year without one, with the age when the
  year is known.
- **The Calendar shows events and birthdays beside the tasks due**
  (S11b, #383; ONTOLOGY §11: the Calendar is a view over events and due
  dates). On each day: birthdays, then events (those with no time
  first, then by time), then tasks. Each kind has its own icon and says
  what it is to a screen reader, so none is told by colour alone. An
  event opens where it is changed (its Project or Area, or the Events
  page); a birthday opens the person. Nothing is stored for the view.
  - A read that fails says so for its own kind (tasks, events or
    birthdays) and the other two stay on screen.
  - The carry-over and the merge of two people fill a missing birthday
    and a missing year; a birthday that differs is kept as a line in the
    kept person's notes.
  - A save from a tab opened before this release keeps the stored
    birthday: it never saw one, so it sends none.

### Changed
- **The Calendar's day composer makes a task, an event or a capture, by
  an explicit choice** (owner decision, 2026-11-30). It was a task with
  a Project and a capture without one. A task still needs its Project,
  and the composer says so instead of making a capture; an event takes
  an optional time and an optional Project or Area. The composer now
  opens across the month's width, not inside the day's cell (a seventh
  of a phone screen), and closing it puts the keyboard back on the day.
- **Backups are format 21**: a person carries their birthday. A release
  before this one refuses such an archive. Archives of 3 to 20 still
  restore; their people have no birthday.

### Security
- A birthday is personal data about someone who is not a user. It is its
  owner's alone, with no admin access: the birthdays read is bound to
  the caller, and a sharee of a Project is still told a member's name
  and role only. A refusal names the field, never the value.

## [3.38.0] - 2026-11-30

### Added
- **Events** (S11a, #379; ONTOLOGY §10, §11). Something that happens,
  known about and not completable: a title, a day, an optional time of
  day, an open type label, optional notes, and at most one Project or
  Area it is about.
  - **An Events page**, with its own entry in the sidebar: what is
    coming, soonest first, and what has passed in the last year. Add,
    change and delete from there; an event on no node says "Only you
    see this".
  - **An Events section on a Project and an Area**: what is still to
    come there, and a button to add one.
  - **Past events show in the node's History**, among its notes and
    changes, by your own calendar. One that did not happen is changed
    or deleted there.
  - **Convert a capture into an event** from the Captures page.
  - **People on an event**: name any of your People on an event, from
    its row. They are shown only to you, even on a shared Project.
    Merging two people moves the events they are named on.
  - `GET /api/events?from=&to=` (your calendar between two days),
    `POST /api/events`, `GET`/`PUT`/`DELETE /api/events/{id}`,
    `GET /api/nodes/{id}/events`.
  - The day and the time are kept as written, with no time zone.
  - A capture can become an event (`"into": "event"`).
  - Deleting a node says how many events go with it. Deleting an
    account deletes its events; one it made on someone else's node
    passes to that node's owner, as a task does.
  - Backups carry events and the people they name (format 20). An
    older archive leaves the live ones in place where they still fit.

### Security
- **An event on a node follows the node's rights; one on no node is its
  author's alone**, with no admin access (owner decision, 2026-11-30).
  To anyone else an event answers exactly like an id that doesn't
  exist.
- **No move takes an event out of a shared node except by the node's
  owner**: to a node of another account, or off its node. An editor
  whose share ends keeps nothing.
- A save or a delete lands only on the event as its rights check saw
  it: one moved in between is refused.
- **The People named on an event are each account's own.** Someone a
  Project is shared with sees its events and none of your people on
  them, and may name their own, which you do not see. The admin role
  does not reach them. Backups carry them (format 20).

## [3.37.0] - 2026-11-30

### Added
- **Account numbers on a Company** (S10c, #376; ONTOLOGY §8.1): a label
  and a number ("Customer no.", "my employee id"), up to 20 a company.
  A company's page has an **Account numbers** section: add one, show
  it, copy it, change its label or its number, remove it. A number is
  hidden until you press Show, and hidden again when you leave. The
  delete confirmation of a company says how many go with it.

### Security
- **Account numbers are encrypted at rest** (ONTOLOGY §14), with a data
  key of the installation's own (`DATA_KEY`, AES-256-GCM), separate from
  the session key. Each value is bound to its account, company and row,
  so stored bytes copied elsewhere do not open.
  - A number is never part of a list. It is answered only when its
    owner asks for that one number, by a request no browser caches.
    Owner only: the admin role does not reach it.
  - **Without `DATA_KEY` the feature is off**; nothing is stored
    unencrypted instead. A key that is set and malformed stops startup.
  - **Backups hold the encrypted value** (format 18). A restore brings
    numbers back only where the same key is set, and the restore
    preview says how many it can't read. **Keep a copy of the key
    somewhere else.**
  - What this protects: a number in a backup archive, a database dump,
    or the database's log. It does not protect against someone who has
    the running server, who has the key too.
  - §14 said key links and contact details were encrypted as well. They
    are not, and it now says so (owner decision).

### Documentation
- `DATA_KEY` in the README, the deploy guide and the env templates.

## [3.36.0] - 2026-11-29

### Added
- **People are linked to Companies** (S10b, #373; ONTOLOGY §8.1).
  - A person's page has a **Companies** section: link them to one of
    your companies with their title there, change the title, remove the
    link. A company's page has a **People** section. The People list
    shows where each person is.
  - **Companies** shows **From your People**: the company names you
    typed on people, each with who carries it. One press links everyone
    on a line to your company of that name, or makes the company and
    links them.
  - Deleting a company says how many people are linked to it, and that
    they keep its name as text.
  - A person is linked to any number of your companies, each link with
    the title they have there. `GET /people/{id}/companies`,
    `PUT` and `DELETE /people/{id}/companies/{company_id}`,
    `GET /people/company-links`. A company answers its people
    (`GET /companies/{id}` → `people`).
  - **The link replaces the text line.** A link to the company a
    person's own company line names takes the line off, and their
    position goes onto the link. A line that names something else stays.
  - **Suggestions from the lines you typed**: `GET
    /companies/suggestions` lists each company line your people carry,
    who carries it, and which of your companies has that name.
    `POST /companies/link-line` links everyone on a line to one company,
    an existing one or a new one named as the line. Nothing is ever made
    from a line without that request.
  - **Deleting a company gives its name back**: each person linked to it
    who has no company line gets the company's name as one, and their
    title there as the position when they have none.
  - The merge tool moves the other person's links to the one kept, and
    says so in the plan. Together linked to more than 20 companies, the
    merge is refused.
  - The people search finds a person by the name of a company they are
    linked to.
  - Backup **format 17** carries the links. A restore of an older
    archive keeps the live links whose person and company are both
    there afterwards. Releases before this one refuse a format-17
    archive.
  - Account numbers (the other half of the planned slice) are split into
    a slice of their own.

### Security
- A link's two ends belong to one account, and the database refuses any
  other (migration 060: both foreign keys name the row by id and
  owner), for every writer, a restore included. Both ends are owner
  only with no admin bypass: another account's person or company
  answers like a missing one. A link never rides on a membership, so an
  account a Project is shared with still sees a member's name and role
  only.

## [3.35.0] - 2026-11-28

### Added
- **Companies** (S10a, #368; ONTOLOGY §8). A registry of organisations
  beside People: a record, not a node, and not the free-text company
  line on a person (which is unchanged).
  - **Companies** in the sidebar and the command palette ("Go to
    Companies"). `/companies` lists yours, with a filter box that finds
    a company by any of its names, its industry, its website or its
    description. `/companies/{id}` is a company's page: its names, its
    website and key links as links, its contact details, its notes as
    Markdown.
  - One editor for a new company and an edit. A website or a key link
    typed without `https://` gets it. What you type is kept on this
    device while the dialog is open and offered again after a reload;
    Escape with changes can be undone.
  - While you type a website, the editor names your other companies at
    that domain. It is a warning: the save goes through.
  - `GET`/`POST /api/companies`, `GET`/`PUT`/`DELETE /api/companies/{id}`.
    A company has a name (the only required field), a legal name,
    alternate names, a website, an industry, a short description, labeled
    emails, phones and addresses, a time zone, key links (a payroll
    portal, a help desk) and free Markdown.
  - The domain is a **warning**, never a refusal: a company's answer
    names your other companies whose website has the same host, and
    `POST /api/companies/same-domain` answers the same for a website as
    typed (at most 20 are named). No save is refused for it.
  - A save carries the version it was made from (`expected_updated_at`,
    required, the `updated_at` as read, to the microsecond): from a page
    that is out of date it is a 412 and writes nothing.
  - The list's cards carry the legal and alternate names too, so the
    page can filter on them without a search request.
- Migration 059 adds the `companies` table. It touches no person.

### Changed
- **Backup format 16.** An archive carries every account's companies, in
  full. A release before this one refuses a format-16 archive. An archive
  of format 3 to 15 still restores; it holds no company, so the companies
  there now are left as they are, and the restore preview says so.
- Deleting an account deletes its companies; the preview counts them.

### Fixed
- A person's notes or address holding a NUL character answered 500. It
  is a 422 now, as for a company's text.
- **The person editor** (found by the review of the Companies page):
  - A form brought back with Undo right after a merge, before the page
    had read the person again, could be saved over the merge. A save
    now carries the version its values were read at, and such a save is
    refused ("changed somewhere else").
  - Undo pressed after the dialog had been opened again loaded the old
    form over the one in use. It now does nothing then.
  - Leaving the page while a save was on its way kept a draft of what
    had just been saved, offered again on the next visit (and the app
    could stop responding to input). The draft now goes with the save.
  - A save's answer now acts only on the opening of the dialog it was
    pressed in. Cancelled and opened again while a save was on its way,
    the dialog was closed by the late answer and what had been typed
    since was dropped, draft included; and Undo pressed while a merge
    asked from the editor was on screen loaded the old form over the
    one that came back.
  - A save refused because the person changed elsewhere no longer says
    "what you typed is kept on this device" when nothing was typed.
- **A company's page**: Edit pressed right after a save, before the page
  had read the company again, opened the form on the values from before
  the save, and saving it was refused as "changed somewhere else". The
  page now starts from what the save answered.
- **The person and company editors**: leaving the page while a save was
  on its way and coming back before the answer reopened the form from
  its draft, with what was being saved; a second Save then made a second
  person or company. The draft is not offered while its save is on its
  way.
- **The merge dialog and the close-a-project confirmation**:
  - A request that never gets an answer no longer leaves the dialog
    locked with no way out. After 15 seconds it says there is no answer
    yet and Go back works again; if the answer comes after that, a
    message says the change went through.
  - A plan that can't be read says so, in place of "Couldn't merge".
  - The two are never on screen together.

### Security
- A company is its owner's alone: never shared, and the admin role does
  not reach it. Someone else's company answers exactly as a missing one
  does. No route takes typed text in a query string, and nothing of a
  company is logged, sent to a webhook, indexed for search or exported.
- A website and a key link must be `http://` or `https://` addresses, on
  a save and on a restore: they are shown as links.

## [3.34.0] - 2026-11-27

### Changed

- Brief editor (#317): Pitch and Points now carry a help line that stays
  visible once the field has text. Pitch says it takes Markdown; Points says
  one point per line and counts, as you type, how many points the text will
  save as (and warns past the limit of 20). Points also accept a numbered
  list (`1.`, `1)`) and open task boxes (`- [ ]`) as list markers, like the
  Status-section move already did; `-`, `*` and `+` were already accepted.

## [3.33.0] - 2026-11-27

### Added
- **Merge two records of one person** (S8c, #363; ONTOLOGY §7.1).
  - From a person's page (the merge button), from the notice when an
    edit of a saved person uses an address another has ("Merge with
    them…", in place of "isn't available yet"), and from Data health's
    list of people who share an address.
  - You choose the other person, can swap which one is kept, and read
    what the merge would do before anything is written: what is added,
    the line kept in the notes, memberships moved and joined, where the
    other is mentioned. If either was changed meanwhile, the plan is
    shown again. There is no undo; a backup from before has both.
  - A merge started from the edit notice does not save the other
    changes typed there, and the notice says so. Going back from the
    merge returns to the edit with what was typed.
- **Merging two saved people, in the API** (S8c, #363; ONTOLOGY §7.1).
  - `GET /api/people/{id}/merge?from=` answers what the merge would do,
    and `POST /api/people/{id}/merge` carries it out if that is still
    the plan. One transaction; owner only.
  - The kept person's values stand, blanks are filled, lists grow. What
    the one who goes had otherwise (a name, a company, a position) is
    kept as one line in the kept person's notes.
  - Their memberships move. Where both are on one node, the kept
    person's role stands, the notes are joined, and the other role is
    said in the plan.
  - **No text is changed.** The id of the one who goes becomes an alias
    of the one kept (migration 058): every mention of either shows the
    kept person, in old versions and on other people's nodes too.
  - A merge that would pass a limit (10 entries in a list, 10,000
    characters of notes) is refused in words. An address a third person
    lists too is left out and said.
  - A merge that meets a save, a delete, an account's removal or a
    restore in progress gives way: it is tried once more, and if it is
    still in the way it says to try again, with nothing written. The
    other operation is never the one ended.
  - Backup format 15 carries the aliases; older archives still restore.

### Changed
- Editing a person now sends the version the page read. An edit left
  open in a tab while the person was changed elsewhere, or merged, is
  not saved: the form says so and what to do, and what was typed is
  kept on the device for after the reload.
- An unsaved edit of a person that the device kept, offered again after
  the person was changed elsewhere, now holds only what was typed, on
  the person as they are now. It used to hold the whole form as it was
  read, so saving it wrote the older values back over the change (and
  would have undone a merge). A field that was changed is still kept
  whole, as typed: the notice says to check the lists and the notes.
  The same holds for an edit brought back by Undo, or by going back
  from the merge dialog, after the person was changed meanwhile.
- What was typed in an edit stays on the device while the merge dialog
  stands in for the editor: a reload there no longer loses it.
- When a merge's plan changed and is shown again, Merge ignores a press
  for a moment, so a second press meant for the old plan confirms
  nothing unread; the two people's details are read again with the plan.
- Undo of a discarded edit closes an open merge dialog first.
- A merge's plan no longer speaks of notes on a shared node when
  neither has any, of a line added to the notes when it is there
  already, or of the kept person "having" a company that differs.
- A mention written with the ID of someone since merged away links to
  the person kept.
- Data health's advice for people who share an address now starts with
  merging them.
- `PUT /api/people/{id}` takes `expected_updated_at`: a save from a tab
  that is out of date is refused (412) instead of writing over what
  changed. A save that sends none still goes through, except over a
  person someone was merged into.

### Security
- `cookie` 0.18.3 and `url` 2.5.9, for RUSTSEC-2026-0594 (private cookie
  nonces could repeat in a process that forks; the API does not fork)
  and RUSTSEC-2026-0592 (a stack overflow in `Url::origin()` on nested
  `blob:` addresses).
- A merge is its owner's alone, with no admin bypass: an id of another
  account, in either place, reads like a missing person, and is never
  locked or waited on.
- A person is named to a reader only under the ids the text in front
  of them holds, under the same rule as any name. A text that holds
  only the id of someone merged away never tells anyone but the
  person's owner what their id is now.

## [3.32.0] - 2026-11-19

### Added
- **Mention a person by typing `@`** (S9, #360; ONTOLOGY §7.3), in a
  node's body or in a note.
  - A list of your People opens at the editor, with name and email.
    People are offered by name, or by the start of an email address.
    Up and Down choose, Enter or Tab picks, Escape closes it, and
    Ctrl+Z takes a pick back. Enter picks only when a name matches what
    you typed: `@` followed straight by Enter is a new line, and an
    email address typed in text opens nothing.
  - The page shows the person's current name as a link to their card.
    Their card lists where they are mentioned ("Mentioned in").
  - Someone you share the node with sees the name as plain text and
    nothing else of the person.
  - A mention is made by picking the person (or typing their token)
    yourself. If someone else takes your mention out of a shared text
    and puts it back, or you put back an old version, it shows as
    unresolved until you mention them again.
  - After a rename the page shows the new name at once. The name in the
    raw text stays as typed, in a body and in a note alike.
  - Deleting a person leaves the name as typed in the text, no longer a
    link; the confirmation says so.
  - Search finds a mention by the name as typed. Task titles, Briefs,
    captures and templates are not places for mentions: a token there
    reads "@name".
- **Mentions in the API** (S9, #360):
  - `GET /api/nodes/{id}`, the note lists and the note writes answer
    with the people their text mentions, as the reader may know them
    (`mentions`: id, name, and whether the person is the reader's own).
  - `GET /api/people/{id}/mentions`: "Mentioned in", for the person's
    owner, listing only nodes they can open.
  - Migration 057 adds two tables that record which mentions are real.
    Backup format 14 carries them; older archives still restore.

### Security
- **A mention never tells a reader more than a name, and nobody can
  look a name up.**
  - A save makes a mention only for a token that save adds, of the
    saver's own People. A token typed or pasted with someone else's id
    names nobody: not for the one who typed it, and not when that
    person's owner later saves, restores or copies the text.
  - A person is named to another reader only while the person's owner
    can still open the node.
  - There is no lookup of a name by id: names come only with text the
    reader may already read.
  - Mentions are saved in the transaction that saves the text.
  - A mention is shown only where Markdown reads a link, and a name
    is written as words on the page. The sanitizer runs last, on
    everything, and its result is checked: if a mention did not come
    out as the element written for it (raw HTML can swallow what
    follows it into an attribute), the text is shown with its raw HTML
    as plain text. That element carries a class made at random for each
    render, so nobody can type it.
  - Nothing writes a person's current name into a text: a mention's
    label stays as it was when picked, and the page shows the current
    name.
- **The text scanners are linear.** The wiki-link and code-span
  scanners, which run on every save, were quadratic on text made to be
  slow (a megabyte of `[[` took most of a minute of the server's time).

## [3.31.0] - 2026-11-18

### Added
- **At an email collision, what you typed can be added to the person
  who has the address** (S8b of the ontology programme, #357; ONTOLOGY
  §7.1: "open the existing record or merge into it"). When a new person
  is refused because their address is someone's, the notice has a button
  for each person it names: "Add what I typed to them".
  - It opens that person's editor with what you typed added, **for
    review**. Their own values are kept, a blank company or position is
    filled, new emails, phones and addresses are added, and the lines of
    your notes that they don't have follow theirs. Nothing is saved
    until you press Save.
  - The review says what was added, and what you typed that differs
    from theirs (a name, a company): that is not used, and it is how a
    wrong match shows. Added rows and fields are marked, for as long as
    they hold what was added.
  - If this device had kept an unsaved edit of that person, the
    additions go on top of it, and the review says so.
  - Backing out loses nothing you typed: Discard leaves the person as
    they were, and the new-person dialog comes back with what you
    typed. It is dropped once the other person is saved, or when they
    already had everything you typed (the app says so and opens them).
    If this device can't keep what you typed (its storage is full or
    blocked), nothing is carried over, and the app says so.
  - The same phone number in another format is not added twice. An
    address that belongs to a third person is left out, and said.
  - **On a Project** the notice has "Add {name} here" instead: the
    person who has the address is put on the Project with the role and
    note you typed, and no second person is made. The other details you
    typed are not added to them and are not kept, and the notice says
    so. Someone already there is said, not offered. The dialog closes
    only once the add has gone through, so a failure loses nothing; an
    answer that comes after you cancelled and opened the dialog again
    leaves the new one alone.
  - Editing a saved person and adding another saved person's address
    is still refused; the notice now says that merging two saved people
    isn't available yet.
  - It is done in the browser, as an ordinary edit of the existing
    person: no new API, and the database's email rule still decides.

### Fixed
- **The notice of a refused save stays in view.** Since 3.30.0 the
  keyboard goes to the marked address, and in a short window that
  scrolled the notice away. When the marked row doesn't fit under the
  notice, the keyboard now goes to the notice, and Tab leads on from it.
- The person picker on a node is no longer rebuilt, taking the keyboard
  with it, each time the node's people are read again.
- A person save the API refuses for a reason it explains (a list over
  its limit) reads as that sentence, not "server error 422".

### Documentation
- ONTOLOGY §7.1 and its decision log say what a collision offers; the
  rules for the notice, the carry-over and its tests are in
  `.claude/rules/` (`leptos.md`, `e2e.md`), with a note for the merge
  tool in `api.md`. The in-app help's People entry says it too.

## [3.30.0] - 2026-11-18

### Changed
- **Email is identity: the same address is one person** (S8a of the
  ontology programme, #353; ONTOLOGY §7.1). A save that would give a
  second person an email address is refused. Until now the app warned,
  and "Save anyway" saved.
  - **The editor says whose address it is**, with a way to open that
    person, and offers no way round. The row that holds the address is
    marked. The same address twice on one person is refused too, in the
    dialog before anything is sent. What was typed is kept when you
    open the other person.
  - An address pasted with a wrapper (`mailto:…`, `<…>`) or with one of
    the usual characters that take no space on screen (a zero-width
    space, a direction mark) is refused: the common ways one mailbox
    gets saved twice. A look-alike letter of another script is still a
    different address.
  - **People who already share an address stay as they are** and can
    still be edited (owner decision, 2026-11-18); nobody can *add* an
    address another person has. Data health lists them under "People
    who share an email address".
  - "The same address" ignores the spaces around it and the case of
    ASCII letters. Nothing else: no mail provider's own rules.
  - `POST /api/people` and `PUT /api/people/{id}` answer **409** with
    `matches` (the caller's own people who have the address), as the
    warning did; `?confirm=true` is ignored. An address twice on one
    person is **422**.
  - A restore brings back the pairs its archive holds, and its preview
    says how many people share an address.
  - Migration 056 adds the rule to the database, for every writer, and
    changes no row. No backup format change.

### Security
- The email rule is per account, like the People registry itself: two
  accounts may hold the same address and neither is told. The admin's
  Data health count is the accounts' own counts added up. The
  database's refusal names no address and no person.

## [3.29.1] - 2026-11-18

### Security
- **Only a Project's owner moves a task to another person's Project**
  (#351; ONTOLOGY §14, §9.3; owner decision of 2026-11-18). Edit rights
  on both Projects used to be enough, so someone a Project was shared
  with could move its tasks to a Project of their own. They kept the
  task after the share ended, and as the owner of its new Project they
  were told how many of its prerequisites they can't see (the gap
  3.29.0 left open). Such a move is now refused with a 403 and nothing
  is written. Moving a task between Projects of the same owner is
  unchanged. "The owner" is the account the Project belongs to; an
  admin may still move any task.
- **The production proxy's access log no longer keeps what was typed
  into a search.** It wrote each request's whole first line, query
  string included (`/api/people?q=…`, `/api/search?q=…`, and the sign-in
  callback's `code`), and the Referer. It now writes the path alone.
  nginx's error log still names the request line of a request it
  refuses or fails. The proxies of a local or Kubernetes setup keep
  their image's default format.
- **Postgres logs an error's message and not its detail**
  (`log_error_verbosity=terse`). A CHECK or a unique index that refused
  a row wrote the row, or its key, to the database's log: a Person's
  contact details on a restore of a bad archive, a node's title on a
  duplicate. A value quoted in the message itself, and the text of a
  statement written with literals, are still logged; the app sends its
  values as parameters. Also gone from that log: which rows deadlocked,
  and which trigger raised.
  - **Deploying this restarts the database** for a few seconds: its
    command line changed, so Compose recreates its container. The data
    is on its volume.

### Changed
- Data health's "Move to a Project" says a refusal in the API's own
  words, not "server error 403".

## [3.29.0] - 2026-11-17

### Security
- **A node's links that its owner isn't shown can be found and removed**
  (#349; ONTOLOGY §14, §6.2, §6.4). Someone a node is shared with can
  link it to a node of their own that its owner can't see, and a link
  becomes hidden when a share on its other end ends. Such a link was in
  no list of the owner's, still decided which new links were refused as
  loops, and since 3.28.0 made the node read as "Blocked" to whoever
  could see both ends.
  - **Whoever may edit a node is told how many of its links they aren't
    shown**: a marker in the page header and a line in Connections.
    Never which links, to what, or who made them. A viewer is told
    nothing.
  - **They can remove them together**, after a confirmation. The answer
    says how many went.
  - A link counts only when **neither the reader nor the node's owner**
    can see its other end, so this never reaches the owner's own private
    links. It covers links made by hand from the node and a "related to"
    link either way; not a hidden home (the Home row frees it), not
    another node's link into this one, and never a wiki link.
  - `GET /api/nodes/{id}` answers `links_not_shown` (0 for anyone who
    may not edit the node). New `DELETE /api/nodes/{id}/edges/not-shown`
    (editor) answers `removed` and `links_not_shown`.
  - No migration, and nothing new in a backup.
- **An editor of a shared Project is no longer told of the owner's
  private prerequisites while the task is on that Project** (#349;
  ONTOLOGY §9.3). Since 3.26.0 a task's "prerequisites not shown"
  counted every prerequisite hidden from the reader. For an editor of a
  shared Project that included tasks on the owner's own private
  Projects: they were told how many there were and could remove those
  links. A prerequisite now counts only when the Project's owner isn't
  shown it either, and one in the trash on the owner's private Project
  is the owner's like a live one.
  - Still open: someone who may edit a task can move it to a Project of
    their own, and is then told that count as the Project's owner. It
    waits on the owner's decision about who may move a task out of a
    shared Project.
- "The node's owner" in both rules is the account the node belongs to.
  A second owner by grant counts as an editor here, and what an admin
  can open only by role doesn't count as seen.

## [3.28.0] - 2026-11-17

### Added
- **Blockers** (S7b of the ontology programme, #346; ONTOLOGY §6.4,
  §9.3, §14): what a node or a task waits for, said and never enforced.
  - **A node that waits for something unfinished says "Blocked"** in
    its page header. The chip opens Connections.
  - **"Depends on" says what is met**: each row reads "Met", or what the
    other node is ("Active", "Draft", "Cancelled", "Archived"), and
    what is not met comes first.
  - **"Further down the chain"**, under it, lists what those wait for
    in turn, each with the dependency of this node it comes through.
  - **Dashboard and Focus cards say "Blocked"**, and count the
    Project's tasks still to do that wait for another task. No card
    moves because of it.
  - **The task editor** lists what a task's prerequisites wait for in
    turn, under "Blocked by".
  - `GET /api/nodes/{id}` answers `blocked_by`: how many of the node's
    own `depends_on` links lead to a node that is not met, among those
    the caller can see. A dependency is met by a complete Project, a
    Published Article or a Reference that is not archived. A node says
    "Blocked" only while it still waits itself: one that is finished or
    available (a Published Article, a Reference) does not.
  - New `GET /api/nodes/{id}/blockers`: what those dependencies wait
    for in turn (`also`), each with the node's own dependency it comes
    through, and `truncated` when there are more than 100 links to read
    (the node's own unmet dependencies count among the 100).
  - `GET /api/dashboard/projects` and `GET /api/focus` answer, per
    card, `blocked_by` and `blocked_tasks`: how many of the Project's
    tasks still to do wait for a task that is not done.
  - `GET /api/tasks/{id}/dependencies` answers `also`: what the task's
    prerequisites wait for in turn, and `also_truncated` past 100 links.
  - No migration, and nothing new in a backup.

### Security
- **A chain of blockers shows only what its reader could open hop by
  hop.** It goes only through links whose two ends they can view, stops
  at a node or a task they can't see and shows nothing beyond it, so it
  can't tell someone that a hidden node exists. Every count is made for
  the caller: a dependency on a node they can't see is not counted.

## [3.27.1] - 2026-11-17

### Changed
- **"Add Edge" is offered only to someone who may add a link**: the
  node's owner, an admin, or someone it is shared with as an editor.
  A viewer used to be shown the form and got a refusal. The page reads
  the reader's own grant when Connections is opened; if that can't be
  read, the form is not offered. The server's check is unchanged.

## [3.27.0] - 2026-11-17

### Added
- **A node's links say what they mean** (S7a of the ontology programme,
  #342; ONTOLOGY §6.3, §6.5, §14).
  - **Connections is in named groups**, each shown only when it has
    links: Contains, Sources (an Article's **Bibliography**), **Used
    in**, Derived from, **Descendants**, Depends on, Needed by, Related,
    Mentions and Mentioned in. A row shows the other node's kind and
    title and the link's label. A node that is archived, or a Project
    that is complete or cancelled, comes last and says so. A long group
    shows its first twelve rows and a "Show more".
  - **Deleting a node that nodes in use still draw on as a source warns
    first**, on a line of its own above what the delete destroys. It
    never stops the delete.
  - **Archiving one says so too**, under the editor's state picker: how
    many nodes in use still draw on it, or that it couldn't be checked.
    Archiving is never held back.
  - **Data health can fix the "Derived from an Area" links**: make the
    Area the node's home, link a Reference as a source of the Area, or
    remove the link. One by one, or "Fix all", which first says how many
    of each it will do. A node filed under two Areas gets one home from
    "Fix all" (the first listed); the other link is left to decide.
  - `GET /api/nodes/{id}/edges` answers, for each end of a link, its
    kind, its status and a Project's state (`source_node`,
    `target_node`), and `may_remove`: whether the caller may remove the
    link, by the rule `DELETE /api/edges/{id}` applies.
  - `GET /api/nodes/deletion-preview` answers `still_used_by`: how many
    `references` links into the nodes come from nodes still in use that
    will stay. It is a warning, apart from what the delete destroys. "In
    use" is not archived, and not a complete or cancelled Project.
  - `POST /api/edges/{id}/convert` takes `reverse: true`: the new link
    runs from the old target. It needs edit rights on that node.
  - Data health has a new rule, **"Derived from an Area"**: links of
    that shape were made by hand to file a node under an Area before a
    node had a home. Each item says what it should become.

### Changed
- **"Linked Here" is now "Unlinked Mentions".** The nodes that link to a
  node are in its Connections, each under what its link means. The
  section keeps the tool that finds nodes naming this one in plain text
  and turns the mention into a `[[link]]`.
- **A link's remove button shows only to someone who may remove it.**
  Every reader used to see it on every row and get a refusal.
- A node's home is the Home row of Connections and no longer a second
  row in the list under it. Two cases keep it in the list: a Reference
  with a home from before the rule, and a reader who may remove the
  home's link but has no buttons on the row (a shared editor of the
  node).
- The Home row says when it couldn't load, with a retry. It used to
  show nothing, which read as "no home".
- Unlinked Mentions reads further search matches when the first ones
  are all nodes that already link here, and an empty list says when
  there were more matches than it checked.
- Data health's bulk fixes keep their pace per request, and a bulk fix
  does not start while a row's own fix is still on its way.
- The node page reads a node's links once for both sections.
- Linking a mention saves against the text it read: a change made in
  another tab meanwhile is not written over.
- **Nothing is derived from an Area** (ONTOLOGY §6.5). `POST /api/edges`
  refuses a `derived_from` link whose target is an Area (**422**): a
  node that belongs to an Area has it as its home. Existing links are
  kept and listed in Data health; none is changed by the upgrade.

### Security
- **A count of what still uses a node counts only what its reader can
  see.** The delete warning never counts a link from a node the caller
  can't view, so it can understate and can't be used to learn that a
  hidden node exists.
- `may_remove` is read for the caller's own grants (an admin always):
  the page stops offering a remove that would be refused. It adds no
  right.
- Data health's "Derived from an Area" says whether the filed node has
  a home only as the node's own page would: an editor of the node is
  told of any home, anyone else only of one they can see.
- "Make the Area its home" adds the home with the call that refuses a
  second home, not the one that replaces a home: a node given a home
  since the report was read keeps it.

## [3.26.1] - 2026-11-16

### Security
- **A task's webhook events follow its node's rights.** `task.created`,
  `task.updated` and `task.deleted` go to the webhooks of the task's
  author. They used to go there whatever that person's rights on the
  task's node now: someone whose share had ended kept hearing about each
  change to the tasks they had written there (the event, the node's id,
  who made the change and when; never the title). Now an event is sent
  only while the author can still see the node: they own it or hold a
  grant on it, the rule the task lists use (ONTOLOGY §14, owner ruling of
  2026-11-10: a task follows its node's rights, not its author's).
  - An admin's webhooks hear about their tasks on nodes they own or were
    given, and no longer about tasks they wrote on other people's nodes
    without a grant: the admin role is in the token of a request, and a
    webhook is sent for someone who is not making one.
  - If the server can't tell who sees the node, nothing is sent. A task
    moved onto a node its author can't see is no longer told to them.
  - Sending an event reads only the receiving account's webhooks; it
    used to read every account's, addresses and secrets included, and
    pick out the receiver's afterwards.
  - Node events are unchanged: they go to the node's owner.

## [3.26.0] - 2026-11-16

### Added
- **A task can wait for another task** (S5d of the ontology programme,
  #338; ONTOLOGY §9.3, §6.4: "hard prerequisites, surfaced as blockers,
  never enforced, cycles rejected").
  - A task may depend on any task its person can see, in any Project
    (owner decision, 2026-11-16). A prerequisite holds a task back until
    it is Done; a Cancelled one never lets it go.
  - **In the app:** a task's editor lists what it waits for ("Blocked
    by"), with a picker to add a task and a button to remove one, and
    what waits for it ("Blocks"). A change there applies at once. A task
    that still waits for another shows "Blocked" on the node page and in
    My Day. Someone who may only view a task sees what blocks it and no
    controls.
  - **Nothing is enforced or reordered.** A blocked task keeps its place
    in My Day and every list and can be completed.
  - `GET /api/tasks/{id}/dependencies` answers `blocked_by` (the tasks it
    waits for), `blocks` (the tasks that wait for it), `may_edit` and
    `not_shown`. `POST` adds one (`{"depends_on": "<task id>"}`), and
    `DELETE /api/tasks/{id}/dependencies/{other}` removes one; both
    answer with the fresh lists. Adding takes edit rights on the task
    that waits and view rights on the other; removing takes edit rights
    on the task that waits.
  - A loop is refused (**422**), and so is a task waiting for itself; a
    repeat is **409**. A task waits for at most 50 tasks, every link
    counted. No webhook is sent for a dependency: the task itself is
    unchanged.
  - `GET /api/tasks/{id}/dependencies/candidates?q=` lists what the
    picker offers: tasks still to do on Projects the caller owns or was
    given, the same Project's first, never one that would make a loop.
  - The task lists carry `blocked_by`, the number of prerequisites that
    still hold a task back: `GET /api/nodes/{id}/tasks`, My Day, the
    backlog and the calendar.
  - A prerequisite in the trash neither shows nor counts; restoring it
    brings the link back. Moving a task keeps its links.
  - Migration 055 adds `task_dependencies`. No task is changed.
  - **Backup format 13**: an archive holds the links between its tasks.
    A restore leaves out a link to a task it doesn't bring back, and any
    loop, and the preview says how many. Archives of formats 3 to 12
    still restore. **A release before 3.26 refuses a 3.26 archive**: it
    would restore it without the dependencies and say nothing.

### Security
- **A task dependency shows only what its reader can see.** A
  prerequisite on a Project the reader can't view is not listed and not
  counted for them, and on add and on remove it answers exactly like a
  task that doesn't exist (404). The other task is looked at only after
  the caller has shown they may edit the task that waits.
  - **A prerequisite nobody is shown can't be left behind.** Such a link
    (to a task in the trash, or on a Project its reader can't see) still
    decides which dependencies are refused as loops. An editor of a
    shared Project could have tied two of its tasks together through a
    task of their own, and the Project's owner could neither see why nor
    undo it, even after ending the share. So someone who may edit a task
    is told how many of its prerequisites they aren't shown (`not_shown`;
    never which, and 0 for anyone who may only view the task), and
    `DELETE /api/tasks/{id}/dependencies/not-shown` removes them. It is
    the rule a home its reader can't see already has.
  - The limit of 50 counts every link of the task, so it can't be
    stepped round through the trash. Adding holds one lock for every
    account's dependencies; it gives up after two seconds with **409**
    ("try again"), and never waits on a connection behind a stuck one.
  - An admin's picker is not widened: it offers the admin's own tasks and
    the ones shared with them, not every account's titles.
  - **What it can still tell:** the loop check has to look at every link,
    hidden ones included (a loop is not a storable state). Someone who
    may edit one task and view another can learn from a refusal that a
    chain of dependencies runs between them, never through which tasks.
    Node links (`depends_on`) have told the same since 3.1.0.

## [3.25.0] - 2026-11-16

### Changed
- **A task always has a Project** (S5c of the ontology programme, #335;
  ONTOLOGY §9.3: "exactly one Project. No orphan Tasks"). No page has
  made a task without one since Captures (3.5.0); now the API and the
  database don't allow it either.
  - `POST /api/tasks` refuses a body that names no `node_id` (**422**, "a
    task needs a Project"). It used to make a task on no node.
  - `PATCH /api/tasks/{id}` refuses `node_id: null` (**422**): a task can
    be moved to another Project, not taken off its own.
  - **A task with no Project becomes a capture** (§9.1: "the role of the
    orphan is played by a capture"), at the upgrade and when an older
    backup is restored. The capture keeps the task's id, owner, dates and
    trash state. Its text is the title; a task still to do with a due
    date has the date in front ("Fri 7 Nov 2025: call the bank"), and a
    finished one is marked "Done:" or "Cancelled:". Priority, My Day, list
    order and the completion date are not carried.
  - Migration 054 does that and makes `node_tasks.node_id` `NOT NULL`. A
    task on a node is not touched.
  - The restore preview says how many of a backup's tasks have no Project
    and will come back as captures, and counts them as captures.
  - The backup format stays 12: an archive holds the same things in the
    same places, so 3.24 can restore an archive made by this release.
  - The calendar's day composer creates its task through
    `POST /api/nodes/{id}/tasks`. Nothing a page does has changed.
  - A task's `node_id` in an API answer is always an id, never `null`
    (`Task.node_id` is a `NodeId` in the code). An archive's tasks are
    written exactly as before.
  - **Upgrading a self-hosted instance:** to see what will become a
    capture, run `SELECT title, status, due_date FROM node_tasks WHERE
    node_id IS NULL AND deleted_at IS NULL;` before you upgrade, and move
    any you want kept as tasks to a Project (Data health, "Tasks with no
    Project"). Stop the old API before the new one starts.

### Removed
- **Data health no longer has "Tasks with no Project"**: it can't happen
  any more. "Tasks outside a Project" stays, for a task that older data
  left on an Area, an Article or a Reference.
- `GET /api/tasks/inbox`. No page has called it since 3.7.0.

### Security
- **Detaching a task from its Project is refused.** An editor of a
  Project shared with them could take a task off it (`node_id: null`)
  and, if they had written it, keep it as their own after the share
  ended. What a person wrote on a shared node stays with the node
  (ONTOLOGY §14, owner ruling of 2026-11-10). The refusal is the same
  answer whether or not the task exists or is the caller's.
  - **Not changed:** an editor can still *move* a task to another Project
    they may edit, one of their own included. That takes editor rights on
    both Projects, as before.

### Tooling
- The e2e suite's task fixtures live on a Project (`createProject`,
  `addTask`, `tasksOf`, `deleteNodesByPrefix` in `e2e/tests/fixtures.ts`).
  Data health's task fixes are tested on the "Tasks outside a Project"
  card, served to the page over real tasks.
- The service worker's cache is `ember-trove-v19`: a Data health report
  cached by 3.24 names the retired rule.

## [3.24.0] - 2026-11-15

### Changed
- **Backup format 12**: an archive no longer carries a task's repeat rule
  or which task scheduled which. Older releases refuse a format-12
  archive. Archives of formats 3 to 11 still restore, and a task that
  repeated comes back as a one-time task.

### Removed
- **Tasks no longer repeat** (S5b of the ontology programme, #332;
  ONTOLOGY §9: a Task is a one-time action). The Repeat choice is gone
  from the add-task form and the task editor, and so is the repeat mark
  on a task. Completing a task no longer makes the next one, and
  reopening a task no longer deletes one.
  - **A task that repeated becomes a one-time task.** Nothing else about
    it changes: its title, state, dates, project and place in a list
    stay. Migration 053 drops `node_tasks.recurrence` and
    `node_tasks.recurrence_parent_id`; no task is removed.
  - `Task`, `CreateTaskRequest` and `UpdateTaskRequest` no longer have
    `recurrence`, and `UpdateTaskRequest` no longer has `today`. A
    request that still sends them is accepted and they are ignored: a
    tab left open across the upgrade still shows Repeat, and a task saved
    from it is a one-time task.
  - The known fault of a monthly task on the 29th to the 31st settling on
    the 28th goes with the feature.
  - **Upgrading a self-hosted instance:** to see what repeats before you
    upgrade, run `SELECT title, recurrence FROM node_tasks WHERE
    recurrence IS NOT NULL AND deleted_at IS NULL;`. The rules are not
    kept anywhere after the migration; take a database backup first if
    you want them. Stop the old API before the new one starts: the old
    one can't read the table once the columns are gone.

## [3.23.0] - 2026-11-15

### Added
- **History** (S6d of the ontology programme, #329; ONTOLOGY §9.2, §10).
  - **The Notes section of a node's page is now History**, on every
    kind: the node's notes, and between them what happened to it (a
    change of its status or state, a replaced Brief, what closing a
    project closed, a publish or an archive), each as one line at the
    moment it happened, newest first. A line that holds more opens: a
    cascade's shows the sub-projects and tasks it closed, a replaced
    Brief its old words. The add-note box is where it was.
  - **Activity is the audit trail** only: who created, edited, tagged,
    shared or exported the node. What History shows is no longer listed
    there too.
  - **"Version History" is now "Versions"**, and the editor's messages
    say "it stays in Versions". History means one thing.
  - **Edit and Delete on a note are offered where they work**: Edit to
    the note's author, Delete to them, the node's owner or an admin. The
    page used to offer Edit on any note to the node's owner, and the save
    answered "not found". The Notes feed follows the same rule and shows
    the "edited" mark too; its "Recently updated" order is "Recently
    edited".
  - When the changes can't be loaded, the notes still show, and the page
    says so. A note being edited is left alone when History reads again.
  - **A note's "edited" mark is now a fact.** `node_notes.edited_at`
    (migration 052) is set when a note's words change and by nothing
    else. The mark used to be worked out from a date that a delete and
    Undo, or a colour change, also moved. A note's own date never moves.
    Notes that show "edited" today keep the mark (owner decision).
  - **Notes say what you may do with each one.** `GET
    /api/nodes/{id}/notes` and the notes feed answer with `may_edit` (you
    wrote it and may still edit its node) and `may_remove` (that, or you
    own the node, or are an admin), from the same rules the writes apply.
  - **Publishing and archiving are recorded.** A move between Draft,
    Published and Archived is written to the node's History
    (`lifecycle_changed`), on every kind, from this release on. Earlier
    moves were not recorded and can't be recovered.
  - `GET /api/nodes/{id}/activity?scope=history|audit`: what occurred
    about the node (status, state, cascade, Brief and lifecycle changes),
    or who touched it (created, edited, tags, files, sharing, exports).
    Without `scope` it answers with everything, as before.
  - The notes feed's "Recently updated" order follows the date a note's
    words last changed, no longer the date its row was last written.

### Fixed
- Adding a note that fails to save now says so and keeps the text. It
  used to fail without a word.
- A tab left open across a release no longer loses a node's whole
  Activity or History list to one entry it doesn't know: that entry is
  skipped.

### Changed
- **Backup format 11**: a note carries `edited_at`. Older releases refuse
  a format-11 archive. Archives of formats 3 to 10 still restore: a note
  counts as edited by the rule the migration applied.

## [3.22.0] - 2026-11-14

### Added
- **Closing a project closes what is under it** (S6b and S6c of the
  ontology programme, #326; ONTOLOGY §4.1).
  - Declaring a Project complete or cancelled gives its sub-Projects that
    state, all the way down, and cancels the open and Waiting tasks on
    them. A cancelled task gets no completion date. Nothing is deleted,
    archived or hidden.
  - **You are shown the list first.** Choosing Complete or Cancelled on a
    project that has something under it opens a confirmation: the
    sub-Projects that close, the tasks that are cancelled (and how many
    are other people's), and what stays open because you can't edit it.
    "Go back" changes nothing. If what is under the project changes
    while the dialog is open, it shows the new list and asks again. A
    project with nothing under it closes at once, as before.
  - **A closed project that still has something open under it says so**
    on its page, with "Close them…", and Data health's *Still open under
    a closed project* offers the same. Both show the confirmation; nothing
    is closed until you confirm.
  - In the API: `GET /api/nodes/{id}/project-state/cascade`
    answers with the plan: the sub-Projects that close, the tasks that are
    cancelled (and how many are other people's), and the sub-Projects that
    stay open because you may not edit them. The plan carries a token;
    `PUT /api/nodes/{id}/project-state` takes it as `confirm`. Without it,
    or when what would close has changed since the plan was shown, the
    answer is 412 and nothing is written. A project with nothing under it
    closes as before.
  - **It acts only through your own grants.** A sub-Project you may only
    view stays open, with everything under it. The admin role does not
    widen this: an admin who closes someone's project closes, under it,
    only what the admin holds a grant of their own on (usually nothing).
  - **History** records it on every project it touched: which sub-Projects
    closed and which tasks were cancelled. A reader is shown a sub-Project's
    title only when they may view it, and an entry with nothing they may
    see is not shown to them.
  - **Re-opening affects the project alone.** What the cascade closed stays
    closed. While its master is closed, a sub-Project can't be made active,
    and a closed one can't be parked either (422): make the master active
    first. (An active sub-Project that was moved under a closed master may
    still be parked.)
  - **Webhooks**: `node.updated` for each project whose state changed, and
    `task.updated` for each project whose tasks were cancelled, to the
    hooks of those tasks' owners.
  - **A project closed earlier is not touched until you ask.** Declaring
    the state it already has still changes nothing. Data health's new rule,
    *Still open under a closed project*, lists your closed projects with
    open tasks or open sub-Projects.

### Fixed
- **Dialogs keep the keyboard after a click on their text.** A click on a
  dialog's wording or padding used to drop the focus to the page behind:
  Escape then acted on that page (on a project it left for the node
  list) and Tab walked out of the dialog. Every dialog's panel now keeps
  the focus.

### Changed
- A task reorder and an account deletion now take their task rows in id
  order, as the cascade does, so the three queue behind each other and
  can't deadlock.
- A state change waits at most 5 seconds for a row or for the project
  tree that something else holds, then answers 409 ("try again") with
  nothing written.

### Security
- The cascade's rights are the declaring person's own owner or editor
  grants (`repo::editable_by`), never the admin role. Its plan and its
  History entries name a node only to someone who may view it, and never
  count a hidden one. The refusal to re-open a sub-Project names no node
  and is not given for a master its editor can't view.
- **`rustix` 1.1.6** (RUSTSEC-2026-0486, flagged unsound: its xattr
  functions mark unwritten bytes as initialized when given a zero-length
  buffer). It is a transitive dependency (through `tar`, which the backup
  uses, and `tempfile`). `cargo audit` no longer lists it.

## [3.21.0] - 2026-11-13

### Added
- **Project states: active, parked, complete, cancelled (S6a of #204;
  #320).** A Project now carries a declared state beside its free-text
  status label. Complete and cancelled close it. **Parked** sets it aside
  on purpose: it stays yours and unfinished, and stops asking for
  attention.
  - **Set it on the Project's page**: the icon beside the status label
    opens the four states, each with what it does. A parked or closed
    project says so there, and since when ("Parked since Nov 13").
  - **Park from the dashboard too**: the pause button on a project's
    card. Parked projects wait in one "Parked" group under the Area
    groups, closed until you open it, each with a button to make it
    active again. Complete and cancelled projects leave the dashboard;
    the Projects list finds them with its new State filter.
  - **A parked project's tasks don't ask for attention either.** In My
    Day they are not carried over into Today and not listed under
    Overdue. They stay in the Backlog, marked "Project parked", and on
    the Project's page. A task you put in today's list yourself stays
    there. Make the project active and its tasks are back in the normal
    flow. The same holds for a complete or cancelled project.
  - **Focus shows active projects only.** A parked project drops out and
    comes back as it was, in its place and with its why-line, when it is
    made active again. Completing or cancelling a project takes it out of
    the Focus of the person who declared it, for good.
  - The state is declared, never worked out: not from the tasks, and not
    from the label. Changing the label to "Done" completes nothing.
  - The date a state was declared is kept. A state nobody has declared
    yet has no date: it is never made up.
  - A change of state is written to the project's History.
  - A duplicate of a project is a new, active project. If the original's
    label says it is done, cancelled or on hold, the copy starts with
    "Active" instead.
  - **Data health: "A status label that reads as another state".** It
    lists your projects whose state nobody has declared and whose label
    suggests a different one ("On hold", "Done, awaiting invoice"), with
    a button for the state the label means and one to keep the state the
    project has. Either settles the item.
  - API: `PUT /api/nodes/{id}/project-state` declares the state (an
    editor of the project); `GET /api/nodes` takes `project_state` as a
    filter; the task feeds carry each task's `project_state`.

### Changed
- **Existing projects got their state from their label, once** (owner
  decision, 2026-10-30): a label that is exactly Done, Complete or
  Completed made the project complete; Cancelled, Canceled or Abandoned
  made it cancelled; every other project is active. No label parked a
  project: parking is yours to declare. Nothing looks edited by this.
- **Backups are format 10**: a project carries its state and the date it
  was declared. An older release refuses a format-10 archive rather than
  drop them. Archives of formats 3 to 9 still restore; a project's state
  is then read from its label, as above.
- **Ticking a task in the Backlog no longer moves it into Today.**
  Completing a task that was carried over from an earlier day still counts
  it as done today. A task that was not carried over (a waiting one, or
  one of a parked project) now stays where it was when ticked; it used to
  appear in Today as done although it had never been there.
- Until the cascade is built (S6b, S6c), completing or cancelling a
  project changes the project alone: its tasks and sub-projects stay as
  they are (and go quiet in My Day, as above).
- A tab left open across this release should be reloaded: the app's
  cached shell is replaced (the task feeds and the dashboard carry new
  fields).

### Fixed
- **A status change's icon showed as the word "FLAG"** in a project's
  History and in the dashboard's recent activity. The icon was missing
  from the app's icon font.

## [3.20.0] - 2026-11-13

### Added
- **Task states: Open, Waiting, Done, Cancelled, and a completion date
  (S5a of #204; #314).**
  - **Waiting** is a new state: the task is on someone or something else.
    Set it in the task's editor, which now has a state picker: Open,
    Waiting, Cancelled. Done stays the checkbox. A waiting or cancelled
    task says so on its row.
  - **A waiting task doesn't ask for attention it can't use.** In My Day
    it is not carried over into Today and not listed under Overdue. It
    stays in the Backlog and on its Project page, with its due date. Set
    it back to Open and it returns to the normal flow.
  - **Cancelling a task** is possible in the app for the first time (it
    was API-only).
  - A task records **when it was completed**, shown on the Project page
    as "Done Nov 12". The date is set when the task becomes done and cleared
    if it is reopened. Tasks completed before this release have no date:
    it was never recorded, and is not made up.
  - The dashboard counts open, waiting, done and cancelled tasks, and
    each project's task list shows what can be acted on first, then what
    is waiting.

### Changed
- **"In progress" is gone as a task state**; such tasks are open (owner
  decision, 2026-10-30). Nothing in the app could set it. Production had
  none. The API still reads `in_progress` as open, and never writes it.
- **Backups are format 9**: tasks carry their completion date and may be
  waiting. An older release refuses a format-9 archive. Archives of
  formats 3 to 8 still restore.
- Migrations 049 and 050. They change no task's "last updated" time.

### Documentation
- **"Parked" is a Project state** (owner decision, 2026-11-12;
  `docs/ONTOLOGY.md` §4, §4.1, §15). A parked Project is set aside on
  purpose and should not occupy its person's immediate attention. It sits
  beside *active*, *complete* and *cancelled* and is not terminal. Nothing
  in the app changes yet: the state is built with the others, in the
  ontology programme's slice S6.

### Fixed
- **The shortcut help no longer lists `p` for pinning a node.** That key
  has done nothing since the node page's pin was removed (2026-04-10); the
  help and the README went on listing it. The README's shortcut table now
  matches the app: `/` and Ctrl/Cmd+K open the command palette, `d`
  duplicates the open node.

### Security
- **Two advisories cleared by patch updates** (`cargo audit` is clean
  again). Neither could be used against this app as it is built; both are
  updated all the same.
  - `ammonia` 4.2.4 → 4.2.5 (RUSTSEC-2026-0533, a mutation XSS through
    embedded SVG and MathML). It needs a sanitizer that allows a raw-text
    tag such as `style`, `script` or `iframe`; the two sanitizers here
    (`ui/src/markdown.rs`) allow none, nor `math` or `svg`.
  - `quinn-udp` 0.5.14 → 0.5.16 (RUSTSEC-2026-0538, a receive loop that
    can spin). It is an optional dependency of `reqwest` that is in
    `Cargo.lock` but not compiled into anything we build.

### Tooling
- **Rust 1.100.** The pinned toolchain moves from 1.97 to 1.100.0
  (`rust-toolchain.toml`, and `RUST_VERSION` in both Dockerfiles, so CI,
  the images and local builds use one compiler). No new lints and no code
  change.
- **Two e2e runs can share one machine.**
  `E2E_PROJECT=ember-e2e-b E2E_PORT=18003 ./scripts/e2e.sh` brings up a
  second stack beside one that is already running, instead of rebuilding
  it under whoever is using it. Only the second stack's UI gets a host
  port. The defaults, and CI, are unchanged.
- **CI lints the Postgres tests.** They sit behind the `pg-tests` feature,
  which the clippy job doesn't build, so an `unwrap` in a fixture went
  unseen. The repo-tests job now runs clippy with the feature.

## [3.19.0] - 2026-11-12

### Added
- **A node's home is in its page header.** A chip next to the status
  shows the Area (or parent project) the node belongs to, and links to it.
  For a node you can edit, the chip also sets, changes and removes the
  home; one with no home reads "No area or project". Until now the only
  place to set a home was inside the collapsed Connections section, and
  the dashboard groups projects by it.

### Removed
- **The dashboard no longer reads a Status section out of a project's
  body.** The Brief replaced it: the Status sections were moved into
  Briefs in 3.18.1. A card shows the Brief and the open tasks. A body
  that still has a `## Status` section keeps it, on the project page;
  the Brief editor still offers to move it.
  - `GET /api/dashboard/projects` and `GET /api/focus` no longer send
    `status_section`.

## [3.18.1] - 2026-11-11

### Changed
- **Every project's Status section becomes its Brief** (owner decision,
  2026-11-11). On the first start of this release, each project that has
  a `## Status` (or `## Project Status`) section in its body and no Brief
  gets that section as its Brief, and the section leaves the body. It
  runs once.
  - Prose becomes the pitch and list items the points. A section with
    sub-headings, or with more list items than a Brief has points, goes
    into the pitch as it was written.
  - The old body is kept in Version History, so each one can be restored.
  - The Brief is dated by when the project was last saved, not by today,
    so an old status shows as old ("May be out of date").
  - Left as they were: a project that already has a Brief, and a section
    too long for a Brief (over 4,000 characters). An empty Status heading
    is removed.
- **Moving a Status section into the Brief keeps more of its shape** (the
  editor's "Move it into the brief" uses the same rule): an indented line
  stays with its list item, a ticked item keeps its `[x]`, and a section
  with sub-headings moves as written.
- **A dashboard card shows the Brief, the Status section and the open
  tasks together.** A Brief used to replace the Status section on the
  card, so a project that had both showed only its Brief. Each block
  shows when the project has it.

## [3.18.0] - 2026-11-11

### Added
- **Focus: the projects that hold your attention (#282, proposal B).** The
  dashboard now leads with a **Focus** section: the projects you put
  there, in the order you choose. It is to projects what My Day is to
  tasks.
  - Add a project with the Focus button on its dashboard card or on its
    own page, and take it out the same way. A project shared with you can
    be in your Focus too.
  - Each Focus card shows the project's Brief, tasks and progress, how
    long it has been in Focus ("In focus 6d"), and an optional one-line
    **why now** ("Decision needed Friday"). Arrows move a card up or down.
  - Focus stays until you change it; nothing expires it. Past five
    projects the section says that Focus works best small. That is a
    hint, not a limit.
  - The age counts days by your own calendar. A why-line saved for a
    project that has left Focus (removed in another tab) is refused and
    does not put it back.
  - An archived project does not show in Focus and can't be added. It
    shows again if it is un-archived. The states "complete", "cancelled"
    and "parked" from the proposal don't exist in the app yet; they will
    leave Focus when they arrive.
  - API: `GET /api/focus`, `GET`/`PUT`/`DELETE /api/focus/{node_id}`,
    `PUT /api/focus/order`. Migration 048 (`project_focus`) is additive.

### Changed
- **Backups are format 8**: an archive carries every account's Focus. An
  older release refuses a format-8 archive. Restoring an older archive
  keeps the Focus entries of the projects it brings back.
- **The dashboard no longer jumps to the top** when you pin a project or
  change Focus: it reloads in place instead of showing its placeholder.

### Security
- **Focus is private to each person, with no admin bypass** (owner
  decision on #282, like captures and people). Every query matches the
  signed-in account, so nobody reads or changes another person's Focus or
  why-line, and a project's owner is never told who has it in Focus.
  - Putting a project in Focus needs the right to view it. A project you
    can't see answers exactly like one that doesn't exist (404), before
    its kind or the why-line is looked at.
  - The right is checked again on every read: when a share is taken back,
    the project leaves that person's Focus, and its title with it.
  - Focus writes nothing to a project's History and fires no webhook:
    both are shared with the project.
  - Deleting an account deletes its Focus. The why-line is never logged.

## [3.17.1] - 2026-11-11

### Changed
- **The Brief is the first thing on a Project page**, above the body. It
  was the first section under the body, so a long body pushed it out of
  sight.

## [3.17.0] - 2026-11-11

### Added
- **Project Brief, the UI (#282, part 2 of the Brief).** A Project page
  has a **Brief** section above its tasks: the headline, the pitch and the
  points, with when it was last updated. Whoever may edit the project
  writes, edits and removes it there (Ctrl/Cmd+Enter saves).
  - A Brief not updated for 14 days is marked "May be out of date".
    Nothing is hidden or blocked. The 14 days are fixed for now; they are
    not yet a setting.
  - If someone else saves the Brief while you are editing it, your save
    is refused, your text stays in the form, and you can load the latest.
  - **Move the Status section into the Brief.** When a project's body has
    a `## Status` (or `## Project Status`) section, the editor offers to
    move it: prose becomes the pitch, list items the points. On save the
    section leaves the body, so the story has one home (the body's
    earlier text is in Version History). It is offered only when the
    whole section fits a Brief.
  - The dashboard's project cards show the Brief (the first five points)
    in place of the Status section scraped from the body. A project
    without a Brief shows that section as before.

### Fixed
- **Restoring a version shows the restored body at once.** The page kept
  showing the body it had loaded until it was reloaded.

### Security
Three owner decisions on the 2026-11-10 audit (#281).
- **Revoking a share ends all of that person's access to the node.** They
  could still change or delete the notes and tasks they had written there,
  and those items stayed in their Notes page, My Day, calendar and
  backlog. Now a note or task follows its node's rights: its author
  changes it only while they can still edit the node, and it leaves their
  lists when they can no longer see the node. The items stay on the node.
  - A node's owner (or an admin) can delete any note on it. Deleting the
    node always removed them, so this adds no reach.
  - A person reduced to viewer can read their old notes and tasks there,
    and can't change them.
- **A backup no longer holds webhook addresses.** Many are credentials in
  themselves, and an admin can download an archive. After a restore, a
  webhook that still exists keeps its own address and secret. One that
  doesn't comes back switched off with a placeholder address, and its
  owner enters the real one again. The restore preview says how many are
  affected.
  - Backup format 7. Earlier releases refuse a format-7 archive; this one
    still restores formats 3 to 6.
  - **Archives made before this release still hold the addresses.** The
    automatic ones age out (the newest 10 are kept); delete older manual
    ones under Admin → Backup once a new backup exists.
- **Only an admin's invite creates an account.** Any owner of a node could
  share it with an address that had no account, which created one and
  sent that address an email from this installation. Now they are told
  the address has no account and that an administrator adds accounts;
  sharing with an existing account works as before.
  - Known cost: that message tells a node's owner whether an address has
    an account here. The API's rate limit bounds guessing.

## [3.16.1] - 2026-11-10

### Security
The last items of the 2026-11-10 audit that needed no decision (#281).
- **An id can no longer be tested for existence.** A request for a task,
  file, link, grant, tag, template or node address that exists but isn't
  yours used to be answered "not allowed", while one that doesn't exist
  was "not found". Both are "not found" now, word for word. Someone who
  can already see the thing (a viewer who tries to edit) is still told
  "not allowed".
- **A shared node's link count is of the links you can see.** It counted
  every link, so an editor of a shared node could find out whether its
  owner had a node with a title they guessed.
- **Webhook deliveries are bounded:** at most 32 in flight at once across
  the server, each given 20 seconds. One that waits more than 30 seconds
  for its turn is dropped and logged.

### Changed
- The node list counts links for the nodes on the page only. It used to
  count every link in the database on each load.

## [3.16.0] - 2026-11-10

### Added
- **Project Brief, backend (#282, part 1 of the Brief).** A Project can
  carry one current Brief: an optional one-line headline, a pitch and up
  to 20 points. `GET/PUT/DELETE /api/nodes/{id}/brief`: viewers read it,
  editors write it, Projects only (§3.2). A save by the same person within
  15 minutes of when the Brief was stated corrects it in place; any later
  save, or one by someone else, supersedes it, and the old Brief becomes a
  `brief_superseded` History entry in the same transaction. Saves carry
  `expected_updated_at`, so a stale editor gets 412 instead of
  overwriting; removing a Brief needs the version too. The project dashboard returns each project's Brief, and
  History shows replaced Briefs. Migration 046 (`project_briefs`,
  additive). The Brief section, the stale marker, the dashboard rendering
  and "Move Status section into Brief" follow in the UI part.

- Deleting a Project says so when its Brief goes with it: the delete
  confirmation counts "1 brief" beside the tasks, notes and files.
- **Backups are format 6**: they carry Project Briefs. This release
  restores formats 3 to 6. A release before it refuses a format-6 backup,
  where it would otherwise have restored one without its Briefs.

### Security
A security audit of the code on 2026-11-10 (#281). None of these was known
to have been used.
- **An invite could take a node away from its creator.** A person the
  creator had made an owner could invite the creator's own address at a
  lower role, which rewrote the creator's access. The invite now applies
  the rule every other grant does.
- **Text in a shared node could cover the reader's screen.** A link or
  span written in a note, a task title, a capture or a node body could
  carry any CSS class, including ones that fill the screen. Only the two
  classes the app's own wiki links use are kept now.
- **Sharing into the app no longer saves by itself.** Any website could
  make a signed-in browser add a capture, through the address the share
  sheet posts to. A share now opens the capture box with its text, and
  nothing is saved until you press Capture. Installed copies pick this up
  on their next visit.
- **Removing someone's admin role takes effect at once.** It used to hold
  until their sign-in token expired (up to an hour), long enough for them
  to give the role back to themselves. Migration 047 (`admin_demotions`,
  additive).
- **The collaborator list and email addresses are the owner's to see.** A
  viewer or editor of a shared node could list everyone it was shared
  with, and History showed them the email addresses of people who acted
  on the node or were invited to it. They now see their own access only,
  and names without addresses.
- **A tag can only be attached by its owner.** Attaching someone else's
  tag by its id showed its name and colour.
- **Links must be web addresses.** A node's external links and link
  favourites are refused unless they start with `http://` or `https://`.
  The forms already wrote them that way; the API now checks.
- **Webhooks are limited** to 20 per account, with bounded URLs and
  secrets and only real event names.
- **The request limit can no longer be dodged or turned on someone
  else.** The proxy now states the client's address itself instead of
  passing on what the client claimed.
- **Less is left in the browser.** Recent node titles and search history
  are cleared at logout, and when a different person signs in. Data kept
  for offline reading is dropped when the session ends or the person
  changes, and admin pages are never kept. The recent list and search
  history start empty once after this update.
- **A failed deploy no longer prints the server's log lines** in the
  public build log.
- Project Briefs are covered by the account purge (authorship on other
  people's projects becomes the deleted-account marker, also inside the
  History entries) and by backup and restore. Brief text never appears in
  error messages or logs.

### Documentation
- `docs/PERFORMANCE.md`: eight days of production statement statistics
  (the database cost 3.9 s in total, so it is not where time goes), and
  the remaining items re-ranked.

### Tooling
- **The macOS CI check no longer fails a run.** It runs on pushes to
  `develop` and `main` only and was never a required check. GitHub cancels
  it unstarted when it has no arm64 macOS runner, which marked a green run
  red (2026-11-10). It is now `continue-on-error`: a real macOS-only break
  shows as a failed job inside a green run.

## [3.15.0] - 2026-11-10

### Added
- **Copy a task's text from the task list** (#269). Task rows are drag
  sources (reorder), so the mouse couldn't select their text, and the native
  context menu had nothing to copy. Each row (a node's Tasks section and
  My Day) now has a Copy icon action that puts the title on the clipboard
  as the row shows it: plain text, without the Markdown source
  (`markdown::markdown_inline_plain_text`). Drag-to-reorder is unchanged.

### Security
- **nginx's general API limit now equals the API's own** (#258, owner
  decision 2026-11-10): 10 requests a second per IP with a burst of 100,
  up from 2 a second with a burst of 30. A page that fans out (the graph, a
  node page) could get a 429 from nginx well inside the API's limit. This
  loosens a limit on signed-in traffic, on purpose. The sign-in routes
  keep their own tighter limits, and a test now fails if nginx's API limit
  and the API's budget differ, or if a sign-in limit changes. Takes effect
  with the deploy: the proxy reads `deploy/nginx.prod.conf` when it is
  recreated.

## [3.14.0] - 2026-11-10

### Changed
- **Deleting a node first shows what goes with it** (owner decision on
  #281). A node's tasks, notes and files are deleted with it, including
  tasks and notes other people added to a shared node. The confirmation
  now counts them, for example "5 tasks (2 from other people)", and Delete
  stays off until the counts are on screen. If the count can't be loaded,
  the dialog says so and Delete stays off. Deleting several nodes from the
  list counts across all of them, and says how many of the selected nodes
  are not yours to delete.
  - New endpoint: `GET /api/nodes/deletion-preview?ids=…`. It answers with
    counts only, for the nodes the caller may delete.

### Fixed
- **More from the full-codebase review (#281).**
  - **A node's title could be blanked.** Saving a node with an empty
    title was accepted, although creating one was not. An empty or
    all-spaces title is now refused on create and on save, for nodes and
    for tasks.
  - **A task saved with an empty or over-long title answered "server
    error".** The update skipped validation. It now answers with the
    reason (422), as creating a task does.
  - **A node could be created with a text too large to ever save again.**
    Saving capped the text at 1 MiB but creating did not. Both cap it now.
  - **A wiki link could be removed by hand, and came back on the next
    save.** The link comes from `[[Title]]` in the text, so removing it
    without editing the text did nothing lasting. The remove control is
    gone from the node page and the graph for these links ("From the
    text"), Data health no longer offers Remove for them, and the API
    refuses the delete (422).
  - **Restoring an older version could put the history out of order.**
    The restored text was recorded in the background, so a save made right
    after could be recorded first. It is recorded before the restore
    answers now, the way a save is.
  - Duplicating a node logs a tag that couldn't be copied, where it
    dropped the failure before.
  - **A recurring task completed twice at once got two next
    occurrences.** A double click, or the same task ticked on two devices,
    scheduled the next one twice. A task now has one next occurrence, and
    the second request gets the first one's.
  - **A daily task completed in the evening skipped a day.** With no day
    set on the task, the next occurrence was counted from the server's UTC
    date, which in the Americas is already tomorrow by evening. It is
    counted from your own date now.
  - **Dragging someone else's task on a shared node did nothing.** An
    editor of a node can already edit its tasks; reordering them was
    limited to each task's owner and failed silently. Reorder now follows
    the same rule as editing.

- **A failed load no longer looks like an empty page** (#281). After a
  server error or a dropped connection, My Day, the calendar, the notes
  feed, templates, webhooks, a node's notes and tasks, the project
  dashboard and a person's page showed their "nothing here yet" text, as
  if the data were gone. They now say what couldn't be loaded, that
  nothing was changed, and offer **Try again**.
- **Failures that were reported as success, or not at all** (#281):
  - Deleting several nodes always said "Deleted N node(s)" as a success,
    even for none. It now says how many were deleted and how many
    couldn't be.
  - Removing someone's access in the sharing dialog dropped an error, so
    access could appear removed when it wasn't. A failure now says
    "Access was NOT removed".
  - Deleting a link in the graph, and deleting an attachment, failed
    silently. Both report the failure now.
- **Deleting an attachment asks first.** It removes the file for good and
  had no confirmation.
- The remove control on a node page's links is always visible and named
  "Remove link". It appeared only on hover, which the keyboard and touch
  screens can't do, and its name was "×".

- **Leaving a page while something was still in flight could break the
  app until a reload** (#281). A reply that arrived after its page was
  gone touched state that no longer existed. Fixed for an image upload in
  the editor, attachment uploads and copies, the notes search box, and
  deleting a node or a person.
  - **An image still uploading when the editor closed was left as
    `![uploading-1…]()` in the text**, with the file attached but shown
    nowhere. When the upload finishes, the image is put in its place in
    the saved text, unless the text has changed since: then it stays under
    Attachments and a message says so.
- **Lists no longer jump back to the top when they refresh** (#281). My
  Day (on every task you complete), the calendar, the node list, the tag
  manager, backups and webhooks blanked and reloaded on each refresh.
  They keep showing what they had until the new data arrives.
- **"Your edits are kept on this device" is said only when true** (#281).
  If the browser's storage is full or blocked, the editor now says the
  edits could not be kept and to copy them, where it promised a local
  copy that didn't exist.

- **Keyboard and screen-reader access** (#281).
  - Rows and cards that only a mouse could open can now be reached with
    Tab and opened with Enter: nodes in the node list, people, project
    cards on the dashboard, the nodes in a node's small graph, and the
    days of the calendar.
  - Controls that appeared only on hover are always visible: edit and
    delete on a node's links and in the tag manager, and "remove" on a
    recent search. Touch screens and the keyboard couldn't reach them.
  - The fields of the change-password, new-user and template forms are
    tied to their labels, and the sharing and link forms' fields have
    names, where a screen reader read only "edit text".
  - Error messages that appear in a form are announced when they appear.

- **Backup, Users, Permissions, Templates and Webhooks have the same page
  header as the rest of the app** (#281): the icon, the title in the
  display face and the rule under it. Each built its own. Their "nothing
  here yet" messages, and those of the tag manager and a filtered node
  list, use the shared empty state.

- **A task's "overdue" badge on a node page stayed red after you ticked
  the task** (#281), until the page reloaded. The page worked the rule
  out once when it drew the row; it follows the task's status now.

- **`[[Title]]` written inside code is no longer a link** (#281, 1.10).
  In an inline code span or a fenced code block, the page showed the
  link's HTML as text, and the node gained a "linked here" connection to
  the title. Code is now left exactly as typed, and no connection is made
  for it. A node that has such a link in code loses that connection the
  next time it is saved.
- **Every part of the app reads `[[links]]` the same way** (#281, 3.1).
  Five separate readers disagreed on the odd cases. Now, everywhere:
  - `[[Title|]]` shows the title (it showed an empty link);
  - `[[]]` and `[[|text]]` are plain text (they made an empty or
    target-less link);
  - a `[[` that isn't closed on its own line is plain text, and doesn't
    turn everything up to the next `]]`, paragraphs later, into one link.

- **The graph's hover card reads like the rendered text** (#281, 3.4). It
  showed `[[Title|text]]`, link syntax, `~~`, list markers and `>` as
  typed. It now shows what those display, as a collapsed note's title
  already did.

- **The Draft icon showed as "✎_NOTE"** on the node list, a node's
  header, the dashboard and search. Its glyph was missing from the icon
  font: the tool that builds the font only looked for icon names in files
  with markup, and this one comes from a helper. The font has it again,
  the tool reads such helpers, and a test fails when a type or status
  icon is not in the font.
- **Phone-width layout** (#262, the general pass):
  - A node's title was squeezed beside its icons into a column a few
    characters wide, and the status chip and actions ran off the screen.
    The title now takes the width, with the icons and chip under it.
  - The calendar's "Tasks by due date" wrapped to four lines beside the
    month buttons, and the search page's dates, order and switches ran
    off the screen. Both rows wrap now.
  - No page scrolls sideways at 375px; a test checks fourteen of them.
- **The node list reaches every node** (#257). It showed the 50 most
  recently changed nodes and nothing more, and its Articles, Projects,
  Areas and References pages filtered those 50 in the browser, so a kind's
  page could miss nodes. The server now filters by kind and sorts, and the
  list says "Showing 50 of 312" with **Load more** (each press doubles
  what is shown). Sorting by title or by oldest first orders the whole
  list, not the loaded page.
  - `GET /api/nodes` takes `sort=modified_desc|modified_asc|title_asc|title_desc`.
- **The sharing list reads only what it shows** (#259). `GET
  /api/permissions` read every grant in the installation and filtered in
  the API; the database filters now. The answer is the same.

### Tooling
- One spelling of "the nodes this person can see" for the big lists
  (#281, 3.2): the node list, the title list and the graph each wrote it
  their own way. They share `visible_among_many`, and a test checks the
  three agree. The title list is also about 40% faster on 20,000 nodes.
- Reuse and dead code from the review (#281, 3.3, 3.5, 3.7), no behaviour
  change beyond the badge above: one admin-scope helper where seven
  routes wrote the rule out; one overdue rule and one My Day rule in
  `common::task`; one priority ordering for the five task queries; the
  unused quick-add parser, an unused type and API call, and two stubs
  removed, with the three file-wide `allow(dead_code)` that hid them.

### Documentation
- The API's rate limiter covers reads as well as writes (#258). Its
  comment said writes only; the code never did that. The comment is
  corrected; the limits are unchanged.
- `docs/ONTOLOGY.md` records two owner decisions from the review (#281):
  archived nodes stay searchable (§3.3), and what a node holds is deleted
  with it behind the counting confirmation (§6.1).
- **Docs corrected against the code** (#281, the review's documentation
  section):
  - README API table: task update is `PATCH`, My Day is `/api/my-day`,
    `GET /api/edges` returns the caller's own edges, and the backup
    endpoints are the `/api/admin/backups` ones (the table listed two
    routes that don't exist). Added the endpoints it left out: favorites,
    webhooks, export, a node's links, duplicate and export, titles,
    calendar, dashboard, and the rest of the task routes.
  - `COOKIE_SECURE` is on by default; only local HTTP development turns it
    off. README and `docs/deploy-aws.md` said to set it in production.
  - `docs/deploy-aws.md` lists `S3_ENDPOINT`, `SES_FROM_EMAIL`, `HOST`
    and `PORT`.
  - Coverage is an enforced floor in CI, not report-only. An Article is
    long-form writing, not an "atomic note".
  - `docs/ONTOLOGY.md` now states two rules the code already had: no edge
    joins a node to itself (§6), and only a Project's owner changes its
    people (§7.2, §14).
  - Four code comments and three lines of `.claude/rules` that no longer
    matched the code.

## [3.13.1] - 2026-11-09

### Fixed
- **Backups and restores, from the full-codebase review (#281).** Four
  defects found by reading the code; none was reported by a user:
  - **A restore could put one file's contents under another file.** Two
    attachments on one node with the same name (two pasted `image.png`)
    shared one path in the archive, and restore sent both to the first
    one's storage key. A backup now stores each file under its
    attachment's id. Backups already made restore correctly too: entries
    that share a path are matched to their attachments in order, and a
    file that can't be told apart is left alone, never guessed.
  - **A backup wasn't a snapshot.** Each table was read in its own query.
    A node created, or a tag deleted, while a backup ran could leave rows
    pointing at nothing, and restoring that archive failed. Every table is
    now read in one read-only `REPEATABLE READ` transaction.
  - **Restore left the live People registry in place.** People added after
    the backup survived it. Restore now replaces the registry, as it does
    captures.
  - **Backups left out templates, saved searches, editor sizes and
    collapsed notes, webhooks, and which recurring task scheduled which.**
    A restore onto an empty database lost them. They are in the archive
    now, and a restore replaces them. An older backup doesn't have them,
    so restoring one leaves the live ones as they are.

### Security
- **Webhook signing secrets are never written to a backup** (owner
  decision, 2026-11-09). An admin can download an archive, and a secret is
  a credential. The backup records only that a webhook had one. Such a
  webhook is restored switched off, and its owner enters a secret again to
  switch it on. The restore preview says how many are affected.
- The restore log no longer names a storage key when a file fails to
  upload (the key holds the file name). It names the attachment's id.
- **`cargo audit` ignores RUSTSEC-2026-0459** (`libsqlite3-sys` 0.30.1, a
  CVE in the SQLite it bundles), by owner decision on 2026-11-09. The crate
  is in `Cargo.lock` only through sqlx's optional SQLite support, which
  nothing here compiles: Ember Trove uses PostgreSQL only. The entry in
  `.cargo/audit.toml` is dated and goes away with the move to sqlx 0.9.

### Changed
- **Backups are format 5.** This release restores formats 3 to 5. A
  release before it refuses a format-5 backup, so a rollback past this
  version goes through the server snapshot, as before.
- The trash (deleted notes, tasks and captures kept 30 days for Undo) is
  still not backed up, on purpose: what was deleted stays deleted after a
  restore.

## [3.13.0] - 2026-11-03

### Changed
- **Captures have room for longer text.**
  - While you edit a capture, its card spans the whole row of the wall,
    and the box opens tall enough for its text (up to 60% of the window).
    A drag bar under it makes it taller, as in a note's editor. The other
    cards fill in around it and return when you save or cancel.
  - The quick-capture box has the same drag bar.
  - Both use the notes' shared `ResizableEditor`, which gained a
    `fit_to_text` option. Sizes aren't saved: captures are temporary.
- **Converting a capture into a task uses the task form's fields:** the
  same priority picker and due-date field (with its readable date and its
  past-date warning) as adding a task in a Project. The dialog sent no
  priority before; it now defaults to Medium, like the task form.

## [3.12.1] - 2026-11-03

### Fixed
- **Captures render their Markdown.** A card showed its text raw
  (`**bold**`, `- item`, links); it now renders like a note, sanitised by
  ammonia like every rendered body.
  - A single line break stays a line break, as the text was typed and as
    cards showed it before, so a shared page's title and link stay on two
    lines.
  - On the wall, Enter on a focused link in a card follows the link
    instead of opening Convert.

## [3.12.0] - 2026-11-03

### Added
- **Captures take a paper colour** (#273), the notes' palette: yellow (the
  default), amber, rose, lime, sky and violet.
  - The quick-capture composer has a row of swatches under the sticky note,
    which takes the chosen colour as you pick it.
  - A card's edit mode has the same row, so a capture can be recoloured
    later. Only the paper changes: the tape, shadow, tilt and wall stay, so
    every colour still reads as a capture.
  - Each swatch names its colour to screen readers and says whether it's
    chosen; colour is never the only signal.
  - `POST /captures`, `PATCH /captures/{id}` and `POST /inbox/quick` take an
    optional `color`. Absent, a new capture is yellow and an edit keeps the
    stored colour, so the share sheet and older clients are unaffected. An
    unknown key is a 422, never stored.
  - Migration 045 adds `captures.color` (default `'default'`, with a CHECK
    on the six keys). Existing captures stay yellow. Backups carry the
    colour; older archives restore as yellow.
  - Picking a swatch puts the focus back in the text, so typing,
    Ctrl+Enter and Escape keep working, and the wall's single-key
    shortcuts never act on a card being edited (in Safari a clicked
    button takes no focus, so a typed "d" could have deleted it).
    Escape cancels an edit from a swatch or button too.

## [3.11.0] - 2026-11-02

### Added
- **An app backup after every deploy.** The API binary has a server-side
  command, `ember-trove-api backup create [--comment TEXT]`, which makes the
  same backup as the admin's button. The release workflow runs it after
  each deploy, so a fresh backup in the new version's format no longer
  waits for someone to press the button.
  - The **newest 10 automatic backups** are kept; each run deletes older
    ones, archive and row. Backups an admin makes are never deleted this
    way. The Backup page marks automatic ones with a badge.
  - No sign-in and no new credential: the command needs a shell on the
    server, which already holds the database and storage credentials.
- **A daily app backup** (`.github/workflows/backup.yml`, 07:43 UTC).
  `deploy/app-backup.sh` makes it on the host, the same script the release
  step now uses. Daily and after-deploy backups share the newest-10 limit,
  so about ten days are kept. The schedule is an Actions workflow, so a
  failed backup is a red run and an email, never silent.

### Removed
- **`deploy/backup.sh` and its nightly `pg_dump` cron.** It never ran: its
  log redirect to `/var/log` wasn't writable by the `ubuntu` user, so cron
  failed before the script started, silently, from March to November. The
  README's "daily database dumps (30 days)" claim was false. The daily app
  backup above replaces it.

### Security
- **Automatic backups don't pile up.** Each backup holds a full copy of
  everyone's data, deleted accounts' included, until it is deleted. Keeping
  only the newest 10 automatic ones bounds how long that data lingers.
- **Nothing private reaches the public release log.** The repo's Actions
  logs are public, so the backup step keeps the command's full output on
  the server (`~/ember-trove-backups.log`, owner-only) and echoes only the
  backup id and counts. In command mode the binary logs errors only.
- **No backup archive outlives its row unnoticed.** If storage refuses to
  delete an archive (pruning or the admin's Delete), its key goes to the
  `object_deletions` queue for the daily retry instead of being forgotten.
- **Logs no longer carry attachment file names.** A backup that can't read
  an attachment logs the attachment's id, not its storage key, and an
  archive error no longer names the file. Deleting a backup no longer logs
  its key either.

## [3.10.0] - 2026-11-02

### Added
- **Admin → Performance** (`/admin/performance`, admins only): the API's
  timings since the last deploy and the database's slowest statements, so
  checking speed no longer means reading raw JSON with a token.
  - A summary (version, uptime, requests, 4xx and 5xx, database
    connections in use, row counts) and a table of API routes with count,
    total, p50, p95, p99 and max, sortable by column. Slow figures (from
    250 ms) take the heat colours.
  - The 15 slowest database statements from `pg_stat_statements` through a
    new admin-only `GET /api/metrics/db`, or a note when the server doesn't
    collect them.
  - It refreshes only on the Refresh button, so an open tab adds no load.
  - `GET /api/metrics` routes gain `total_ms`.

### Security
- **The statement list shows no data values.**
  - It lists only reading and writing statements (`SELECT`, `INSERT`,
    `UPDATE`, `DELETE`, `WITH`), which Postgres stores with every value
    replaced by `$1`. Utility statements keep their literal text (`SET`,
    `COMMENT`, `ALTER ROLE … PASSWORD`), so they are never listed.
  - Comments survive Postgres's normalisation (a `-- for ann@example.com`
    typed in psql would show), so the API strips them before the text
    leaves the server. Table and column names stay; only admins see them.
  - Both endpoints check the admin role before touching the database.

### Changed
- **The graph loads in one small request** (performance P1). `GET /api/graph`
  returns every node it draws without its body (a 100-character plain-text
  preview instead), plus the edges and saved positions. It replaces paging
  through `GET /nodes` with full bodies, then `/edges` and `/graph/positions`.
  - At 10× today's data: 15.7 MB in 24 requests became 1.7 MB in one, and a
    throttled phone went from about 20 s to about 4 s (`docs/PERFORMANCE.md`).
  - Each part keeps its existing scope: nodes as `GET /nodes` (owned or
    shared, archived included), edges and positions as their own routes
    (owned). Admins see all, as before.
  - The preview helper moved to `common::markdown::plain_preview`.
- **Fewer requests on every page, and HTTP/2** (performance P1 #2).
  - Every page load sends 3 fewer API requests, a node page 4:
    - the update banner reuses the version the app already fetched;
    - the two always-mounted create dialogs fetch their templates when they
      open, not at start (which also shows a template edited since);
    - the node page reads the editor prefs once for its task and note
      panels.
  - The production proxy speaks HTTP/2 (`http2 on;`), so a page's requests
    share one connection instead of queueing for six.

### Fixed
- **The create dialog keeps the template you pick.** Picking a template sets
  the node type, which re-ran the type's default and switched the picker
  back to it, so the node recorded the wrong template. A list that arrives
  after the dialog opens no longer overrides a pick either. A real change
  of type still applies that type's default.

### Tooling
- **CI's macOS build runs on pushes to develop and main only, and is no
  longer a required check.** GitHub's arm64 macOS runners ran short and
  left PRs blocked until the job was cancelled unstarted. Production runs
  on Linux, and that build stays required on every PR.

## [3.9.0] - 2026-11-02

### Security
- **The production proxy moves to nginx's stable branch (1.30), and every
  deploy pulls it.** It ran nginx 1.29.6, an end-of-life mainline release
  with fixed CVEs, among them TLS session-ticket forgery (CVE-2026-97629,
  CVE-2026-95101) and buffer overflows in script evaluation and the proxy
  module. The image tag floated (`nginx:alpine`), but the deploy never
  pulled it again, so it never updated. It is now pinned to
  `nginx:1.30-alpine` (1.30.6 today; patches arrive with the minor), and
  `release.yml` pulls it on every release.

### Security
- **pulldown-cmark 0.13.5 → 0.13.6** (RUSTSEC-2026-0433: quadratic parsing of
  nested image wiki links with `ENABLE_WIKILINKS`). It runs in the browser
  only, and we don't enable that option, so it wasn't exploitable here. The
  bump keeps `cargo audit` clean; the new advisory was failing every PR.

### Security
- **Request logs no longer contain search terms or ids.** The per-request log
  line recorded the raw URI, query string included, so `GET /api/search?q=…`
  wrote the user's search text into the server log. It now records the
  matched route (`GET /api/nodes/{id}`) and the request id. Latency is now in
  µs.

### Changed
- **The node editor's title has its own row on desktop** (#261). The header
  put the title input on the same row as the type, status, save state,
  preview, Revert and Done controls, which left the title the narrowest thing
  on it. The title now spans the first row and the controls wrap on a second,
  right-aligned row, as they already did on mobile. Presentation only. The
  title input also gets an accessible name ("Title").

### Added
- **Per-route API latency** in the admin-only `GET /api/metrics` (`routes`):
  count, mean, p50, p95, p99 and max per route since start, slowest total
  first.
  - Labels are built from fixed sets: the route pattern, never the path or
    query, and the method, with any non-standard method counted as `OTHER`.
    So no ids or query text are kept, and no request can add a label.
  - It is recorded outside the 30 s timeout, so a request that hits the
    timeout counts as its 408, with its full time.
  - An unknown `/api/*` path now goes through the API's own layers. It is
    counted as `(unmatched)` and answers 404 even when signed out; behind
    the auth layer it used to answer 401. That change exposed four tests that
    had been passing by accident; they now check the real routes.
- **Performance tooling** (P0 of the performance phase), with its baseline in
  `docs/PERFORMANCE.md`:
  - `scripts/perf/seed.sh`: prod-shaped synthetic data at any scale, for the
    local stack only;
  - `e2e/perf/`: page-load and action timings in Chromium desktop, a throttled
    phone, and iPhone WebKit;
  - `scripts/perf/pg-top.sh`: top statements from `pg_stat_statements`, which
    Postgres now loads (compose `command`; the extension is created by hand);
  - `common/tests/layout_timings.rs`: graph layout timings;
  - `performance.mark`s at app start (`et:mounted`, `et:auth`).

### Fixed
- **The "new version" notice is no longer squeezed on a phone** (#262). It
  was centred with `left: 50%` plus a translate, and a fixed box placed that
  way shrink-wraps into the half of the viewport to its right: 187px on a
  375px phone, so the sentence wrapped onto four lines. It now spans the
  viewport minus 1rem a side (up to `max-w-2xl`, centred), the Reload button
  never wraps or shrinks, and the bottom offset clears the iPhone home
  indicator. New e2e check at 375px.

## [3.8.1] - 2026-11-02

### Security
- **Task and note feeds no longer show the title of a node you lost access
  to** (#230). After an owner revoked a share, a task or note the former
  editor had added to that node still appeared in their My Day, calendar,
  backlog and notes feed with the node's *current* title, renames
  included. The feeds now join the node title only when the node is
  visible to the caller (`repo::visible_to`, the dashboard's rule; admins
  still see every title). The task or note itself stays: it is still
  theirs. Its chip now reads "Node unavailable" (🔒) instead of a stale
  title or "No Project", and a task row no longer links to a node page that
  would only refuse.

### Fixed
- **The app loads on a phone again without a minutes-long wait.** The
  production proxy strips `Accept-Encoding` from page requests so it can
  stamp the CSP nonce into the HTML (May 2026), and that left every asset
  uncompressed. The WASM had grown to 35.6 MB, so after each release a
  phone sat on the loading screen until the whole file arrived (reported
  on iPhone with v3.8.0). The proxy now gzips the WASM, scripts, styles
  and SVG itself: 35.6 MB becomes 4.4 MB. The nonce is still stamped first.

### Changed
- **The app's WASM is about a fifth of its old size: 35.6 MB became
  6.6 MB.** A browser downloads it whole after every release.
  - 25 MB of it was the name section (debug symbol names). Release builds
    now run Binaryen's `wasm-opt -Os`. Binaryen version_133 is pinned and
    checksum-verified in `deploy/Dockerfile.ui`, like Trunk.
  - The UI builds with its own Cargo profile, `wasm-release`
    (`opt-level = "s"`, full LTO, one codegen unit). The API keeps
    `release`. `opt-level = "z"` would save about 300 KB more gzipped, at
    a runtime cost to the graph layout.
  - Gzipped at the proxy, the download is about 2.5 MB.

## [3.8.0] - 2026-11-02

### Added
- **A "+" on the Captures page** (#252). It opens the quick-capture
  composer, the same as `n`; the new capture appears on the wall at once.
  Until now only the keyboard (or the palette, the calendar, Notes) could
  add one, and nothing on the page said so once a capture existed.

## [3.7.0] - 2026-11-02

### Fixed
- **An open task editor keeps your unsaved text when its list reloads**
  (#250). On a Project's task panel, anything that reloads the tasks
  closed the editor and dropped the typed text without Undo: ☀ on any
  task, ticking one, or a quick capture with `n`. My Day kept the editor
  open but reset its text to the saved task.
  - The draft of the task being edited now belongs to the list, not the
    row (`EditSession`): a rebuilt row, or the task moving between My
    Day's Today and Backlog mid-edit, keeps editing the same text.
  - Opening an editor (pencil, `e`, Edit) always starts from the saved
    task, and Escape's "Edit discarded · Undo" still restores the text.
  - One task is edited at a time on the panel, as on My Day.
- **An unknown URL, `/admin` among them, no longer freezes the app on a
  bare "Loading..."** (#246). The router's fallback was a `<Redirect>`,
  which panics when it renders (WASM `unreachable`), so the page never got
  past the sign-in check. The fallback now redirects to My Day after it
  mounts, and `/admin` opens the Users page. Not a v3.6.0 regression: the
  fallback dates from July.

### Changed
- **Captures look like sticky notes** (#240, part A). The Inbox shows
  captures as a wall of yellow notes with a strip of tape, not as task
  rows; dark mode uses a muted paper so the yellow doesn't glow. The text
  stays in the interface font, left-aligned.
  - Each note shows how long it has waited ("today", "3d", "2w", "4mo"),
    from `common::capture::CaptureAge`; a note a week old or more tilts a
    little and its tag darkens. Screen readers hear "captured 3 weeks ago".
  - The quick-capture composer (`n`, the palette) is a blank sticky note.
  - Colour is never the only signal: the "Captures" heading and the
    capture glyph (⚡, the same as Quick capture's) stay. The sticky-note
    glyph remains Notes' own.
  - Presentation only: no API, data or behaviour change.
- **The Inbox is now Captures** (#240, part B; programme slice S4c). The
  page is named for what it holds: Tasks → Captures, at `/tasks/captures`.
  - `/tasks/inbox` and `/inbox` redirect there and keep their query, so a
    share from an installed app (which still lands on
    `/tasks/inbox?captured=1`) is confirmed as before.
  - It holds captures only. The task list, its "Process" triage mode and
    its add-task form are gone: a task needs its Project (ONTOLOGY §9.3).
    A task left without one is listed by Data health ("Move to a
    Project"); its My Day chip reads "No Project" and opens Data health.
  - An empty wall says "Nothing captured".
  - The words follow: "Added to Captures" (quick capture, the share sheet,
    the calendar), "Go to Captures" in the palette, `n` is "Quick capture"
    in help, the home-screen shortcut, help text. The service worker's
    cache moves to v12.
  - No API change: `GET /api/tasks/inbox` stays until tasks without a
    Project are refused (S5c).

### Added
- **Keys on the Captures wall** (#240, part B2). `j`/`k` and ←/→ move
  through the cards in reading order, ↑/↓ to the card above or below
  (`common::grid_nav`, nearest by column). `Enter` or `c` converts the
  focused capture, `e` edits it, `d` deletes it with Undo, and `Esc` drops
  the focus. After a delete the focus moves to the card now in its place.
  - The keys are ignored while any dialog is open (`keyboard::modal_open`),
    so `d` can't delete a card behind the Convert dialog.
  - Editing a capture, by key or button, focuses its text box.
  - Help lists the keys under "Captures".
- **The Notes page hands loose text to Captures** (#234, Muse's v3.5.0
  friction item). Its hint used to say "press n to capture it", but `n`
  opened an empty composer. "Capture it" now turns the text in the box
  into a capture, clears the box and offers Open.

## [3.6.0] - 2026-11-01

### Fixed
- **Deleting a node or an attachment now deletes its files from storage**
  (#239). The rows went, but the stored objects stayed behind; a failed
  single-attachment delete also logged the file name.
  - A trigger on `attachments` (migration 044) queues the file of every
    deleted row in `object_deletions`, in the same transaction, whatever
    deleted it.
  - A drain deletes the files right away, batch after batch until the
    queue is empty, and the daily loop retries any that failed.
  - A key that an attachment row names again (for example, after a
    restore) leaves the queue and is never deleted.
  - Files orphaned before this release are not swept yet; that is
    backlog.

### Security
- **Suspend an account** (#239): `POST /api/admin/users/{id}/suspend` keeps
  the account's data and stops it at once.
  - Its open sessions stop at the next request. The API keeps a list of
    suspended accounts (`suspended_accounts`, migration 044), held in
    memory and checked on every request, and answers them with the same
    401 as a bad token.
  - Cognito disables the account and signs it out everywhere, so it can't
    sign in or renew a session.
  - It fails closed. The API refuses the account before Cognito is asked;
    if Cognito then fails, the admin is told and can retry.
    `POST …/reactivate` lifts the suspension only once Cognito has allowed
    sign-in again.
  - Login and session renewal refuse a suspended account too. The
    renewal revokes its refresh token, and a login goes out through
    Cognito's logout, so the browser can't loop back in.
  - Account ids in these routes must be the canonical lower-case UUID. An
    email alias or another casing reached Cognito but missed the
    suspended list and the self-guard.
  - The Cognito IAM policy needs `AdminDisableUser`, `AdminEnableUser` and
    `AdminUserGlobalSignOut` (`docs/deploy-aws.md`).
- **Deleting an account deletes its data** (#239; owner decision). It used
  to remove only the Cognito account and leave everything the person owned
  behind.
  - One transaction removes everything the account owns: its nodes (shared
    ones too, so their sharees lose access), notes, tasks, captures,
    People, tags, templates, saved searches, favorites, webhooks and
    editor settings, and its grants. It also deletes every removed-edge
    archive row whose node no longer exists.
  - Its live tasks on other people's nodes pass to the node's owner and
    leave My Day. Its notes there are deleted.
  - What stays on other people's nodes, such as History entries, the
    authorship of versions it saved and grants it made, is anonymised to
    "Deleted account". Version text stays, because it is the node owner's
    content.
  - Its files are deleted from storage after the commit.
  - The purge locks the account's nodes, so a sharee's upload waits and
    then fails, rather than slipping a file in.
  - The daily sweep runs the purge again on deleted accounts, which
    removes anything an in-flight request wrote after the first run.
  - The order is suspend, then purge, then delete in Cognito, and every
    step is safe to retry. If the purge fails, the account stays
    suspended in Cognito.
  - The account stays refused for a day after deletion. Before this, an
    ID token issued before the deletion kept working for up to an hour.
  - `GET /api/admin/users/{id}/deletion-preview` gives counts only, never
    titles. `DELETE` answers with the same counts.
  - Earlier backups still hold the data until they are deleted: admin
    backups, and the server's daily database dumps (kept 30 days). If
    one of those is restored, the data comes back.
- **Admin page: suspend, reactivate and delete with care** (#239).
  - Suspended accounts carry a badge, and each row has Suspend or
    Reactivate. A suspend that Cognito didn't confirm shows that, so you
    can try again.
  - Delete opens a dialog that counts what will go (never titles). It
    names the shared nodes whose sharees lose access and the tasks that
    pass to other owners, and warns that earlier backups still hold the
    data. It stays disabled until you type the account's email.
  - Your own row offers neither, and your own admin role can't be
    unticked.
- **An admin can no longer suspend or delete their own account, or remove
  their own admin role** (#239), so the last admin can't lock everyone out.

## [3.5.0] - 2026-10-31

### Added
- **Captures** (#234, ONTOLOGY §9.1): unclassified input waiting in the
  Inbox, kept until it is processed or deleted on purpose.
  - Quick capture (`n`, the palette, the iOS share sheet) now lands a
    capture, not a task without a Project. The text is kept as typed, up to
    10,000 characters (counted as characters, so non-Latin text gets the
    same room); quick capture used to cut it to 500. Longer text is
    clipped, and the toast says so, rather than refused.
  - The Inbox lists captures above its tasks. Each can be reworded, or
    deleted with Undo.
  - `/api/captures` (list, create, edit, delete, restore). Captures are
    owner-only: no other account, the admin included, can see them.
- **Converting a capture** (#234, §9.1): `POST /api/captures/{id}/convert`
  turns it into exactly one thing, either a node (optionally filed into its
  home), a note on a node, or a Task in a Project. The capture is deleted in
  the same transaction, so its text is never lost or doubled. The same
  rights and rules apply as when creating the thing directly. A Task's
  title must fit in 500 characters: reworded, never cut.
  - In the Inbox, each capture's **Convert** button opens a dialog with
    Node, Note and Task tabs. The text is prefilled: the first line becomes
    the title. A counter shows when a Task's title is too long. After
    converting you stay in the Inbox, and the toast's **Open** goes to what
    was made.
- **The calendar's day composer** has an optional Project. With one it adds
  that Project's task, due that day. Without one it makes a capture that
  starts with the date ("Sat 7 Nov: …").

### Changed
- **Every note belongs to a node** (§9.2, migration 043). The few notes
  that had none move into captures, keeping their text and dates.
  - The Notes page's compose box needs a node, and points loose thoughts to
    quick capture.
  - Its "Uncategorized (inbox)" filter is gone.
- `POST /api/inbox/quick` keeps its path and format, for installed apps and
  the share target, but creates a capture. A due date sent by an older
  client is written into the text; a priority is ignored.
- Backups are format 4 (captures listed on their own). Format-3 backups
  still restore: their notes without a node become captures, and the
  restore preview counts them as captures.

### Fixed
- **Restore left the live database's nodeless tasks and notes in place.**
  They sat next to the restored ones; a restore now replaces them too.
- **The home-screen "Quick capture" shortcut works.** It opened a URL
  nothing read; it now opens quick capture.
- **A share that fails now says so,** for example "sign in, then share it
  again", instead of landing on a blank page.

## [3.4.1] - 2026-10-31

### Fixed
- **A cancelled request could leave a database connection stuck in a
  transaction, and later saves on it were silently lost.** If a page was
  closed or left at the moment a request began a transaction (for example
  while Data health was loading), the database library returned that
  connection to the pool without rolling the transaction back. Any later
  request handed that connection ran inside a transaction no one commits:
  its writes were lost when the connection closed, and its locks held up
  other saves for up to 30 seconds.
  - Each connection is now checked when it returns to the pool, and closed
    if it is still inside a transaction; the database rolls it back.
  - Found by the e2e suite while building captures (#234). Nothing points
    to it having hit the reference instance, which has a single user.

## [3.4.0] - 2026-10-31

### Added
- **A node's home is shown and set on its own page** (#228, ONTOLOGY §3.3,
  §6.1). Connections now starts with a Home row: the parent as a link, or
  "None: it stands alone".
  - Editors can choose, change or remove the home there.
  - The picker offers only the kinds that may be the home: an Area for an
    Area or an Article, an Area or a Project for a Project. A Reference has
    no home.
- `GET` / `PUT /api/nodes/{id}/home`. Setting a home needs edit rights on
  both nodes, and the containment table and loop rule apply. Removing one
  needs only the node's.

### Changed
- **The database now holds at most one home per node** (migration 042).
  Before the index is added, any node that still has several homes keeps
  its oldest; the others are copied to `edges_removed_042`, then removed.
  A restore folds an older backup's homes the same way, and its preview
  says how many.
- **The "More than one home" rule is gone from Data health.** It can no
  longer happen. Its planned "Keep this home" fix had nothing left to act
  on, so it was dropped.

### Security
- **A home you can't see is never named** (§14, owner decision).
  - A node's editors see "A home you can't see" with Remove, so they can
    free their node; the API sends no title, id or owner for it. Before,
    such a home was invisible, and adding a new one failed with "already
    has a home".
  - Someone who can only view the node isn't told it exists.

## [3.3.0] - 2026-10-31

### Added
- **Data health can fix link problems** (#228, ONTOLOGY §3.3, §6).
  - A Reference inside a home: "Make it a reference link" turns the
    `contains` into a `references` link, keeping its label. "Convert all"
    does every listed one after a single confirmation.
  - A home that isn't allowed, or a dependency on an Area: "Link instead"
    turns it into a related link; Remove deletes it.
  - A loop lists its links ("A → B"). Removing any one of yours breaks it.
  - Buttons appear only where the call would pass: the item carries each
    link's id, and the page applies the API's own rules to what you own.
- `POST /api/edges/{id}/convert` turns a link into a `references` or
  `related_to` link in one transaction. It needs rights to delete the old
  link and to create the new one. A `related_to` runs from whichever end
  you can edit. If an identical link is already there, it absorbs the
  converted one and takes its label when it has none.
- "Convert all" sends its calls at a pace the write limit allows, like the
  bulk task delete, and says how many failed.

### Changed
- **The "A link stored both ways" rule is gone from Data health.** Since
  3.2.0 the database stores a related link once, so the rule could never
  fire. A backup that still holds such a pair says so in the restore
  preview, as a count, and restores each pair as one link.

## [3.2.1] - 2026-10-31

### Security
- **The project dashboard no longer names an Area you can't see** (#228,
  ONTOLOGY §14). It grouped each of your Projects under its Area home
  without checking that you could read that Area. Someone with edit rights
  on your Project could file it in their own private Area, and your
  dashboard then showed that Area's title.
  - Only Areas you can read now count.
  - A Project whose only Area is hidden is listed as ungrouped.
  - Nothing was exposed on the reference instance: it has a single owner
    and no homes.
- **A favorite shows a node's title only while you can read the node**
  (#228, found in review). A favorite holds a node id and showed that
  node's current title, renames included.
  - Adding a favorite never checked access, so anyone who knew a node's id
    (for example from a share later revoked) could read its title. The
    answer also told an existing id from a made-up one.
  - Adding a node favorite now needs view rights; a node you can't see and
    one that doesn't exist both get 403.
  - A favorite whose node you can no longer read shows the label it was
    saved with, not the live title.

## [3.2.0] - 2026-10-31

### Changed
- **A "related to" link is one link, whichever end it was made from**
  (#226, ONTOLOGY §6.2). It has no direction, so linking B to A when A is
  already related to B now says "already linked as related to" (409). The
  Connections form flags it before you submit.
  - The link shows as ↔ from both nodes, and the graph draws it without
    an arrowhead.
  - Migration 041 merges any pair stored both ways. It keeps the oldest; if
    that one has no label, it takes the other's. The removed copy, with its
    label, is kept in `edges_removed_041`. A unique index keeps pairs from
    coming back.
  - Restoring a backup merges such pairs by the same rule and archives the
    copy the same way.
  - The node's neighbours and "linked from" lists count a related link
    from both ends, so a merged pair never turns up as an unlinked
    mention.

### Security
- **Either end may delete a "related to" link** (#226, ONTOLOGY §14). It
  used to need edit rights on the end it was created from. Since the link
  has no direction, an editor of either node may now remove it, as with a
  home (`contains`).

## [3.1.0] - 2026-10-31

### Added
- **Connections follow the data model's rules** (#224, ONTOLOGY §6). Adding
  a connection that breaks one is refused with the reason, in the node's
  Connections form or the graph's New Edge dialog:
  - a node has one home (`contains`);
  - an Area holds Areas, Projects and Articles, and a Project holds
    sub-Projects;
  - a Reference is never contained: link it with "references";
  - nothing depends on an Area;
  - `contains`, `depends_on` and `derived_from` can't loop back;
  - wiki links come only from `[[Title]]` in the text.

  Existing data isn't touched; Data health lists anything that breaks a
  rule. The help panel explains the rules. The checks run under a lock per
  edge type, so two people saving at once can't break a rule together.
- **The restore preview warns about broken links** in a backup, as counts
  per Data health rule. The restore still runs, and Data health then lists
  the items.

### Security
- **A home needs edit rights on both nodes** (#224, ONTOLOGY §14). Adding
  `contains` used to need only view rights on the child, so a viewer could
  claim another person's node as the child of their Area. The edge rules
  run only after the access check, so their 422 can't tell a stranger a
  node's kind. "Already has a home" and "would make a loop" can reveal that
  a link exists through a node the actor can't see; no message names it.
- **A home can be removed from the child's side** (#224, ONTOLOGY §6.1).
  Removing a `contains` link used to need edit rights on the home only.
  Combined with the one-home rule, that could trap a node: if someone you
  share it with filed it under their own Area, you couldn't remove that
  home or add another. The child's editor can now remove it.

## [3.0.0] - 2026-10-31

### Changed
- **BREAKING: backups from before 3.0 can't be restored** (#222). A
  backup now carries format 3, and restore accepts format 3 only. An older archive is
  refused with "This backup was made by an older version of Ember Trove",
  both in the preview and before the pre-restore snapshot, so nothing is
  changed. **Take a fresh backup after upgrading.** Rolling back to 2.x
  means restoring a server snapshot taken before the upgrade.
- **Resource merges into Reference** (#222, ONTOLOGY §3.1). There are now
  four node kinds: Article, Project, Area and Reference.
  - Migration 040 turns every Resource node and template into a Reference.
    It keeps `updated_at`, so an editor left open on one still saves.
  - A user with a default template for both kinds keeps the Reference one.
    The Resource template stays as an ordinary Reference template.
  - The database now refuses `resource` (a CHECK on `nodes` and
    `node_templates`). The API refuses it too: 422 in a node or template
    body, 400 in a `node_type=` filter.
  - The UI drops Resource from the sidebar, palette, create forms, search
    chips, templates page and graph legend (with its hexagon). An old
    `/nodes/new?type=resource` link and an unsaved draft of a Resource both
    open as a Reference, and a Recent entry shows the Reference icon.
  - The service worker's cache moves to v8, dropping offline copies that
    still say `resource`.

### Tooling
- `scripts/next-version.sh` now reads full commit messages: `type(scope)!:`
  and a `BREAKING CHANGE:` footer both mean a major release. It has tests
  (`scripts/next-version.test.sh`), run by CI and `verify.sh`.

## [2.50.0] - 2026-10-31

### Added
- **Delete tasks from the Data health page** (#220). A task outside a
  Project, or with no Project at all, can now be deleted as well as moved:
  - **Delete** (trash icon) on each one;
  - **Delete finished** on the card, which removes all the finished (done
    or cancelled) tasks it lists after one confirmation.

  Both are soft deletes with **Undo**, kept for 30 days like any deleted
  task, and they use the same delete call and permissions as the rest of
  the app.
  - A long bulk delete is paced to stay under the API's rate limit instead
    of failing halfway. The Tasks panel's "Delete all completed" now uses
    the same code.

## [2.49.0] - 2026-10-31

### Changed
- **Only Projects take tasks, people and a project status** (#216,
  ONTOLOGY §3.2). The API now refuses, with 422 and the reason ("only
  Projects have tasks" / "… people" / "… a project status"):
  - a new task on a node that isn't a Project, or moving a task onto one;
  - adding a person to one;
  - setting a project status on one, when creating or updating a node.

  What already exists stays readable and editable: a task already on an
  Article can still be edited, completed or moved to a Project, and
  clearing a status is always allowed. The Data health page lists these
  items.
  - A duplicate of a non-Project no longer copies a project status.
  - A repeating task's next occurrence follows the task's node after the
    update, so completing and moving a task in one step moves its series.

- **The UI offers tasks and people only where they belong** (#216).
  - On any node that isn't a Project, the Tasks and People sections appear
    only while older items remain, with no add. They show the rule, and the
    node's owner also gets a pointer to Data health.
  - The node page's section outline lists only the sections that are there.
  - The task pickers (Inbox add and assign, triage `a`) offer Projects only,
    filtered server-side through the new `node_type` parameter on
    `/api/nodes/lookup`, and say "Project".

- **One-click fixes on the Data health page** (#216).
  - A task outside a Project, or with no Project at all: **Move to a
    Project…** opens a picker that offers Projects only.
  - A project status on a non-Project: **Clear status**.
  - A person on a non-Project: **Remove**, after a confirmation. It's
    offered only to the node's owner, who is the only one the API allows.

  Each fix calls the same endpoint as the rest of the app, so the same
  checks apply. The item then leaves its card.

### Security
- **The new 422s come after the authorization checks** (#216). A viewer or
  stranger still gets 403 and never learns what kind a node is.
  - An admin acting on a missing node now gets 404. Before, the write fell
    through to a foreign-key error.

## [2.48.0] - 2026-10-31

### Added
- **Data-health report API** (#208). `GET /api/data-health` lists the
  caller's data that breaks the data model (`docs/ONTOLOGY.md`), rule by
  rule, so cleanup can start before later releases enforce the rules.
  - The rules checked so far: tasks, people or a project status on a
    non-Project; tasks with no Project; a node with several homes; a
    contained Reference; a home the containment table doesn't allow; a
    dependency on an Area; `related_to` stored both ways; and loops in
    homes, dependencies or derivations.
  - Each rule gives an exact count and its first 200 items.
  - The report is read-only and computed on request. The rules live in
    `common::ontology`, so the later write checks will use the same ones.
  - A loop is found even when it passes through someone else's shared
    nodes. Each looping group of nodes is reported once, with a short path
    through your own node, so it's one you can break.
  - `GET /api/admin/data-health` gives an admin each rule's count across
    every account. A loop or pair shared by two accounts counts once. It's
    the database-wide figure that later database constraints wait on, so
    it can exceed the accounts' reports combined: for example, a second
    home that the child's owner can't see.
- **Data health page** (#208): sidebar **Data health**, or Cmd-K "Go to
  Data health".
  - One card per rule that has items: the rule, its section of the data
    model, how to fix it, and the items, each linking to where it lives
    (an orphan task opens in the Inbox).
  - Archived nodes are marked, and a long list says how many it shows.
  - Done or cancelled tasks are marked "completed" and open their list.
  - Tasks with no Project are listed newest first.
  - Admins also see each rule's count across every account.
  - The page only reads. Fix buttons come with the releases that enforce
    each rule.

### Security
- **The data-health report shows only the caller's own data** (#208,
  ONTOLOGY §14).
  - It names a node only when the caller may read it, and never counts
    hidden ones: a home you can't see is neither listed nor counted.
  - People are named only to their owner.
  - A loop through a node you can't see isn't reported to you at all.
  - The admin view returns counts only, never titles, ids or content.
  - There is no admin bypass: the repo takes the owner as a plain string,
    so the "admin sees everything" scope can't reach it, and a test pins
    that an admin gets their own report.

## [2.47.0] - 2026-10-31

### Added
- **Project status changes are recorded in Activity** (#208). Every change
  of a node's project status writes a `status_changed` entry, shown as
  "Active → Blocked", "set to Active" or "Active cleared". This is the start
  of History (ONTOLOGY §10), which can't be backfilled.
  - The entry is written in the same transaction as the change, so neither
    lands without the other. It's stamped once the node is locked, so
    concurrent changes are listed in the order they were made.
  - A node created with a status records it on its `created` entry.
  - A status-only save (the chip) is no longer also logged as "Edited".
  - Edits are now grouped from the last *Edited* entry, so a status change
    in between doesn't split an editing session.

### Changed
- **Node saves lock the node row for their transaction** (#208). Responses
  are unchanged: a concurrent save on the same version still gets 412 and a
  missing node 404, but telling them apart no longer needs a second query.

## [2.46.1] - 2026-10-31

### Fixed
- **Activity survives a restore** (#208). Backups now carry the activity
  log, and a restore brings it back. Before, a restore wiped every node's
  Activity, and that History can't be rebuilt.
  - Rows come back exactly as written, including actions this release
    doesn't know.
  - Rows whose node isn't in the archive are skipped instead of aborting
    the restore.
  - The restore preview now shows the archive's people and activity counts.
  - Archives made before this change restore with an empty log, as they
    always did, and the preview warns before you confirm.
  - An older release restoring a newer archive still ignores the log.
- **One unknown activity row no longer breaks Activity** (#208). An action
  this build doesn't recognise used to fail the whole list and the
  dashboard recap. Reads now filter it out in SQL, before the page limit,
  so rolling back past a release that adds an action leaves Activity
  readable.
- **Deleting a node no longer logs an FK warning** (#208). The "deleted"
  activity entry was written after the node, and its log, were gone, so
  the write always failed. The write and the never-stored `deleted` action
  are removed.

### Documentation
- **Data-model ontology** (#204). `docs/ONTOLOGY.md` records the decided
  data model: the four node kinds and their feature gates, the meaning of each
  edge type, People, Companies, captures vs Project notes, Tasks, Project Plan
  vs History, and Events. It is normative; where the code differs, follow-on
  issues change the code. Docs only: no code or schema changes.
  - It folds in the owner's rulings on the review: a closed *active /
    complete / cancelled* terminal state beside the open status label; a
    containment table with at most one home; when a `depends_on` is satisfied
    for each kind; recurring tasks removed; and the cascade's safeguards. A
    cascade closes open tasks as Cancelled, never Done.
  - A new §14, *Ownership and visibility*, sets the access rules every
    follow-on change inherits. Reverse indexes and mentions show only what
    the viewer can read. People and Companies are owner-only. `contains`
    needs edit rights on both ends. The cascade never acts beyond the actor's
    own grants.
  - No question is left open: §13 now records how each one was settled, and
    §15 is a decision log.
- **How the issue monitor claims issues, and how to send one back.**
  `COLLABORATION.md` now covers the 👀-reaction claim that lets monitor runs
  started together split issues rather than take the same one, and the stale
  rule that frees a dead run's claim. To re-queue an issue, remove its
  `claude:` label.

## [2.46.0] - 2026-10-29

### Changed
- **The node editor explains the lifecycle states where you pick one (#196).**
  The bare Draft / Published / Archived dropdown is now a radio group with the
  chosen state's meaning shown under it, and each option's meaning as its
  tooltip. The wording follows the code: Draft and Published are labels only
  and don't change who can see a node (sharing does); Archived hides a node
  from node lists unless you show archived, and search still finds it.
  Arrow keys move the selection (one tab stop), as in the priority picker.

## [2.45.0] - 2026-10-29

### Added
- **Long node bodies get a contents list (#185).** When a body has three or
  more `##` / `###` headings, a compact "Contents" list sits above it; a
  click scrolls to that heading. The list and the rendered body come from the
  same Markdown parse (`markdown::render_body`), so the outline can't drift
  from the headings. Bodies with fewer headings look as before.

### Changed
- **The node editor's buttons say what they do under autosave (#197).**
  Edit mode had ✓ Save and ✕ Cancel, but Cancel saved your edits anyway (the
  editor flushes unsaved text when it closes) and dropped you on the node
  list. Edit mode now has **Done**, which keeps the edits and returns to the
  node, and **Revert**, shown once something changed, which puts back the
  node as you opened it. The reverted text stays in History. Create mode
  reads **Create** and **Cancel**: nothing is on the server until Create.

### Fixed
- **Downloads no longer fail with "Needs authorization" in a tab left open
  (#190).** Node export, Export ZIP (sidebar and node list), backup and
  attachment downloads were plain browser navigations, so they skipped the
  v2.42.0 renew-in-place path and hit a 401 once the access token expired.
  They now renew the session first (`api::download`, through
  `send_authed`), then start the download without leaving the page.
  Opening an attachment preview renews first too.
- **Reloading such a tab no longer forces a full sign-in (#190).** The
  startup `/auth/me` check treated an expired access token as "logged out";
  it now refreshes the session once (shared with `send_authed`'s gate) and
  only goes to the hosted login if the refresh is refused.
- **Leaving the node editor within 2 seconds of typing no longer panics the
  app (#197).** The autosave and draft debounce timers read their signals
  after the editor was gone. They now use `try_` access.

### Security
- The body sanitiser now keeps an `id` on h2/h3 only in the generated
  `ember-h-N` form (#185). Any other id in a body, including one written in
  raw HTML, is still stripped, so a body can't shadow an app element id or a
  `window` global.
- **pulldown-cmark 0.13.4 → 0.13.5 (RUSTSEC-2026-0414).** The advisory
  covers `ENABLE_WIKILINKS`, which Ember Trove doesn't enable
  (`ui/src/markdown.rs`), but `cargo audit` gates CI. Lockfile-only bump.

### Tooling
- **A release closes the issues it ships.** A new `release.yml` job runs
  `scripts/close-shipped-issues.sh` after the GitHub Release is created. It
  finds the PRs merged since the previous tag, and for each issue they name
  with `Fixes`/`Closes`/`Resolves #n` it posts "Shipped in vX.Y.Z." and
  closes it as completed. `Refs #n` leaves an issue open. Issues used to be
  closed by hand, because PRs merge into `develop` and GitHub only
  auto-closes on the default branch; #183 stayed open after v2.44.0. The
  job has `issues: write` only, and only reads `#<digits>` from PR bodies.
  Unit tests (`scripts/close-shipped-issues.test.sh`) run in CI.

## [2.44.1] - 2026-10-28

### Security
- **Chrome no longer offers your own name or details anywhere in a person's
  form (#184).** The v2.44.0 re-test found Chrome offering the owner's name
  and phone on the Name field, which still relied on `autocomplete="off"`.
  Every field Chrome's address profile can fill now carries its own token
  Chrome doesn't recognise: name, company, and the email, phone and address
  values. Position and notes keep `off`. The tokens live in
  `common::person::autofill_token`, and a test checks that none is a
  standard autofill name.

## [2.44.0] - 2026-10-28

### Added
- **Contact labels suggest common values (#183).** The label of an email
  (work, personal), phone (mobile, office, home) or address (office, home)
  is now a combobox: typing filters the suggestions, ↓/↑ then Enter or a
  click picks one, and anything else is saved exactly as typed. Existing
  labels are untouched. The phone label's placeholder is now "mobile" to
  match. The combobox is the Role field's (#171), extracted into a shared
  `FreeTextCombo` component; the starter sets are
  `common::person::label_suggestions`, with unit tests.

### Security
- **Chrome no longer offers your own email on a person's email row (#184).**
  A manual check of v2.43.1 found Chrome ignored `autocomplete="off"` on
  an added email value (name, phone and the person picker obeyed it). The
  email value now carries an autocomplete token Chrome doesn't recognise,
  which turns its autofill off for the field.

## [2.43.1] - 2026-10-28

### Security
- **Browser autofill no longer offers your own details in person forms
  (#184).** The New/Edit person dialog and the node page's "Find or create
  a person" picker describe someone else, but the browser treated their
  fields as yours: one accepted suggestion could save your own email,
  phone or name onto another person's card, and a wrong name shows on
  every shared node they're on. Every field, rows added later included,
  is now `autocomplete="off"`, and email and phone values are text fields
  with `inputmode` instead of `type="email"`/`type="tel"` (same phone
  keyboards; the server already validates emails).

## [2.43.0] - 2026-10-27

### Changed
- **Node list excerpts render as formatted Markdown, and show more (#175).**
  The All Nodes rows printed the body's raw source (`##`, `-`, `[[…]]`, link
  URLs, table pipes) in three lines. They now show up to five lines of
  rendered text: paragraphs, lists, emphasis and inline code render;
  headings appear as bold lines at body size; links and wiki-links show
  their text, styled but inert, so the row stays the only click target;
  task-list items keep their state as ☐ / ☑; a table shows its header cells
  joined by " · ". Images, code blocks, rules and raw HTML are left out.
  Rendering is client-side (`markdown::render_excerpt`) and stops early for
  long bodies, a body that is one long list included, with unit tests.
- **The person editor explains Position vs Role (#182).** Position now has
  the hint "Their job title — stays with the person on every node.", and
  every Role field (the attach step, "On this node" in the editor, and Edit
  role and note) has "Their part in this node only." Both hints are tied to
  their field with `aria-describedby`, so screen readers announce them too.
  Text only: no schema or behavior change.

### Fixed
- **A reload no longer loses what you typed in the person dialog (#170).**
  The New person and Edit person dialogs held their input only in memory,
  so a reload (the very action the new-version banner invites), a closed
  tab or a navigation away dropped it silently. What's typed is now kept
  on this device while the dialog is open, and the next time its page
  loads the dialog reopens with it and a notice offering Discard. An edit
  warns when the person was changed since. Save, Cancel and Escape (which
  still has Undo) drop the draft, and a dialog nobody typed in keeps
  nothing. While such a dialog is open, the update banner says the form
  comes back after the reload.
- **Picker options answer an accessibility press (#174).** The person,
  Role, node and project-status pickers committed an option only on
  `mousedown`, which VoiceOver, AXPress and `element.click()` never send:
  they send a bare `click` (click count 0). An option now commits on a
  pointer's `mousedown` or on a synthetic `click`, exactly once either way
  (`common::picker::is_pointer_press`). The person and status pickers'
  `aria-expanded` now says `false` when the list is empty, instead of
  always `true`.

### Security
- **Person-dialog drafts follow the editor-draft rules (#170).** They hold
  third parties' contact details in `localStorage`, so they are keyed by
  user (another account in the browser never sees them), wiped on logout,
  and expire 14 days after their last write, like node drafts. They never
  leave the device.
- The excerpt (#175) goes through its own strict ammonia allow-list (`p`,
  `strong`, `em`, `del`, `code`, lists, `br`, and `span` with one class
  only), so raw HTML, `style`, links and images in a body can't reach the
  list page. Tests cover script, event-handler and `style` payloads.

## [2.42.0] - 2026-10-27

### Changed
- **The sidebar's Tasks, Notes and People no longer look like a node's own
  sections (#173).** The sidebar stays global. A node page's Notes section
  now shows `notes` instead of the sidebar's `sticky_note_2`, and its People
  section shows `person` instead of `group` (Tasks already differed). A small
  "Workspace" caption sits above the sidebar's global entries and is hidden
  when the sidebar is collapsed. A unit test keeps the icons apart.
- **Member cards show every email and phone (#172).** A node's People list
  showed only the preferred email and phone, so a second number looked like
  it was never recorded. Cards now list up to three of each, preferred
  first, and a "+n more" link to the person page counts the rest
  (`common::person::card_contacts`).

### Fixed
- **A membership's Role saves what you typed (#171).** The Role field used
  the browser's datalist, which could save a suggestion's spelling ("abc")
  over the typed text ("ABC") without a sign, and kept Cmd/Ctrl+A from
  selecting the field. It is now the app's own combobox: suggestions are
  only offered (a different casing included), a suggestion is committed
  only when chosen by click or by ↑/↓ then Enter, and it shows in the field
  before saving. Every other key, select-all included, is the input's.
- **An expired session no longer reloads the page.** When a call got a 401,
  the app refreshed the session and then reloaded the whole page, losing
  scroll position, open dialogs and anything not yet saved. It now renews the
  session and re-sends the call in place (`api::send_authed`). A refresh
  that gets no answer (offline, 5xx, or no reply within 10 s) is an ordinary
  error with Retry, not a trip to the login page. Only a refused refresh, or
  a second 401 on the new session, goes to login.

### Security
- **Concurrent 401s share one session refresh.** Every call that got a 401
  at the same moment used to start its own refresh. The server rotates the
  refresh token, so the second of two racing refreshes could be refused and
  log the user out. One refresh is now shared (`common::session_retry`), and
  a call sent before a finished refresh just re-sends. Re-sending is safe for
  writes because the API rejects an unauthenticated call before any handler
  runs; no token is ever handled by the UI (the cookies stay httpOnly).

### Tooling
- **`refresh-icon-font.sh` also collects `*_ICON` consts** (#173), so a glyph
  named only in a const still lands in the font subset.
- **Deploys can no longer fill the production disk.** The release deploy
  removed only untagged images, so every release's images, plus build cache,
  piled up until the v2.41.0 pull failed on a full disk. It now prunes unused
  images and build cache before pulling and again after a healthy deploy;
  images the running containers use are kept.

## [2.41.0] - 2026-10-27

### Fixed
- **Restoring an unsaved draft says when the node changed since (#161
  follow-up).** A draft now records the server text it started from. If
  the node was changed somewhere else after the draft was taken, the
  restore offer warns that restoring replaces that change (it stays in
  History). Before, Restore overwrote it with no hint. Drafts kept by
  v2.40.0 didn't record this, so their offer says the node *may* have
  changed.

### Security
- **Editor drafts expire after 14 days.** Unsaved node text kept in
  `localStorage` used to stay on the device until logout, even for nodes
  never opened again. Every draft (edit and new-node) is now stamped when
  written; an expired draft is never offered, and a sweep at app start
  removes expired drafts of every account on the device. Drafts from
  v2.40.0 get their first stamp on that sweep, so they expire 14 days
  after the upgrade rather than being lost on it.

## [2.40.0] - 2026-10-27

### Added
- **Set a person's Role and Note while attaching them to a node (#162).**
  Picking someone from the People section's picker now opens a short
  step with the optional Role (suggesting the roles you already use) and
  Note; Enter attaches. Creating a new person from the section adds an
  "On this node" block to the editor, set apart from the person's own
  fields, so Save creates the person and attaches them with the role in
  one motion. Leaving the fields blank attaches exactly as before, and
  "Edit role and note" on the row still changes them later. Role and Note
  travel in the existing `POST /api/nodes/{id}/people` body, so the API is
  unchanged.

### Tooling
- **More test coverage for #162.** A route test pins two things about
  `POST /api/nodes/{id}/people`. A bad Role or Note is refused before any
  write. A valid Role/Note body still doesn't let a viewer, a non-owner
  editor, a stranger or a non-canonical Owner attach. A new e2e test
  covers the empty paths: an empty attach step and an empty "On this
  node" block both make the same role-less membership as before. It also
  covers Escape back to the search, the block clearing between openings,
  and no block in the registry editor.

### Changed
- **Migration 039 drops the duplicate index on `nodes.owner_id`.** Migration
  001 (`idx_nodes_owner`) and 021 (`nodes_owner_id_idx`) indexed the same
  column, so every node write maintained two identical btrees. The 001
  index stays, so owner-scoped queries use the same plan as before.

### Documentation
- **Roadmap trimmed.** The finished 2026-07-17 plan of record is condensed
  into a short closed summary, stale "in progress" markers are gone, and
  the remaining refactors carry fresh counts. Further local-auth work and
  the ontology session are recorded as deferred (owner decision
  2026-10-26). Zero-AWS local login itself already ships (PR #43).

### Fixed
- **The node editor no longer hides a stuck save, or drops its edit on
  reload (#161).** A save in flight for 5 s now reads "Still saving…". At
  15 s the request is aborted, so it can't land later over a newer save, and
  the editor shows a failure with **Retry**. A failed save also retries once
  by itself when the browser comes back online. Until a save lands, the
  edit is also kept in a local draft (written when the save starts, when it
  fails, and on `beforeunload`, which covers the update banner's reload and
  the 401 refresh reload behind #161's lost edit). Opening the node again
  offers **Restore / Discard**, and a draft the server already has is
  dropped without asking. The thresholds and the restore rule live in
  `common::save_watch`.
- **A save caught in the session-refresh path no longer hangs on "Still
  saving…" (#161 follow-up).** After a 401 the API client refreshes the
  session and reloads the page, and the save never finishes. If the
  reload was held up (the user chose "Stay" on the leave-page prompt), the
  editor used to wait forever, with no Retry and autosave stopped. The
  15 s give-up now shows the failure and re-enables saving by itself,
  whatever the request does. Responses that arrive after a save was given
  up on no longer touch the editor's state.
- **A save that lands late can no longer overwrite a newer one (#161
  follow-up).** Aborting a request does not stop a server that already
  received it, so a save the editor gave up on could still commit after
  the retry and leave older text behind. Edit-mode saves now carry the
  node version they were based on (`expected_updated_at`), and
  `PUT /api/nodes/{id}` refuses a stale version with **412** and writes
  nothing. If the server holds text this editor sent (its own late save,
  or only the version moved, e.g. a pin elsewhere), the editor re-sends on
  top. If the text was changed somewhere else, the editor says so, keeps
  the edits, and overwrites only on an explicit Retry or Save; the other
  version stays in History. Requests without the field keep
  last-write-wins.

### Security
- **Edit drafts are scoped to the user and wiped on logout (#161).** The
  new drafts hold node content in `localStorage`, so the key includes the
  user's subject: another account in the same browser is never offered
  someone else's text. Logout removes every edit draft and stops new ones
  being written for the rest of that page. The tradeoff: a save still
  pending at logout is lost.
- **New-node drafts are scoped to the user and wiped on logout too (#161
  follow-up).** The create-mode draft used a single `localStorage` key
  shared by every account in the browser, so the next person to open
  `/nodes/new` got the previous user's unsaved text restored. It is now
  keyed by the user's subject and removed at logout with the edit drafts.
  The old shared key is deleted at startup and never read: nothing says
  whose draft it was, so migrating it could hand it to the wrong account.
  Upgrading discards a pending pre-upgrade new-node draft.
- **The save precondition stays behind authorization.** `PUT
  /api/nodes/{id}` checks editor permission before the version, so a viewer
  or a stranger gets the same 403/404 as before and can't use the 412 to
  probe a node. The check is a bound parameter in the `UPDATE`'s `WHERE`
  clause.

## [2.39.0] - 2026-10-26

### Changed — addresses are a list, like emails and phones (#155)
- A person can have **zero, one or many addresses**, each with a free-text
  label ("home", "office"), a freeform multi-line value and a preferred
  marker. The editor uses the same row as emails and phones (an icon-only
  "Add address" beside the heading, per-row remove, one preferred), and the
  card lists them with a copy button. Limits match the other channels: 10 entries, 1000 characters
  per address, 30 per label.
- **Migration 038** moves each existing address into a one-entry list
  (preferred, keeping its label) and drops the old `address_label` /
  `address` columns in the same transaction. `updated_at` is left alone.
- **Compatibility:** backups written before this restore their single
  address into the list. A browser tab opened before the upgrade still
  sends the old shape; the API then keeps the stored address list (adding
  the old-style address only if it's new) instead of wiping it.

### Changed — People surfaces follow the button language (#156)
- **Person editor:** "+ Add email" / "+ Add phone" text links become
  icon-only add buttons beside the Emails / Phones headings; the per-row
  remove and the header close are now `IconButton`s (same size and hover as
  the rest of the app). Save (icon + word) and Cancel (word) already matched.
- **People section on a node:** the add/cancel toggle, edit role and remove
  buttons use the shared `IconButton` treatment instead of hand-rolled
  classes.
- **People registry (`/people`)** spans the available width; the
  `max-w-3xl` cap was a People-only style (no shared container changed).

### Changed — People registry create returns to the list (#154)
- **People: creating a person from the registry stays on the registry**
  (#154). Save returns to `/people` instead of opening the new person's
  page: the list refetches (clearing a search that would hide the new
  row), the new row is highlighted for a moment and scrolled into view,
  and a "Person added." toast confirms. Adding several people in a row no
  longer costs a Back each. A person's page opens from a row click,
  search or Cmd-K as before. The list is now a `<Transition>`, so a
  refetch keeps it on screen instead of flashing "Loading…".

### Security
- No change to who can see addresses: they stay owner-only contact
  details, redacted from node sharees like emails and phones. The old
  columns are dropped rather than left as a stale copy of personal data.

## [2.38.0] - 2026-10-26

### Changed — one button language across the UI
- **The three-tier rule** (owner decision, now in `.claude/rules/leptos.md`):
  1. **Icon only** (`IconButton`) for header, toolbar, row, card and
     inline-editor actions.
  2. **Icon + word** for a dialog or form's commit button and for
     call-to-action buttons.
  3. **Word only** for a dialog's Cancel, tabs and filter pills, menu items,
     and links inside sentences.
- **Now icon-only (12):**
  - Webhooks: Edit, Delete, and New webhook (like New node's +).
  - The node page's mention "Link".
  - Notes: Expand all / Collapse all, and the notes filter Reset.
  - The tag bar's "+ Tag", the task panel's "Clear all", and search
    history "Clear all".
  - Calendar: Today. Graph toolbar: Fit and Auto-arrange (spinning while it
    works).
  - Each keeps its word as tooltip and accessible name.
- **Gain an icon beside the word (17):**
  - Dialog commits: Create User, Save Roles, Change password, Confirm
    Restore, the graph's Create edge, Add favorite, the confirm dialog's
    Delete, Capture, Post, Save webhook, Use Template, Restore version, Save
    search preset.
  - Other buttons: Reload (update banner), Logout, Back to inbox, Load more.
- `icon_button_class(variant)` exposes `IconButton`'s look for buttons that
  keep their own handler.

### Fixed
- `scripts/refresh-icon-font.sh` missed glyphs whose `<span>` put
  `aria-hidden="true"` after the class: it took "true" as the glyph name. It
  now reads the span's content, including both arms of an `if`/`else`. The
  font is refreshed (141 names).

### Changed — one person editor for new and edit
- **Creating and editing a person use the same editor.** It's a dialog on
  desktop and a full-screen sheet on phones, with Save and Cancel pinned at
  the bottom. Before, "New person" only asked for a name and you then had
  to edit the card. Only the name is required.
- **Creating from a node's People section** ("Create “…”") opens the same
  editor with the name filled in; saving adds the new person to the node.
  It used to save a name-only person.
- **On desktop**, company/position and address label/address sit side by
  side, and email/phone rows are one line. **On phones** each row stacks
  its label above the value, and nothing scrolls sideways.
- Ctrl/⌘+Enter saves from any field. Cancel discards. Escape or a click on
  the backdrop discards with "Changes discarded · Undo", like the task and
  note editors.
- The duplicate-email warning and validation errors show inside the
  editor. The card stays a page, with Edit opening the editor.
- `ModalShell` gains a `Sheet` placement: edge to edge on phones, a centred
  dialog from `sm` up.
- **The People screens use the app's icon buttons:** pencil and trash on
  the card (like the node page header), an icon for New person (like New
  node), and ✓/✕ in a member's inline role editor (like the task editors).
  The editor's Save keeps its word, with a ✓, like the create-node dialog's
  "+ Create".


## [2.37.0] - 2026-10-26

### Added — people in global search (#147, part 3)
- **Search page:** a People group above the node results. It hides while a
  node-only filter (type, published-only, tags, dates) is on, since those
  can't apply to people.
- **Header search:** up to three people under the node matches.
- **Cmd-K palette:** an "Open person" action and a **Go to People** command.
  The ranking contract is now: node title matches → people → commands →
  body-only node matches → Create (unit-tested).
- Everything comes from the owner-only `GET /api/people?q=`, so search never
  shows anyone else's people, the admin included. `SearchResult` is
  unchanged.

### Fixed
- Leaving the search page while a node search was still in flight crashed
  the app (a WASM panic that broke every click until reload). The response
  wrote to the unmounted page's signals; it now uses the `try_` variants.


### Added — People: the registry and the node section (#147, part 2)
- **A People page** (`/people`, in the sidebar): search by name, company,
  email or phone, and create someone with just a name.
- **A person's card** (`/people/:id`) shows only the fields that are filled
  in. Emails and phones are `mailto:`/`tel:` links with a copy button. Edit
  covers every field, with labelled email/phone rows and one preferred each.
  **"Used in"** lists every node the person is on, with their role there.
- **Duplicate warning:** saving an email that someone else in your registry
  already has shows who it is, with "Save anyway". Saving a person with
  their own email never warns.
- **A People section on every node page**, after Notes:
  - Add someone from your registry, or create them inline ("Create “…”");
    an APG combobox like the node picker.
  - Set a role (suggestions from roles you've used) and a note for this
    node, or remove them. Removing never deletes the person.
  - Only the node's own owner gets these controls. A sharee sees name and
    role only.
- The People section's Role field is a datalist input, so tests address it
  as a combobox (`.claude/rules/e2e.md`).

### Fixed — new icons show up right after a release
- The icon font is a subset that's refreshed in place under an unhashed
  name, and `/fonts/` is cached for 7 days. So after a release, newly added
  icons could show as their raw names ("mail", "call") for up to a week.
  `scripts/refresh-icon-font.sh` now stamps a content hash into the font's
  references (`?v=…` in `index.html` and `input.css`). The font was
  refreshed for the People icons.
- The People pages have browser-tab titles.


### Added — People: the data model and API (#147, part 1)
- **People** are an entity, not a node type. Nodes are documents, and a
  person is someone documents refer to.
  - Fields are a vCard subset: name (the only required field), company,
    position, labelled emails and phones with one preferred each, a freeform
    address and notes.
  - Migration 037 adds `people` and `node_people` (memberships).
- **Memberships** place a person on a node, with a role and a note for that
  context. There's one per person per node. Removing a membership never
  deletes the person; deleting the node or the person removes it.
- **Duplicates:** creating a person whose email is already in your registry
  returns `409` with the matches, unless `?confirm=true`. Email is a
  duplicate signal, never an identity key.
- **Backups** carry people and memberships from the start. Older archives
  restore with none.
- The UI arrives in the next PR; the two ship in one release.

### Security
- **Contact details are visible to their owner only, including the admin.**
  `/api/people/*` is scoped to the caller. Another owner's person is a 404,
  the same as a missing one.
- `GET /api/nodes/{id}/people` needs view access to the node and is redacted
  per viewer. The person's owner sees the card and the note; a sharee or the
  admin sees name and role only.
- Only the node's own owner can change its people, and only with people they
  own. An editor can't put their contacts onto someone else's node.
- Validation runs in `common::person`, with database CHECKs behind it, and
  contact details never appear in logs or error messages.


### Security — public share links are removed (#147)
- **Owner decision:** public share links (`/share/{token}`) are gone. A link
  gave anyone who had it read access to a node without signing in, and it
  was too easy to publish personal data by accident. This also clears the
  way for People (#147): contact details can never leak through a public
  link, because there are none.
- Removed: the public share view, the "Public Links" section on the node
  page, `GET/POST /api/nodes/{id}/share`, `DELETE /api/nodes/{id}/share/{token}`
  and `GET /share/{token}`. Sharing with signed-in users (the Sharing
  section) is unchanged.
- **Migration 036 drops the `share_tokens` table, so every existing link
  stops working.** That's intended. Only the random tokens are lost; the
  nodes they pointed at are untouched.
- Backups no longer include share tokens. Older archives that still carry
  them restore fine; the field is ignored.

### Documentation — a written collaboration protocol (#145)
- `COLLABORATION.md` sets out the roles: the owner, Muse AI as proposer on
  `jchultarsky101`, and Claude Code as developer on `jchultarsky`. It also
  covers the `state:` labels and the standing rules:
  - review before implementation;
  - decisions written on the issue;
  - the `DECISION NEEDED:` marker;
  - role headers on assistant comments;
  - only the two owner accounts are trusted, and issues from either one
    count as pre-approved.
- New issue forms: **Proposal** and **Question for the owner**. The existing
  bug and feature forms stay as they are, for outside reporters.
- The PR template has a `Proposal: #NNN` line.

## [2.36.0] - 2026-10-25

### Changed — a project's status is a field, not prose (#143)
- **Structured value:** projects get a `project_status`, a short token such
  as "Active" or "On hold". It's shown as a chip in the project's header,
  as a badge in the Projects list and on dashboard cards, and the Projects
  list can filter by it.
  - It's named `project_status` because `status` is already the Draft /
    Published / Archived lifecycle.
- **Open values:** the chip opens a picker that suggests the statuses you
  already use, most used first, and accepts new ones. Typing another case
  of an existing value ("active") offers your existing "Active", so one
  status doesn't end up spelled several ways.
- **One copy:**
  - Migration 035 adds the column. A one-time startup backfill moves each
    project's `## Status` token (`**ACTIVE**`, `- Active` or a bare short
    line) into the field and keeps any narrative under the heading.
    Anything that isn't clearly a token is left alone.
  - The old body is saved as a version first, so the Versions panel can
    restore it, and `updated_at` isn't bumped.
  - The project scaffold no longer has a Status section; new projects start
    as "Active". A template's `## Status` token becomes the field when a
    project is created from it, and so does an old backup's on restore.

### Security
- `GET /api/nodes/project-statuses` returns only the caller's own values,
  never values from nodes shared with them (and not everyone's for the
  admin), because a status is free text. Setting a status needs editor
  rights, like any other node edit. Values are capped at 40 characters by
  both `common::project_status::normalize` and a database CHECK, and render
  as plain text.


## [2.35.0] - 2026-10-25

### Changed — wiki links resolve on demand; no more downloading every title (#134)
- **Node pages** used to download *every* node title the caller could see
  on each view, just to render the few `[[links]]` in the body. Now a page
  asks for only the titles its body links, via the new
  `GET /api/nodes/resolve-titles`. That endpoint resolves among nodes the
  caller can see (own first, then shared, never another owner's private
  node) and takes at most 100 titles per request. It's a GET because reads
  aren't write-rate-limited. The lookup is cached and debounced, and only
  the body re-renders when links resolve.
- **Links match case-insensitively**, like the server's edge sync:
  `[[rust]]` used to render unresolved while still creating a "Linked Here"
  edge.
- **Editor:** the `[[` suggestions use the title lookup, and the preview
  uses the same on-demand resolution.
- **Notes feed:** the node filter is "All / Uncategorized / A node…", using
  the shared picker instead of a dropdown of every title.
- **Shared parser:** `parse_wikilink_titles` moves to `common::wikilink`,
  so the API and the UI read links the same way.
- The admin bulk-permissions table is now the only full title list, and it
  is a genuine enumeration.

### Changed — one task editor everywhere (#132)
- **`TaskEditor`** (`ui/src/components/task_row_scaffold.rs`) is now the
  inline editor in My Day, the Inbox and the node panel. It has the same
  controls and keys in all three: title, priority, due date, repeat, Save
  and Cancel. Before, each list had its own form, and they looked and
  behaved differently.
- **One priority control:** `PriorityPicker`, a labelled segmented radio
  group (Low / Medium / High), replaces My Day's unlabelled-state pills and
  the `<select>`s in the Inbox, the node panel and the add-task form.
  - Assistive tech now hears which option is selected (`aria-checked`).
  - Arrow keys move the selection, and the group is a single tab stop.
  - The options come from one list, `TaskPriority::ALL` plus `label()`. It
    used to be written out four times.
- **Escape and Ctrl/⌘+Enter work from any editor control.** Before, they
  only worked in the title box. From the priority or repeat control,
  Escape did nothing.
- The pencil is named "Edit task" in every list. It was "Edit this task in
  place", "Edit" and "Edit task".

### Changed — node page sections share one look, and an outline reaches them all (#131)
- **One primitive:** `SectionShell` (`ui/src/components/node_section.rs`)
  now renders all 11 sections under a node's body. They had three
  hand-rolled header styles: uppercase headings for Tasks and Notes,
  title-case ones for most, and boxed buttons for Versions and Activity.
  Each section is now a labelled region with an `aria-expanded` toggle, an
  icon, one `h2` style, a count badge and its own header actions.
- **A "Sections" outline** in the node header lists every section with its
  count and jumps there, opening a collapsed section and moving focus into
  it. It replaces #123's separate "Jump to tasks" / "Jump to notes"
  buttons, and it's available on phones too.
- Tasks can now be collapsed like the other sections.

### Fixed — every button has a real name; one connection-type list (#133)
- **Icon-only buttons** were announced by their glyph name ("edit",
  "more_vert", "call_merge") or had no name at all. In 75 buttons across 27
  files the glyph is now `aria-hidden`, so the button's title names it. The
  11 that had no title (back arrows, close buttons, toast dismiss, the
  delete-confirm ✓ on Admin and Backups) gain a title and an
  `aria-label`. Wiki-link autocomplete items no longer read "link …".
  - A new e2e guard scans the accessibility tree of Inbox, My Day and a full
    node page, and fails on any unnamed or glyph-named button. It fails on
    the old UI, so it catches what it targets.
- **Connection types:** the Connections form and the graph's New Edge
  dialog had hand-written type lists that already disagreed ("Related To"
  vs "Related to"). Both now use one list, `EdgeTypeOptions` (built on
  `EdgeType::USER_SELECTABLE` and `option_label`), and the graph parses
  types with `EdgeType::parse`.
- **Placeholders** use the ellipsis character ("Node title…",
  "Label (optional)…", "Tag name…").

### Tooling — tests that look like real use (#135)
- **A second e2e identity.** Under the `e2e-bypass` build only, and only
  when armed, an `x-e2e-subject: other` header selects a fixed second test
  user. Specs can now test sharing, same-titled nodes across owners and
  permission boundaries for real; the duplicate-title picker test no longer
  fakes its search response.
  - **Security:** the header picks one of two fixed identities, is never
    used as a subject id, and any other value is refused (401). A test
    proves a release build ignores it.
- **A realistic seed** (`e2e/tests/seed.ts`): bodies that mention titles,
  prefix-sharing titles, wiki links, a task and a note. Empty-body fixtures
  hid the v2.33.0 picker bug.
- **Clippy lints test code** (`--all-targets`) in CI, the pre-commit hook,
  `verify.sh` and `make lint`. The two lints it surfaced are now
  compile-time `const` assertions.
- **The coverage floor rises from 24% to 41%**, against a measured
  43.33%-of-lines baseline.

### Changed — every node-choosing field is the same picker (#130)
- **Add to Favorites:** it downloaded every node title and filtered them in
  the browser, with its own list and no keyboard contract. Now it uses the
  shared `NodePicker`, and Add stays disabled until a node is chosen.
- **Inbox "Assign to node" and triage attach:** both drew their own result
  lists (triage even had its own highlight and arrow keys). Both now use
  `NodePicker`, where committing a node *is* the attach.
- **Same behaviour everywhere:** the title lookup, arrow keys, Enter to
  commit, and screen-reader support. Escape closes the list, then clears the
  text, and only an unused Escape reaches the surrounding modal or triage.
  `NodePicker` gains an `autofocus` prop, and its lookup hook is now
  private to it.

### Security — cached personal data no longer outlives the session (#129)
- The service worker caches API reads for offline use: node bodies, notes,
  tasks, and `/api/auth/me`. Nothing cleared them on logout, so on a shared
  computer the previous user's data stayed in the browser and was served
  back while offline. Now `/api/auth/*` is never cached, and logging out (or
  any 401) purges every cached API response.

### Fixed — no more duplicate connections (#129)
- Submitting the same connection twice (same source, target and type)
  created an identical second edge. **Migration 034** keeps one edge per
  *(source, target, type)* and then enforces it with a unique index:
  - the oldest edge of each duplicate set is kept;
  - if the kept edge has no label, it takes the oldest non-empty label from
    its duplicates;
  - every removed row is archived in `edges_removed_034`.

  A different relationship type between the same nodes stays allowed.
- The API answers a duplicate with **409 "already linked as …"**. The
  Connections form says "Already linked as references" and disables ✓ before
  you submit. The graph's New Edge dialog now reports a failed create
  instead of closing as if it had worked.

### Fixed — a deploy now reaches open tabs and revisited pages (#129)
- The service worker served **page loads cache-first** per URL. A revisited
  page, or a reload, could keep running an old release across deploys, so a
  shipped fix looked like it didn't work. Page loads are now network-first
  (the cached shell is used only offline), and the cache version is bumped
  so every installed worker refreshes.
- A **"A new version of Ember Trove (vX) is available · Reload"** prompt
  appears when the server runs a different release than the tab. It checks
  at startup, every 10 minutes, and when the window regains focus.
- The service worker has unit tests (`node --test ui/public/sw.test.mjs`)
  in CI and `verify.sh`.

## [2.34.0] - 2026-10-24

### Fixed — node pickers find nodes by title, as you type
- Every picker that chooses a node (Connections, the add-task form, the
  Notes composer, Inbox and triage attach) used the full-text search. That
  search matches node **bodies** and **whole words only**, sorted by title
  and capped at 8. Typing "Physna" listed the 8 alphabetically-first nodes
  that *mention* Physna, and the node titled "Physna" never appeared;
  typing "Phy" matched nothing. Typing seemed to do nothing, and the wanted
  node couldn't be picked. Reported on v2.33.0.
- New `GET /api/nodes/lookup?q=` matches **titles** by substring,
  case-insensitively, ranked exact > prefix > other. It has the same
  visibility as `/api/nodes/titles` (own + shared; admins all), is fully
  parameterized with `LIKE` wildcards escaped, and caps the query length and
  the limit. The command palette keeps full-text search, because its ranking
  includes body matches by design.

### Fixed — picking a node can no longer lose your input (#126)
- **Connections "add edge":** typing a node's exact title and pressing ✓
  used to fail with "Invalid target node UUID", because the typed text
  doubled as the target id. The form now uses the shared node picker. The
  target is always a committed node, ✓ stays disabled until there is one,
  and the error path is gone.

### Changed — the node picker is a proper combobox (#126)
- One behaviour for every picker that commits a node (Connections, the
  add-task form, the Notes composer). Typing filters and highlights the best
  match (exact title > prefix > substring), but only Enter on the active
  option, or pressing one, commits. The committed node shows as a chip with
  its type icon.
- ↑/↓ move through the list. Escape closes the list, then clears the text,
  and never reaches the surrounding form or the page. The list closes on
  blur. Proper ARIA wiring: `combobox`, `listbox`, `option`,
  `aria-activedescendant`.
- Enter typed faster than the search is remembered, but it only resolves a
  **unique** exact title. Same-titled nodes (possible through sharing) are
  never chosen on a guess: you pick one first.
- In Connections, the first Enter commits the node and moves focus to ✓, so
  a second Enter creates the edge. Edge type and label can still be set in
  between.

## [2.33.0] - 2026-10-24

### Fixed — node page friction (#123)
- **Adding a task or note no longer jumps to the top of a long node.** The
  whole page sat under one `<Suspense>`, which unmounted everything for a
  frame whenever any panel reloaded, and the scroll position was lost with
  it. It is now a `<Transition>`: the skeleton shows on first load only.
- **Escape in a task or note editor no longer leaves the node.** The
  editor's Escape also reached the window shortcut handler, which read it as
  "back to /nodes" once the editor had closed. The editor now stops it.
- **Escape no longer silently discards an edit.** With unsaved changes it
  shows "Edit discarded · Undo", and Undo reopens the editor with the text
  restored. This applies to every task editor (node page, Inbox, My Day) and
  the note editor. Escape with no changes, and the Cancel button, stay
  silent.

### Added — jump to a node's tasks and notes (#123)
- **Jump to tasks** and **Jump to notes** in the node header (and its mobile
  menu) scroll to and focus this node's sections, expanding a collapsed
  Notes section. The sidebar's Tasks and Notes stay the global views.

### Added — the loading screen names its version (#120)
- The splash shown while the WASM bundle loads now has a muted `v2.32.1`
  line under "Loading…". It is the **bundle's own** version, stamped at
  build time by a Trunk `post_build` hook
  (`ui/scripts/stamp-splash-version.sh`, reading `api/Cargo.toml`), so it
  needs no release step. The build fails on a missing or malformed version.
- If `/api/health` reports a different version, the line reads
  `v2.32.1 · server v2.33.0`. The service worker serves the app shell
  cache-first, so that is the signature of a stale cached bundle, the
  usual cause of a stuck load. A failed check leaves the line unchanged.

### Security — production CSP no longer allows `'unsafe-eval'`
- The edge CSP's `script-src` (`deploy/nginx.prod.conf`) drops
  `'unsafe-eval'` and keeps `'wasm-unsafe-eval'`, which lets WebAssembly
  compile and instantiate without allowing JS string-eval (`eval`,
  `new Function`, string timers). v2.32.1 removed the last `js_sys::eval`,
  and the shipped Trunk/wasm-bindgen glue uses neither `eval` nor
  `new Function`.
- In practice prod already blocked eval: the UI container's own CSP
  (`deploy/nginx.conf`, never with `'unsafe-eval'`) passes through the edge
  proxy as a second header, and browsers enforce both. This change makes
  the edge policy say what is actually enforced.
- The e2e fixtures now fail any test on a `securitypolicyviolation` event,
  and a smoke test asserts the served CSP is eval-free. A blocked `eval`
  doesn't always throw (the old date and clipboard helpers failed silently),
  so the page-error guard alone couldn't catch one.

## [2.32.1] - 2026-10-24

### Security — handler-level authorization tests
- Ten router tests drive the real `update_task`, nested revoke and
  `/permissions/{id}` handlers against a fixed set of nodes, roles and grants:
  re-parenting onto a node you can't edit, someone else's task, viewer vs
  editor, the revoke IDOR, and the canonical-owner backstop. Until now only
  the repo layer had tests for the v2.31.1 fixes. A repo write that the
  handler should have refused panics in the stub, so a missing check can't
  pass on a status code. Removing either v2.31.1 check turns them red.

### Tooling — CI runs the UI crate's unit tests
- `cargo test -p ui` (host) is now a gate in CI, `verify.sh`, the pre-push
  hook and `make test`. The UI's 18 unit tests had never run in CI, and two
  palette-ranking tests had been failing since #111: they picked a command by
  table index, and the new "New <type>" commands shifted it. They now look
  commands up by label.

### Changed — one implementation per UI behaviour (refactor)
- **Task edits:** every task PATCH in the UI (row editors, My Day drag and
  `t`, Inbox attach, triage) goes through `task_actions::patch_task`, and the
  four inline editors share `TaskEditDraft`. Fixes along the way: Cancel now
  resets priority, due date and repeat as well as the title (abandoned edits
  used to reappear on reopen); the node-page editor can set **Repeat**; one
  set of repeat labels everywhere (Inbox said "Biweekly"); a resized task
  editor keeps its new height on reopen.
- **Node search:** one debounced `use_node_search` hook behind every picker
  (task form, palette, Inbox and triage attach, Connections). Clearing the box
  mid-search no longer brings stale results back, and the Connections picker
  no longer searches on every keystroke.
- **Modals:** a shared `ModalShell` (portal, backdrop, Escape, focus trap,
  focus return) for all seven. Change password gains a dialog role, Escape,
  a Tab trap and autofocus, and it clears typed passwords when closed. Add to
  Favorites now closes on a backdrop click like the others.
- **Shortcuts:** a handled global shortcut no longer also types. Quick
  capture opened with `n` used to start with "n".
- **e2e:** shared `fixtures.ts`; every spec now fails on an uncaught page
  error or WASM panic (palette and triage had no guard). 61 tests.

### Changed — one wire-string table per enum (refactor)
- A `wire_enum!` macro in `common` generates `ALL`, `as_str` and `parse` for
  `NodeType`, `NodeStatus`, `EdgeType`, `TaskStatus`, `TaskPriority`,
  `RecurrenceRule` and `PermissionRole`. One test checks every variant against
  serde, in both directions.
- This replaces about 25 hand-written mappers in the API repos, backups and
  UI, plus 14 `format!("{:?}").to_lowercase()` tricks that only worked while
  every variant was a single word. The edge-label bug was one of those.
  Database enum columns now parse through a shared `repo::parse_wire`, which
  reports an unknown value as an internal error.
- The five node-type icon maps had already drifted: Templates showed other
  icons for Resource and Reference. They are now one map, `node_meta`.
- Net −292 lines across 30 files.

### Performance — search builds highlights only for the page it returns
- Full-text search computed `ts_headline` (which re-parses the whole text)
  for **every** matching node, note and task before de-duplicating and
  paging. Candidates now carry only a rank; the query de-duplicates, orders
  and pages first, then highlights just the returned rows. Measured on 3,000
  matching nodes with long bodies: **1,367 ms → 61 ms** for a 20-row page,
  same output.
- The separate COUNT query, which re-ran the whole match (in fuzzy mode,
  every `similarity()`/`ILIKE` body scan), is replaced by `COUNT(*) OVER ()`
  on the paged rows. It survives only as a fallback for a page past the end.
- De-duplication now breaks rank ties deterministically.

### Fixed — bugs found in the code review
- **Admin metrics (`/api/metrics`) failed on every call:** it counted tables
  named `notes` / `tasks`, which don't exist.
- **Invite emails linked to a 404** (`/node/{id}`; the route is `/nodes/{id}`).
- **Changing your password stopped working about an hour after login:** token
  refresh renewed the session cookie but not the Cognito access cookie that
  change-password needs. All three auth cookies are now built by one helper
  each (login, refresh and logout share them), with a test pinning HttpOnly,
  SameSite=Strict and path scoping.
- **Monthly and yearly recurrences drifted to the 28th.** After a short month
  every later occurrence stayed on the 28th. They now clamp to the month's
  last day (`RecurrenceRule::advance` in `common`, with tests).
- **Search returned trashed notes and tasks** for the 30-day undo window,
  including snippets of the deleted text. Fuzzy search also treated `%` and
  `_` as wildcards, so a query of `%` matched everything. Both are covered by
  Postgres tests. A huge `?page=` no longer overflows.
- **Edge labels read "relatedto" / "dependson"** (`EdgeType::label`).
- **Note timestamps showed UTC as if it were local time.**
- **Undo after deleting a note could panic** if you had navigated away first.
- **A fast double Enter in the add-task form created the task twice.**
- **My Day's `t` key re-stamped a carried-over task** instead of removing it
  from today.
- **Backup restore lost note colours and edit times.**

### Security — no more `eval` in the UI
The remaining `js_sys::eval` call sites (date formatting, two copy-to-clipboard
helpers) use `Date` locale methods and `navigator.clipboard` through
`Reflect`. They failed silently under a CSP without `'unsafe-eval'`, and they
were the only reason the production CSP keeps `'unsafe-eval'`. Dropping it is
now possible as a separate, smoke-tested change.

### Tooling
- Release images build on `rust:1.97` (an `ARG RUST_VERSION`), matching
  `rust-toolchain.toml`, instead of whatever `rust:latest` was.

## [2.32.0] - 2026-10-24

### Added — faster node creation with your default templates (#111)
- **The full-page editor now applies your default template.** Opening
  `/nodes/new` from a type list used to seed only the built-in scaffold, so
  your default template had to be picked by hand every time. Both create
  paths (the editor and the create dialog) now follow one rule,
  `common::template::resolve_create_body`: an explicit template prefill,
  then a rescued draft, then the type's default template, then the built-in
  scaffold. Changing the type re-applies the rule only while the body is
  still exactly what the app put there, never over your own typing. An
  untouched default is no longer saved as a "draft".
- **One-click creation:** each type in the sidebar (Articles, Projects,
  Areas, Resources, References) has a "+" that opens the editor with that
  type preset (`/nodes/new?type=…`), the default applied and the title
  focused. The command palette gains "New Project", "New Article", "New
  Area", "New Resource" and "New Reference".
- **Set the default at the moment of intent:** when you pick a template that
  isn't its type's default, a "★ Use as default for <type>" button sets it.
  The template picker lists the current type's templates first, default
  starred, then other types. A new template in Templates takes its type from
  the current filter.

### Dependencies — AWS SDK update (supersedes #100)
- `aws-config` 1.9 → 1.13, `aws-sdk-s3` 1.152 → 1.155, `aws-sdk-sesv2` 1.125
  → 1.143, `aws-sdk-cognitoidentityprovider` 1.125 → 1.142, `aws-sigv4`
  1.6.0 → 1.6.3, plus the matching smithy crates (lockfile only).
  Dependabot's group bump didn't compile: `aws-types` 1.7 moved to
  `aws-smithy-schema` 1.x while `aws-config` 1.12 was still on 0.2. Updating
  the whole `aws-*` family together leaves one `aws-smithy-schema` (1.1.0).
- This was deferred on 2026-10-23 because the version set that compiles also
  pulled a days-old RustCrypto rewrite (`p256` 0.14 / `ecdsa` 0.17) into
  request signing. That came only through the `sigv4a` feature, which 2.31.1
  removed, so none of those crates are in the tree.
- `zip` 9.0.4 → 9.0.5, not the 9.1.0 published the same day.

## [2.31.1] - 2026-10-24

### Security — authorization hotfix
All of these came out of a code review; each one now has a regression test.
- **Wiki links could expose another user's private nodes.** `[[Title]]`
  resolved against every owner's titles. So linking to a title you guessed
  created an edge into someone else's node, and `GET /nodes/{id}/neighbors`
  then returned that node with its full body. Titles now resolve only among
  nodes the source node's owner can see: their own, plus nodes shared with
  them, with their own winning a title clash. Links into nodes deliberately
  shared with you keep working. `neighbors`, `backlinks` and
  `GET /nodes/{id}/edges` also return only nodes the *caller* can see.
  `POST /edges` now requires access to the target node.
- **Migration `033` removes only links that could never have been
  legitimate,** and it can be reversed. It deletes machine-made `wiki_link`
  edges whose target is neither owned by nor shared with the source's owner.
  Links into shared nodes and explicit edges are untouched, and every removed
  row is first copied to `edges_removed_033`; the undo statement is in the
  migration's comments.
- **Revoking a permission could delete permissions on other nodes.** The
  nested revoke checked ownership of the node in the URL, then deleted the
  permission by id alone. Revoke is now node-scoped. This is the same bug
  class as the share-token fix in 2.22.4.
- **A granted Owner could revoke or downgrade a node's creator** through the
  standalone `PUT`/`DELETE /permissions/{id}` routes. The nested routes
  already forbade this. All four paths now share
  `auth::permissions::guard_canonical_owner`.
- **`PATCH /tasks/{id}` could move a task onto any node.** Only the task's
  current node was checked. Moving it now requires editor access to the
  destination, as creating a task already did.
- **The webhook SSRF guard missed IPv4 addresses in IPv6 form.**
  `::ffff:127.0.0.1`, `::ffff:169.254.169.254` and NAT64
  (`64:ff9b::/96`) forms are now judged as IPv4. Broadcast and multicast are
  blocked too. CGNAT (`100.64.0.0/10`) deliberately stays reachable, so
  existing webhooks on Tailscale-style addresses keep working.
- **A viewer could rewrite the owner's graph layout** through
  `PUT /graph/positions/{id}`, unlike the batch route. It now uses the same
  owner-scoped write.
- **Webhook URLs are no longer logged.** Slack/Discord-style URLs carry their
  secret in the path, and failed deliveries logged them in full.
- **RUSTSEC-2026-0387** (`crypto-bigint` 0.5, timing variability, published
  2026-10-23): the AWS SDK's `sigv4a` feature is no longer enabled. It is
  only needed for S3 Multi-Region Access Points, which we don't use, and it
  was the only path to `p256` / `elliptic-curve` / `crypto-bigint`. Those
  crates are gone from the tree, with no new advisory ignores.

## [2.31.0] - 2026-10-24

### Fixed — search results show full titles (#107)
- **Result headings are always the node's full title.** The title highlight
  came from `ts_headline` with fragment limits, so "Buy a gift for Sam"
  appeared as "Gift for Sam", and a body-only match on "Master Bath Remodel"
  appeared as just "Master". The same node showed under different names
  depending on how you reached it. The server now uses `HighlightAll`, and
  the UI uses a server highlight only when it equals the title plus `<mark>`s
  (`common::search::title_highlight_is_full`).
- **Search highlights actually show.** The sanitizer allowed only `<b>`
  while the SQL emits `<mark>`, so every highlight was silently stripped.
  It now allows `<mark>` (still ammonia, no attributes). Highlights are
  styled in stone, not amber, since warm colours are reserved for urgency.
- **The slug is gone from result cards and the header dropdown.** It was an
  opaque id that read as debug output.

### Added — clearer search results (#108)
- Each result card has a metadata line: the type as text, "Updated 3d ago"
  (`SearchResult` now carries `updated_at`), and for full-text node matches
  "matched in title" / "matched in text", next to the existing note and task
  badges.
- Highlighting no longer depends on the mode: results without a server
  highlight (fuzzy mode, note and task matches) get the query's words marked
  in the browser (`common::search::highlight_segments`). These are rendered
  as escaped text, never HTML.
- A body snippet with no match (a title-only hit's leading words) is hidden.
- An empty query is labelled "Recently updated · N nodes" rather than
  "N results". Defaulting Search to the last preset was declined: silently
  re-applying old filters would surprise more than it helps.

### Changed — one delete and one ☀ action for every task list (refactor)
Completing tasks already went through `task_actions::toggle_done`; now
deleting (`delete_with_undo`) and the row ☀ (`toggle_my_day` plus a shared
`MyDayButton`) do too. That replaces five delete copies and two My Day toggle
copies. Behaviour fixes that come with it:
- **Deleting is guarded against double-clicks in every list.** Only the My
  Day row and Inbox triage had the guard; a fast double-click in the node
  panel or Inbox sent two deletes.
- **The ☀ button looks and behaves the same everywhere:** filled amber when
  the task is in My Day, with `aria-pressed` for screen readers. The node
  panel used a different, unfilled style.
- **The Inbox keeps ☀ visible while you edit a task,** as the node panel
  always did. It applies immediately and doesn't wait for Save.

### Added — due dates read back in words, with a past-date warning
Every task due-date input (row edit forms in My Day, a node's task panel and
the Inbox, the add-task form, and Inbox triage) now spells out the chosen
date next to the field, e.g. "Fri, Oct 30 · in 7 days" (#98, item 1). A
stray keypress in a date segment, such as Oct turning into Jan, now reads as
"Fri, Jan 30 · 9 months ago" before you save. Changing a due date to a day
in the past also shows "This date is in the past". It is a warning, not a
block: back-dating is legitimate, and editing an already-overdue task
without touching its date does not warn. Screen readers get both through
`aria-describedby`, since the browser's date segments can't be annotated.
The five inputs now share one `DueDateField`; the logic is
`common::task::{due_hint, warn_past_due}` (unit tested).

### Changed — export names, header search, save time, templates (#98)
- **Single-node export filenames** are now `{slug}-{YYYYMMDDTHHMM}.md` (or
  `.json`), stamped with the node's last update. Repeated exports of an
  edited node used to pile up as `Project (1).md`, `Project (2).md`, …, and
  each file had to be opened to tell which version it was. The slug matches
  the bulk ZIP's entry names (item 3).
- **The header search clears when you leave for any page but Search.** A
  term typed earlier stayed in the header on every node visited afterwards,
  which read as if it filtered the page. Pressing Enter or "View all" still
  carries it to the results page (item 4).
- **The editor's save indicator shows the time:** "Saved · 4:02 PM" (in the
  browser's locale), so a glance tells you your last edits landed. "Unsaved
  changes…" and "Saving…" read a shade stronger (item 6).
- **The built-in Area and Resource templates** start with empty bullets
  instead of instructional prose, which used to be saved as real body text.
  Templates you saved in Templates are your content and are not changed
  (item 5).

## [2.30.0] - 2026-10-23

### Dependencies
- `utoipa` 5 → 6 (#102). We only use its `ToSchema`/`IntoParams` derives: no
  spec is generated or served, and the removed features (expression `ignore`,
  `serde_norway` YAML) are unused. MSRV 1.88 ≤ our 1.97.
- `taiki-e/install-action` 2.87.28 → 2.87.29 (#99).
- **Deferred:** the AWS SDK group bump (#100) does not compile. `aws-types`
  1.7.0 moved to `aws-smithy-schema` 1.x while `aws-config` 1.12 and the SDK
  crates are still on 0.2.1, and the version set that compiles pulls a
  days-old RustCrypto rewrite (ecdsa 0.17 / p256 0.14) into SigV4 signing.
  `tower-http` 0.7 (#101) would still build two copies alongside reqwest's
  0.6. Both will be revisited.


### Added — Add to My Day while creating a task
The add-task form (a node's task panel and the Inbox) has a ☀ toggle that puts
the new task in My Day in the same request (#98, item 7), so you no longer
create the task and then add it to My Day separately. It is off by default and
resets after each add. Editing a task gets no extra control: each row's own ☀
action already does this immediately, and a second control that waits for Save
would drift from it.

### Added — Undo when completing a task
Completing a task anywhere (a My Day row or `Space`, a node's task panel, the
Inbox) shows a "Task completed" toast with **Undo** (#98, item 2). Undo puts
back the previous status (In Progress stays In Progress) and, for a task
carried over from an earlier day, its original My Day date.

### Fixed — completing tasks
- **Carried-over tasks no longer vanish from My Day when completed.** My Day
  keeps a done task only if its My Day date is the viewed day, so a task
  carried over from an earlier day dropped out on completion: the "X / Y done"
  counter shrank its total instead of counting it. Completing a carried-over
  task now moves its My Day date to today ("done today"), using the viewer's
  local date (`common::task::done_toggle`).
- **No more duplicate occurrences of recurring tasks.** Completing a recurring
  task schedules the next one; reopening it (unticking, or Undo) left that
  occurrence behind, so completing it again created a duplicate. Reopening now
  soft-deletes the scheduled occurrence if it is still open and untouched; one
  you have already started or finished is kept. Migration `032` adds
  `node_tasks.recurrence_parent_id`, used only for this link.
- **Cancelled tasks behave the same in every list.** The node panel and Inbox
  compared status against the string `"done"`, so clicking a ticked Cancelled
  task marked it Done instead of reopening it (and the Inbox showed it
  unticked). All lists now share one rule, `TaskStatus::toggled`.
- **Double-clicking a checkbox no longer races two updates** in the node panel
  and Inbox (only My Day had the in-flight guard).

### Security — ctutils constant-time fix (RUSTSEC-2026-0385)
`ctutils` 0.4.2 → 0.4.5 (lockfile only). Published 2026-10-23: mask generation
and `u128` comparisons were not constant-time. It is transitive via `digest`
0.11, which backs `hmac`/`sha2` (ours, the AWS SDK's request signing, sqlx,
zip), so HMAC verification could leak timing. Upgraded rather than ignored;
0.4.5 over the minimal 0.4.4 for its further Thumb-1/`Choice` hardening.

### Security — recurring tasks keep their owner
The next occurrence of a recurring task was created for whoever completed it.
A node editor completing someone else's recurring task therefore took over
the series, and it disappeared from the owner's lists. The occurrence is now
always created for the series owner, and retracting one is owner-scoped.

### Changed — one completion path (refactor)
The four hand-written done-toggles are replaced by
`ui::components::task_actions::toggle_done` and a shared `TaskCheckbox` in the
row scaffold. `UpdateTaskRequest` derives `Default`, so updates no longer
spell out every unchanged field as `None` (this also replaces `inbox_triage`'s
`blank_update`). The
`Space` shortcut no longer shows a bare "Toggled" toast.

## [2.29.0] - 2026-10-22

### Added — collapsible notes on a node page
Nodes with many notes took a lot of scrolling. Each note in a node's note panel
now has a chevron that collapses it to a single line: its first non-empty line
with Markdown syntax stripped (`## Meeting **notes**` → "Meeting notes"), so it
works as a title, plus the timestamp. Click the line or the chevron to expand.
The section header has **Collapse all / Expand all**.
- **Persistent per account.** State is saved server-side in the existing
  per-user `editor_prefs` (migration `031`: new `collapsed` column, `height` now
  nullable), so it follows you across devices and does not reset on refresh.
  Notes default to expanded. Editing always shows the note expanded, and a note
  deep-linked from the Notes feed opens expanded without changing what is saved.
- **API.** `PUT /editor-prefs` now takes optional `height` and `collapsed`, and
  changes only the fields sent (COALESCE upsert), so collapsing never resets a
  saved height. New `PUT /editor-prefs/collapsed` handles bulk collapse/expand
  (at most 500 ids; expanding only updates existing rows). Both are owner-scoped,
  parameterized, and limited to notes.
- **Tests.** Unit tests for `common::note::note_title`, route validation tests,
  real-Postgres repo tests (field-by-field merge, bulk, duplicates, owner
  isolation), and e2e specs for collapse persistence and Collapse/Expand all.

### Security — cargo-audit ignore list reviewed (2026-10-22)
- Dropped two stale ignores, RUSTSEC-2026-0002 (`lru`) and RUSTSEC-2026-0097
  (`rand`). Neither matched `Cargo.lock` any more.
- Fixed the newer `lru` advisory RUSTSEC-2026-0253 (unsound) by **upgrading**
  rather than ignoring: `aws-sdk-s3` 1.138.1 → 1.152.0 (chosen over the
  day-old 1.154.0) moves `lru` 0.16.4 → 0.18.5. It also refreshes the
  `aws-smithy-*` runtime and drops the legacy `http-body` 0.4.
- Re-reviewed the two remaining ignores. `paste` (RUSTSEC-2024-0436) is a UI-only
  Leptos proc-macro. For `rsa` (RUSTSEC-2023-0071), the earlier rationale was
  wrong: `sqlx-mysql` is never compiled at all; it appears only because
  `Cargo.lock` records optional deps regardless of features. No fixed `rsa`
  exists yet.
- Moved off yanked `chacha20` 0.10.1 → 0.10.2 and `spin` 0.9.8/0.10.0 →
  0.9.9/0.10.1. `cargo audit` now reports no vulnerabilities and no warnings.

## [2.28.3] - 2026-10-22

### Fixed — notes can be deleted from a node's page
The note panel on a node page offered Edit but no Delete, so a note could only
be removed from the Notes feed. Each note card now has a "Delete note" button
next to Edit (owner only, same gate as Edit) with the feed's behaviour: instant
soft delete plus an Undo toast. Both surfaces call the new shared
`note_actions::delete_note_with_undo` instead of the feed's inline copy. The
API was already owner-scoped (`DELETE /notes/{id}`, `/restore`); no backend
change. New e2e spec `notes.spec.ts` covers delete and Undo on the node page.

### Changed — Leptos 0.8.22 (unblocked)
`leptos` 0.8.20 → 0.8.22 and `leptos_router` 0.8.15 → 0.8.17, with the
transitive `server_fn_macro_default` 0.8.5 → 0.8.6 moved explicitly. The
Dependabot group bump (#87) left it on 0.8.5 (syn 2) next to
`server_fn_macro` 0.8.12 (syn 3) and broke the wasm build, so #87 held Leptos
back. The real fix is updating that one transitive crate (`.claude/ERRORS.md`).
Side effect: the unmaintained `proc-macro-error2` (RUSTSEC-2026-0173, and a
future-incompat warning) leaves the dependency graph.

### Security — TLS certificate verification advisories
Lockfile bumps for two advisories published 2026-10-19/20 that let TLS
verification trust distrusted intermediate certificates on the API's outbound
HTTPS (Cognito, S3, webhooks): `rustls-webpki` 0.103.15 → 0.103.16
(RUSTSEC-2026-0382) and `webpki-root-certs` 1.0.7 → 1.0.10 (RUSTSEC-2026-0383,
distrusted emSign intermediates). `cargo audit` is clean again.

### Changed — dependency updates (#87, #89)
- Cargo minor/patch (#87): tokio 1.53.3, serde_json 1.0.154, reqwest 0.13.5,
  jsonwebtoken 11.1.0, uuid 1.28.0, thiserror 2.0.21, tokio-util, async-trait,
  sha2, base64, flate2, http-body-util.
- GitHub Actions (#89): taiki-e/install-action 2.87.28,
  docker/setup-buildx-action 4.4.1, docker/build-push-action 7.4.0,
  actions/upload-artifact 7.0.2, docker/login-action 4.6.0 (every new SHA pin
  verified against its release tag).

## [2.28.2] - 2026-10-17

### Security — ammonia 4.2.4, zip 9 (new advisories)
- `ammonia` 4.2.3 → 4.2.4 (RUSTSEC-2026-0373: CSS `url(` matched
  case-sensitively — sanitizer bypass).
- Direct `zip` dependency 8 → 9.0.4 (RUSTSEC-2026-0367/0368/0369: extraction
  symlink escape, SUID bits, permissions through symlinks). Ember Trove only
  *writes* ZIPs (`routes/export.rs`), so it never hit the extraction paths, but
  the vulnerable crate is gone from the runtime graph. zip 9's `name()` now
  returns `Result`; the export test helper was updated.
- Removed the unused `utoipa-swagger-ui` dependency. Its build script pulled
  `zip` 3.0.0 (same three advisories) to unpack a Swagger UI bundle that was
  never mounted: no route served `/swagger-ui/`, despite README saying so (README
  corrected). Removal beats suppression: `cargo audit` is clean with no new
  ignores, and `Cargo.lock` sheds ~100 lines. The prod nginx deny rule for
  `/swagger-ui` and `/api-docs` stays as defense in depth.

### Security — UI image installs a pinned, checksum-verified trunk
`deploy/Dockerfile.ui` piped an unpinned installer script from cargo-binstall's
`main` branch into `bash` and installed whatever trunk was latest. When the
binary download timed out (develop CI, 2026-10-16) binstall fell back to
`cargo install trunk` without `--locked`, resolved newer dependencies
(`lightningcss` vs `cssparser`) and failed to compile, breaking the e2e job — and
the same Dockerfile builds the release image. The image now downloads the
trunk **0.21.14** release binary for the build arch (x86_64 / aarch64),
verifies its **SHA-256** (published values cross-checked against the
tarballs), retries transient network errors, and never builds from source.
Native-mode docs now pin `cargo install trunk --version 0.21.14 --locked`.

### Fixed — command palette sometimes ignored Escape
Escape only closed the Cmd-K palette when focus was inside it, and the input
was focused on the next animation frame after opening — so an Escape pressed in
that window (or after clicking the panel chrome) was silently dropped. This was
the intermittent `palette.spec.ts` "closes on Esc" e2e failure. The global
keyboard dispatcher now closes the palette on Escape regardless of focus
(priority resolved by a pure, unit-tested `common::keyboard::escape_target`:
palette → help → node-page back), the panel's own handler stops propagation so
Escape is never handled twice, and the input is focused as soon as it mounts
instead of on a (throttleable) animation frame. New e2e regression: Escape with
the input blurred still closes the palette.

### Fixed — e2e flakes from the API write rate limiter (HTTP 429)
The Playwright suite shares one client IP and creates its fixtures through the
API, so on fast runners it exceeded the production write budget (10 req/s,
burst 100) and a random handful of specs failed — intermittently on develop CI
once all 11 checks became required. The budget is now chosen by a pure
`rate_limit_budget()`: the relaxed e2e budget requires **both** the
`e2e-bypass` cargo feature (never in release images; checked via `cfg!` at
compile time) **and** `E2E_AUTH_BYPASS=1` — the same double gate as the auth
bypass — and logs a warning when active. Production limits are unchanged and
pinned by a unit test.

## [2.28.1] - 2026-10-16

### Security — JWKS refetch on unknown `kid` (key rotation)
The JWKS cache previously refreshed only on its 1-hour TTL, so a Cognito
signing-key rotation would reject every login until the cache lapsed. A token
whose `kid` is missing from a fresh cache now triggers one refetch, rate-limited
to once per 60 s (the `kid` is unauthenticated input, so forged kids cannot
force a fetch per request). Concurrent requests share a single refetch, and a
failed refetch keeps serving the still-valid cached set instead of failing auth.
The cache policy is a pure function (`jwks_action`) with unit tests.

### Security — timeout on all IdP HTTP calls
The OIDC client was built with `reqwest::Client::new()`, which has no timeout,
so a hung Cognito endpoint could pin a login/refresh/JWKS request (and its
tokio task) indefinitely. All IdP calls (discovery, JWKS, token
exchange/refresh, revocation, ChangePassword) now share a client with a 10 s
total timeout, matching the webhook dispatcher.

### Changed — local/e2e S3 is now SeaweedFS (MinIO images withdrawn)
MinIO's community images (`minio/minio`, `minio/mc`) were removed from Docker
Hub and quay, breaking `docker compose up` and the CI `e2e smoke` job. The dev,
e2e and k8s stacks now run SeaweedFS (`chrislusf/seaweedfs:4.48`, Apache-2.0)
as service `s3` on :9000 with the same credentials; `s3-init` creates the
bucket idempotently. Production (AWS / Lightsail S3) is unaffected.
- **Security:** the local bucket is now **private** — the old init made it
  anonymously readable (`mc anonymous set download`), which was never needed
  because the API serves downloads via presigned URLs.
- The MinIO console (:9001) is gone. The old `deploy_miniodata` volume is no
  longer used; remove it with `docker volume rm deploy_miniodata` once you no
  longer need its local test attachments.
- k8s: `deploy/k8s/minio.yaml` → `deploy/k8s/s3.yaml` (StatefulSet/Service
  `s3`, readiness probe on `/healthz`); `S3_ENDPOINT` → `http://s3:9000`.

### Security — dependency advisories (cargo audit)
Lockfile-only bumps clearing 12 RUSTSEC advisories published since v2.28.0:
`ammonia` 4.1.4 → 4.2.3 (RUSTSEC-2021-0157/0158, sanitizer XSS + CSS `url()`
escaping), `rustls` 0.23.40 → 0.23.46 (RUSTSEC-2026-0285/0346/0348/0349; pulls
`aws-lc-rs` 1.18.2 / `aws-lc-sys` 0.46.0), `h2` 0.4.20 (RUSTSEC-2026-0258),
`quinn-proto` 0.11.19 (RUSTSEC-2026-0338..0342), `event-listener` 5.4.2.
Remaining informational warnings (not failures): `proc-macro-error2`
unmaintained (RUSTSEC-2026-0173) and `lru` unsound (RUSTSEC-2026-0253), both
transitive.

### Tests — Cognito additive token/discovery changes (rollout from 2026-11-04)
Regression tests pin that `OidcClaims` and the OIDC discovery document parse
tokens and metadata carrying Cognito's new `acr` / array-valued `amr` claims
and `acr_values_supported` / `code_challenge_methods_supported` /
`grant_types_supported` members. No behaviour change was needed: parsing
already ignores unknown fields. The tests guard against a future
`deny_unknown_fields` locking every user out.

## [2.28.0] - 2026-07-25

### Changed — graph node palette muted to earth tones
The graph's node-type fills were the last saturated Tailwind-600 categoricals
from before the design refresh. Per the approved comp, ember (Article) stays
the one warm anchor and the other four hues keep their family but drop
saturation: Project `#2563eb → #5c6f96` (slate-indigo), Area `#16a34a →
#78864f` (moss), Resource `#9333ea → #8a5a7e` (plum), Reference `#dc2626 →
#a1493c` (brick — red is reserved for urgency). Strokes and legend follow.
Shapes remain the primary (color-blind-safe) type encoding; edge colors are
deliberately unchanged.

## [2.27.2] - 2026-07-25

### Changed — backlog sweep: CTA classes on heat tokens, form-control radius, modal radius
- All primary CTA backgrounds migrate from raw `amber-*` utilities to the
  phase-3 heat tokens: `bg-amber-600 → bg-ember`, `hover:bg-amber-700 →
  hover:bg-ember-strong` (new `--color-ember-strong` token, amber-700),
  `bg-amber-600/90 → bg-ember/90` — 13 files, identical hex values, zero
  visual change. Contextual dark-variant and text ambers stay for the
  incremental migration (they need per-theme token values to move).
- Native `<input>`/`<select>`/`<textarea>` controls drop the last bare
  `rounded` (4px) for the standard `rounded-lg` — 25 sites (task form
  selects/date, search date filters, links/permissions/node-view inline
  forms). Badges and chips deliberately keep their tighter radius.
- The change-password modal card joins the `rounded-2xl` modal convention
  (was the last `rounded-xl` modal).

### Documentation — POLICY §13 caught up with reality
The coverage section still said "report-only today"; CI has enforced a 24%
floor since v2.23.0. §13 now describes the hard gate and the
floor-follows-baseline rule.

## [2.27.1] - 2026-07-25

### Tooling — weekly dependency bumps (Dependabot #67, #68, #69, #70)
`jsonwebtoken` 10.4 → 11.0 (major: none of the breaking items touch our
`auth/oidc.rs` usage — removed insecure-validation escape hatches and
renamed key accessors we don't call; API tests exercise real token
validation and pass), `base64` 0.22 → 0.23 (major, mechanical), nine
minor/patch crate bumps, and the pinned GitHub Actions SHA refresh.

### Fixed — next-version.sh scanned four releases of commits
Release tags live on main-side merge commits that are never ancestors of
develop, so `git describe` from develop walked back to v2.22.2 and the
auto-detected bump had been correct only by coincidence since then (it
proposed minor for this deps-only release). Now picks the highest `v*`
tag by version sort; `tag..HEAD` ranges work regardless of ancestry.

## [2.27.0] - 2026-07-25

### Changed — note editors are visibly resizable everywhere
Long notes were hard to edit: the field opened at ~4 lines and the only way
to grow it was the native bottom-right corner grip — tiny and nearly
invisible on tinted note cards, so it read as fixed. `ResizableEditor` now
renders an always-visible drag bar along the editor's bottom edge; drag it
(mouse or touch, pointer-capture keeps the drag alive) to resize, with the
native corner grip still available. The node page's note *edit* field —
previously a hand-rolled textarea duplicating the shared component's
resize/persist logic — now renders through `ResizableEditor` too, so every
note surface (node-panel add + edit, notes-view compose) shares one look
and behavior; per-note heights keep persisting via the editor-prefs API
(drag once, the editor reopens at that size). Task title editors inherit
the same drag bar.

### Added — display typeface, heat tokens, and the spark (design phase 3)
The identity pass, implementing the approved comp:
- **Fraunces** (variable, self-hosted latin subset, SOFT axis raised via the
  `.font-display` utility) is the display face — applied only where the app
  "speaks": page titles (via `PageHeader`), the wordmark, My Day zone names
  (now sentence-case display; DOM text unchanged), and empty-state messages.
  All interface text stays Inter.
- **Heat tokens** in Tailwind v4 `@theme` (`--color-ember/glow/heat-high/
  heat-max`): warm color encodes urgency, informational stays stone. New
  code uses the generated utilities; existing amber-* classes migrate
  incrementally as files are touched.
- **Spark on completion** (`ui/src/spark.rs`): completing a task strikes a
  ~0.5 s burst of seven ember particles off the checkbox — fixed-position
  overlay on `<body>`, so row markup and e2e selectors are untouched;
  timer-based cleanup; fires only on the transition *to* done; skipped
  entirely under `prefers-reduced-motion`. Wired into all three task rows
  (My Day/Kanban, Inbox, node task panel).
- **Hearth meter**: the My Day header's "X / Y done" counter gains a small
  flame that lights and brightens with the day's done fraction (unlit
  outline at zero; 0.6 s opacity transition is the only motion; counter
  text format unchanged).

### Changed — shared PageHeader and EmptyState primitives (design phase 2)
Top-level views now render their header through one `PageHeader` component
(`ui/src/components/page_header.rs`: `px-4 md:px-6 py-4` bar, optional
22 px amber icon, `text-lg` title, `text-xs` subtitle, right-aligned
action slot) instead of seven hand-rolled variants — converted: My Day,
Inbox, Calendar, All Nodes (reactive title), Notes, Dashboard, Tags (which
gains its sidebar `label` icon). The padded settings pages (admin, backup,
permissions, templates, webhooks) align to the same `text-lg font-semibold`
title scale (webhooks was `text-2xl font-bold`). Page-level empty states
render through one `EmptyState` (48 px muted icon + line + optional hint) —
converted: All Nodes, Inbox, Notes, Dashboard, and Search (previously a
smaller `text-4xl` outlier); My Day's in-zone empties intentionally stay
compact. Radius convention is now stated and enforced by usage: cards
`rounded-lg` (inbox list container was `rounded-xl`), popovers
`rounded-xl`, modals `rounded-2xl` (add-favorite was `rounded-xl
shadow-xl`, now matches its siblings incl. border); card row dividers unify
on `divide-stone-100 dark:divide-stone-800` (node list was `stone-200`).
Pattern recorded in `.claude/patterns/page-scaffold.rs`, linked from
`.claude/rules/leptos.md`.

### Changed — self-hosted fonts; icon FOUT and offline icons fixed (design phase 1)
Inter and Material Symbols now ship from `/fonts/` (`ui/public/fonts/`,
copied by Trunk) instead of Google Fonts. The icon font is subsetted to the
96 icon names the UI uses (~91 KB vs ~4 MB) and loads with
`font-display: block`, so cold loads no longer flash raw ligature names
("wb_sunny", "call_merge") while the font downloads. Because the service
worker only caches same-origin requests, the cross-origin icon font was
never available offline — self-hosting fixes missing icons in the offline
PWA (SW cache bumped to v6 to evict the old shell). After adding a *new*
icon name, run `scripts/refresh-icon-font.sh` and commit the refreshed
`.woff2`. No request leaves the origin for fonts anymore.

### Security — ammonia 4.1.3 → 4.1.4 (RUSTSEC-2026-0213)
Advisory published 2026-07-24 against the HTML sanitizer that guards all
user-supplied markdown; lockfile-only bump to the fixed release, caught by
the PR's `cargo audit` gate.

### Security — CSP drops Google Fonts origins; SPA shell no longer browser-cached
With fonts self-hosted, `https://fonts.googleapis.com` (style-src) and
`https://fonts.gstatic.com` (font-src) are removed from the CSP in all
three nginx configs (`deploy/nginx.conf`, `nginx.local-auth.conf`,
`nginx.prod.conf`) — no third-party origins remain in the policy.
`index.html` now ships `Cache-Control: no-cache` (via `expires -1`, which
preserves the inherited server-level security headers), so browsers can't
heuristically cache a stale shell across deploys; `/fonts/` gets a 7-day
policy so the in-place-refreshed icon subset can't be pinned by the 1-year
immutable rule for hashed assets.

### Changed — one primary amber; palette and modal normalization (design phase 1)
- All labeled primary CTAs now use `bg-amber-600 hover:bg-amber-700`
  (attachments upload, change-password, search preset save, search type
  filter pill, add-favorite); the graph toolbar's active-toggle states
  follow (`bg-amber-600/90`). Previously five surfaces sat a half-step
  lighter at amber-500.
- Retired the two stray blues: the search "matched in note" badge (was
  blue-tinted) and its amber "matched in task" twin are both neutral stone
  now — informational badges carry no accent; the Inbox "assign to node"
  row action hovers amber like every other context action (was blue).
- One modal backdrop recipe (`bg-black/50 backdrop-blur-sm`): command
  palette was `/40`, add-favorite had no blur, change-password had a
  dark-mode-only `/60`; fast-capture's panel joins its siblings on
  `bg-white dark:bg-stone-900` (was `bg-stone-50`).
- Inbox header matches the shared header shape (`text-lg`, 22px icon — was
  the lone `text-xl`/26px outlier).
- My Day's keyboard/drag hint line is hidden below `md` — it named keys a
  phone doesn't have and wrapped to three lines.

## [2.25.0] - 2026-07-20

### Changed — node task panel joins the shared task-row layout (task-row phase 3)
The node page's task rows adopt the shared scaffold: standard checkbox,
priority as the colour dot beside the title (was an icon+label badge), the
standard `⚠ due ‹date›` badge (was `event` icon + "· overdue"), unified
action order (my-day · edit · delete) with the shared compact button style,
and the panel's first responsive behavior — titles wrap on phones and
truncate on desktop like every other task list. The status badge
(in-progress/cancelled) stays. Completes the three-list unification.

### Changed — Inbox rows match My Day; shared task-row scaffold (task-row phase 2)
The Inbox rendered tasks as cards with a bottom action bar and its own
badge conventions; My Day, the Inbox, and the node task panel each
hand-rolled a different row. A shared display-mode scaffold
(`task_row_scaffold.rs`: geometry, checkbox/title classes, priority-dot and
due-badge builders) now drives both My Day and the Inbox: flat rows in one
bordered list, title first, wrapping meta line (due + recurrence), compact
right-side action cluster in the same order (context · edit · delete).
Priority is the colour dot with an accessible label everywhere; overdue
colours the due badge, not the title. Node-panel port follows in phase 3.

### Changed — My Day rows: title first, compact icon carryover (task-row phase 1)
The My Day row led with a metadata line (parent chip, "carried from … —
still today? Yes No") and buried the task text under it; the due date floated
at the row's right edge and five controls fought for one cramped line on
phones. Rows now lead with the title; a small wrapping meta line below holds
the parent chip, due date, and a "carried ‹date›" badge whose single ✓
re-stamps the task to today (aria-label "Keep on today"). The "No" text
button is gone — it duplicated the ✕ remove-from-today action already in the
cluster. Desktop keeps single-line density; phones wrap. First step of the
unified task-row plan (Inbox and node-panel rows follow).

## [2.24.4] - 2026-07-20

### Fixed — My Day task titles wrap on phone widths
On an iPhone the My Day column is narrow and the row's `truncate` cut every
long title to one ellipsised line. Small screens now wrap the full title
across multiple lines (priority dot and due date stay pinned to the first
line); `sm:` and up keep the single-line truncation so desktop list density
is unchanged. The Inbox and node task-panel rows already wrapped — only the
`KanbanTaskRow` truncated. E2e pins both behaviors by measuring the rendered
title height at 375px vs 1280px.

## [2.24.3] - 2026-07-19

### Fixed — the graph works on touch devices
On a phone or tablet the graph was pan/zoom only — and worse, the canvas
touchstart's preventDefault suppressed the browser's synthesized clicks, so
nodes couldn't be dragged, opened, or used for edge-create at all. Nodes now
handle touch directly: drag with a finger (position persists on release, and
on iOS touch-cancel), tap to open the node (double-tap is an OS zoom gesture,
so tap replaces double-click on touch), and tap to pick source/target in
edge-create mode. Mouse and touch drags share one code path.

## [2.24.2] - 2026-07-18

### Tooling — Rust toolchain 1.96 → 1.97.1
Routine ~6-week stable review (policy §12). Full gate green with zero new
clippy lints. New watch item surfaced by 1.97: a future-incompatibility
warning for the transitive `proc-macro-error2 2.0.1` (via the Leptos macro
crates) — build-time only, upstream's to fix, re-check on the next Leptos bump.

### Tooling — daily TLS cert-expiry monitor for prod
The 2026-06-17 HTTPS outage was a silent renewal failure: nothing alerted
until the cert actually expired. A scheduled GitHub Actions workflow
(`cert-check.yml`) now checks the live cert daily and fails — emailing the
maintainer via normal workflow-failure notifications — when under 21 days
remain (healthy renewals keep it ≥ ~60) or when the served chain doesn't
verify. Lives in the repo rather than on the host precisely because host-side
renewal state is where the config drifted unseen last time.

## [2.24.1] - 2026-07-18

### Fixed — Fit actually fits (and the minimap stops lying about the viewport)
The graph's Fit button hard-reset to 100% zoom at the origin, which could
leave a clustered layout entirely off-screen. It now computes a real
fit-to-content transform (`common::graph_layout::fit_transform`, moved from
the UI so it is host-tested) from the current positions. All viewport math —
Fit, auto-arrange framing, minimap click-to-centre, and the minimap's
viewport-indicator rectangle — now measures the actual graph canvas
(`#graph-svg`) instead of the window, removing a sidebar-width bias that
overshot fits to the right and oversized the minimap indicator. E2e
regression: far-away nodes are brought into the viewport by Fit.

## [2.24.0] - 2026-07-18

### Changed — auto-arrange clusters connected nodes instead of laying rows
The graph's Auto-arrange button ran a BFS-layered hierarchical layout: every
node was assigned a layer and each layer became a horizontal row — connectivity
had almost no influence on proximity. It now runs a force-directed cluster
layout (`common::graph_layout::cluster_layout`, pure + host-tested): edges
attract, nodes repel, so hubs become star centres with satellite rings that
widen with degree, and weakly-connected groups separate into distinct clusters.
The refinement is **mental-map preserving** — it seeds from the current
arrangement, keeps the user's chosen edge lengths as spring rest lengths
(deliberate long bridges between clusters are not contracted), and preserves
the coordinate frame. Initial page load uses the same engine with all saved
positions *pinned*: a node that has never been placed settles near its
neighbours instead of being scattered randomly, and saved positions never
move. Deterministic (UUID-hash jitter, no `Math.random`), with a minimum
node-spacing pass and grid packing for never-placed disconnected components.
Replaces ~450 lines of WASM-only untested layout code; covered by 10 unit
tests plus an e2e regression ("clusters a star around its hub, not in rows").

### Added — the graph is keyboard-navigable and screen-reader-legible (keyboard phase 3)
Graph nodes were mouse-only and invisible to assistive tech. Each node is now
a focusable `button` — `tabindex="0"`, `role="button"`, an `aria-label`
("〈title〉, 〈type〉 node") — with a sky-blue focus ring and Enter/Space
activation (open the node, or select it in edge-create mode). Tab moves between
nodes; done with native focus, so no custom cursor. (Arrow-key *spatial*
navigation and the once-planned `KeyboardScope` model are not needed for this
and are dropped/deferred — see `.claude/ROADMAP.md`.) Covered by a new
`graph.spec.ts` case.

### Fixed — global shortcuts no longer leak through an open overlay (keyboard phase 2)
With the help modal open, pressing a global shortcut like `g` navigated away
*through* the modal — help (unlike the other modals) doesn't move focus into
itself, so the editable-guard didn't catch it. Each registry entry now carries
an `in_overlay` flag and `match_global` takes an `overlay_active` argument: the
navigating shortcuts (`n`/`g`/`/` and the contextual `d`) are suppressed while
the palette or help owns the keyboard, but the overlay-control keys
(`⌘K`/`?`/`Escape`) still work. (Regression-tested red→green in
`palette.spec.ts`.) This is the overlay-scope slice of the phase-2 plan; the
broader view-scope model folds into phase 3, where the graph keyboard cursor
gives it a concrete consumer — see `.claude/ROADMAP.md`.

### Changed — shortcut registry (unified-keyboard-model, phase 1)
The six global shortcuts (`n` `g` `/` `⌘K` `?` `Escape`) now live in one
registry, `common::keyboard::GLOBAL`, that drives **both** dispatch (via the
host-tested pure `match_global`) **and** the help modal's "Anywhere" table
(rendered from the same table) — so a documented shortcut that doesn't fire,
or vice-versa, is now impossible. The two `layout.rs` window listeners are
collapsed into one owned dispatcher with a single `on_cleanup`. No user-facing
behavior change. Adds an e2e for the help modal (`?`), which was untested.
(View-specific shortcuts and the contextual `d` migrate to the registry with
the phase-2 scope model.)

### Fixed — keyboard-handling foundation (unified-keyboard-model, phase 0)
First step of the v2.24.0 keyboard/a11y plan (`.claude/ROADMAP.md`), fixing two
real bugs with no UX change:
- The "is the focused element editable?" guard that stops single-key shortcuts
  from firing while typing was copy-pasted in three handlers, and the inbox-
  triage copy had **drifted** — it omitted `<button>` and `contenteditable`, so
  a shortcut could fire mid-edit there. Extracted one shared guard
  (`ui/src/keyboard.rs` over a host-tested pure fn
  `common::keyboard::target_is_editable`) and reconciled all three call sites.
- The Cmd/Ctrl-K palette window listener (`layout.rs`) had no `on_cleanup`,
  leaking a handle that violates the project's listener-lifecycle rule; added
  the cleanup.

### Tooling — `scripts/preserve-ghcr-tags.sh` (GHCR image-tag archival)
One-time helper to copy release image tags from the old `jchultarsky101` GHCR
namespace (pre-2026-07 transfer) into the new `jchultarsky` one before the old
packages are deleted — registry-to-registry, idempotent, resumable. Optional
`TAG_FILTER` (ERE) restricts the range and `DRY_RUN=1` previews without
copying; the summary refuses to say "safe to delete" while any tags remain
filtered-out and old-namespace-only. Requires a `write:packages` PAT +
`docker login` (package writes are credential-scoped).

### Added — zero-AWS local login via bundled Keycloak (v3 groundwork)
`./scripts/dev-local.sh` brings up the full stack **plus a Keycloak OIDC
issuer** — no AWS account, Cognito pool, or secrets file needed to log in and
evaluate the app (the main OSS-adoption barrier). A protocol mapper emits
group membership under the same `cognito:groups` claim the app already reads,
so the security-critical token-validation path is **unchanged** — the only API
change is a guard on `/auth/change-password` (Cognito-only) that returns a
clean "managed by your identity provider" message against other issuers,
with a host-suffix detection helper + unit test. Realm fixture seeds `admin`
and `user` accounts (dev-only, not secrets). Verified end-to-end: login →
Keycloak → callback → `/api/auth/me` returns `roles:["admin"]` from the mapped
claim, and admin-only UI (Users/Permissions/Backup) renders. Files:
`deploy/keycloak/realm-ember-trove.json`, `deploy/docker-compose.local-auth.yml`,
`deploy/nginx.local-auth.conf`, `scripts/dev-local.sh`; README quickstart.

### Fixed — Keycloak local-login page now renders styled
The local-auth login page loaded unstyled: Keycloak's theme assets
(`/resources/**.css|.js|.ico`) were captured by the SPA's static-asset regex
location (`~* \.(css|js|ico…)$`), which nginx evaluates *before* the
`/resources/` proxy prefix, so they 404'd from the SPA root. Marked the
`/realms/` and `/resources/` proxy locations `^~` so the prefix wins over the
regex; all theme assets now serve 200 from Keycloak. Verified in a browser.

## [2.23.0] - 2026-07-17

### Tooling — coverage floor raised 17% → 24%
The v2.23.0 test work lifted api+common line coverage from ~18.7% to 25.96%;
the CI floor follows it up (same ~2-point margin as the original gate), so
the gains are now protected against regression.

### Added — palette commands for Search and Webhooks
The command palette is the primary navigation surface (since `/` opens it),
but `/search` had no Go-command — the 2026-07-17 review flagged the full
search page (presets, filters, full-text results) as near-undiscoverable.
Decision recorded in `.claude/ROADMAP.md`: keep the page, close the parity
gap. Adds `Go to Search` and `Go to Webhooks` palette commands with synonym
keywords; e2e-covered in `palette.spec.ts`.

### Added — webhooks management UI (`/webhooks`)
The webhooks backend (complete and SSRF-hardened since its introduction) was
headless — no UI called it. New sidebar entry + view: list with per-hook
Active/Paused toggle and signed indicator, create/edit form with per-event
checkboxes and HTTPS endpoint field, delete via the standard confirm modal.
Server validation errors (e.g. SSRF-blocked URLs) surface as toasts.
Covered by `e2e/tests/webhooks.spec.ts`.

### Fixed — webhook updates no longer wipe the stored secret
`PUT /webhooks/{id}` wrote `secret` unconditionally, and clients only ever
see the masked secret — so any UI edit (even an Active toggle) would have
silently cleared or corrupted the signing secret. `UpdateWebhookRequest.secret`
now uses the `deser_double_opt` PATCH pattern (absent → keep, null → clear,
value → replace) and the repo SQL only touches the column when the field was
present. Serde regression tests pin all three cases; the e2e spec verifies a
toggle leaves the secret in place.

### Tooling — repo-layer tests against real PostgreSQL (v2.23.0)
The repo layer's SQL was previously verified by nothing (stub-only router
tests). New `pg-tests` cargo feature gates `api/src/repo/pg_tests.rs`:
`#[sqlx::test]` gives each test its own freshly-migrated database. First
four tests pin node owner-scoping (`list_all_for_owner` vs `list_all`),
share-token expiry filtering, the node-scoped revoke SQL from the v2.22.4
security fix, and the task soft-delete → restore → purge lifecycle. New CI
job `repo tests (postgres)` runs them against the same postgres:16 service
the migration check uses; the default `cargo test` run stays database-free.

### Security — share-token and webhook-dispatch hardening (2026-07-17 review)
Three findings from the full-codebase security review, each with a regression test:
- `/share/{token}` now sits inside the rate-limited router group. It was the
  only unauthenticated endpoint outside the governor — and the one that
  performs a token lookup.
- `DELETE /nodes/{id}/share/{token_id}` scopes the revocation to the node in
  the path (`WHERE id = $1 AND node_id = $2`). Previously the repo deleted by
  token id alone, so the owner of any node could revoke any share token.
- Webhook delivery re-resolves and re-vets the target host at dispatch time
  and pins the HTTP client to the vetted addresses
  (`reqwest resolve_to_addrs`), closing the DNS-rebinding TOCTOU left by
  create/update-time-only SSRF validation. The SSRF guards moved to a shared
  `api/src/ssrf.rs` used by both validation and dispatch.

### Tooling — tests for the six previously-untested route groups (v2.23.0 start)
admin, backup, metrics, export, attachments, and editor-prefs — the most
privileged surfaces — had no tests at all (2026-07-17 review finding).
Added registration tests for all 15 routes plus behavior tests: non-admin
403s on admin/backup/metrics (including backup restore), export ZIP
owner-scoping (non-admin gets only their nodes; admin gets all), attachment
404s on unknown ids, and editor-prefs validation (entity-kind allowlist,
height clamp → 422). Test stubs now model canned nodes/attachments instead
of `unimplemented!` where these paths need them. Suite: 91 → 110 api tests.

### Tooling — e2e coverage for the graph view (v2.23.0)
The single largest UI surface (graph_view.rs, ~2.4k lines) had no e2e specs.
`graph.spec.ts` adds four: canvas rendering of created nodes, double-click
navigation to the node page, the full Add-Edge flow (source/target selection →
New Edge dialog → server-verified edge), and the orphans-only lens. Node
groups now carry `data-node-id` as a stable selector hook. Canvas
interactions use `dispatchEvent` — Playwright's positional clicks hang on
SVG actionability checks (recorded in `.claude/rules/e2e.md`).

### Documentation — open-source community health files
Added the standard community set for the now-intentionally-public repo:
`SECURITY.md` (private vulnerability reporting, scope, supported versions),
`CODE_OF_CONDUCT.md` (Contributor Covenant 2.1), issue templates (bug/feature,
with a security-report redirect) and a PR template mirroring the gates.
Declared `license = "MIT"` in all three crate manifests and corrected the
stale "no LICENSE in the repo" comments (the MIT `LICENSE` has existed since
the repo went public); `CONTRIBUTING.md` now links the new files and explains
the fork → `develop` flow for external contributors.

## [2.22.3] - 2026-07-16

### Security — patched ammonia mXSS and quinn-proto DoS advisories
- `ammonia` 4.1.2 → 4.1.3 (RUSTSEC-2026-0193): mXSS bypass via MathML
  `annotation-xml` encoding strip. Directly relevant — ammonia sanitizes all
  user-supplied markdown before render, so the bypass was a stored-XSS vector.
  Brings the html5ever 0.39 transitive chain along (semver-compatible).
- `quinn-proto` 0.11.14 → 0.11.16 (RUSTSEC-2026-0185, high 7.5): remote memory
  exhaustion via unbounded out-of-order stream reassembly (transitive dep).

### Changed — GitHub repository ownership moved to `jchultarsky`
The repo moved from `jchultarsky101/ember-trove` to `jchultarsky/ember-trove`.
Repointed all owner-pinned references: the prod/k8s GHCR image paths
(`ghcr.io/jchultarsky/ember-trove-{api,ui}`, previously pinned to the old owner
while the release workflow — which uses `${{ github.repository_owner }}` — now
publishes under the new one), the `repository` fields in `api`/`ui` `Cargo.toml`,
the README build-status badge, and the clone/tag URLs in docs. GitHub's rename
redirect keeps old URLs working, but the shields.io badge does not follow it.

### Operations — TLS auto-renewal repaired + documented
Production HTTPS cert expired (2026-06-17) after ~30 days of silently failed
auto-renewals: the host's certbot renewal config used `authenticator =
standalone`, which can't bind port 80 because the nginx proxy container owns
it. Switched renewal to the `webroot` method (the architecture nginx was
already built for), reissued the cert, and replaced the post-renewal nginx
reload hook with a Docker-direct version (no compose/env dependency). Proven
end to end with `certbot renew --dry-run`. The renewal setup — which lived
only on the host and had no repo record — is now captured in
`deploy/TLS-RENEWAL.md` (+ a version-controlled `deploy/renewal-hooks/reload-nginx.sh`).


## [2.22.2] - 2026-06-10

### Documentation — ROADMAP updates (v2.22.0 prod verification, AuthGate fix record)
Docs-only release; also serves as the live verification vehicle for the
v2.22.1 AuthGate deploy-resilience fix (an open tab should survive this
deploy's restart window).

## [2.22.1] - 2026-06-10

### Fixed — Deploys no longer force open tabs to re-login
`AuthGate` treated any failed `/api/auth/me` probe as "not logged in" and
immediately bounced the tab to Cognito — so the few seconds of API downtime
during a deploy restart logged every open tab out despite a still-valid
session cookie. The probe now retries transient failures (network errors,
5xx) with backoff for ~23 s before giving up; only an authoritative 401/403
ends the session. Diagnosed after three forced re-logins during the
2026-06-10 release train.

## [2.22.0] - 2026-06-10

### Added — My Day: carryover prompt and foldable overdue section
Carried-over tasks (focused on a previous day, still open) now ask
"still today?" inline: **Yes** re-stamps the focus date to today (clearing
the badge), **No** drops the task back to the backlog — making the morning
carry-over decision one click instead of silent stickiness. Overdue tasks
get their own foldable "Overdue · N" section above the backlog (red accent,
expanded by default) instead of mixing into the top of the list — visible,
but never a pinned guilt pile. Keyboard j/k order follows the display order
and skips folded overdue rows. The binary `focus_date` model is unchanged
(see the 2026-04-28 ADR).

### Tooling — E2E coverage for saved search presets
The presets UI (save current filters under a name, load, delete) already
existed but was untested and mislisted as missing in the ROADMAP backlog —
now pinned by an e2e spec (save → reload-persist → load applies the query →
delete).

### Added — Calendar quick-add
Clicking a day cell on the Calendar opens an inline composer; Enter creates a
standalone task due that day (it lands in the Inbox for triage like any other
capture), Escape cancels. Task chips still navigate to their node — clicks no
longer fall through to the cell. Day cells carry `data-date` attributes.

### Changed — Focus traps on the remaining modals
Create-node and add-favorite now trap Tab focus, return focus on close, and
carry `role="dialog"`/`aria-modal` — completing the modal a11y pass started
in v2.21.0 (quick capture, palette, delete confirm, help).

## [2.21.4] - 2026-06-10

### Fixed — Palette: commands no longer hijacked by body-text node matches
Typing a command-intent query like "theme" or "dark" could rank nodes whose
*bodies* mention the word above the command itself, so Enter opened a node
instead of running the command (found live-testing v2.21.3). The non-empty
query list is now ordered: title-matched nodes (the quick-switcher core) →
commands → body-only node matches → Create. Unit-tested (`ranked_actions`)
and pinned by an e2e regression with a bait node (14 specs total).

## [2.21.3] - 2026-06-10

### Tooling — E2E specs for inbox triage and the command palette
Eight new Playwright specs (13 total): triage `t`/`s`/`a` decisions with
API-verified server state, skip-wrapping and no-changes exit; palette
open/close, synonym command matching ("theme" finds dark mode), navigation
dispatch, dark-mode round-trip, node search→open, and node-context commands.
Triage specs clear the inbox up front (the working set is a mount-time
snapshot) and the smoke capture spec now cleans up its task. The triage card
gained a `data-testid` — task titles also exist in the CSS-hidden list behind
it, which strict mode rightly rejects; lesson recorded in
`.claude/rules/e2e.md`.

## [2.21.2] - 2026-06-10

### Tooling — Playwright e2e smoke suite
Browser-level smoke tests (`e2e/`, `scripts/e2e.sh`, CI job `e2e`) — the
direct response to v2.21.1, where both hotfix bugs were structurally
invisible to `cargo test`/clippy. Five specs: app shell + route title,
NL quick-capture (chips → inbox), soft delete → undo toast → restore,
the zombie-window-listener regression, and editor autosave (indicator +
server state). The suite runs against a dedicated Docker stack
(`deploy/docker-compose.e2e.yml`, compose project `ember-e2e`, tmpfs
Postgres) whose api is built with the new `e2e-bypass` cargo feature —
auth is short-circuited to a synthetic non-admin user. **Security:** the
release Dockerfile builds without features, so the bypass code path never
exists in shipped binaries, and even a feature-built binary requires
`E2E_AUTH_BYPASS=1` at runtime. No local Node needed: Playwright runs in
its official Docker image (`E2E_RUNNER=native` opts into local node).
Also: optional env vars (OIDC/S3) now treat empty strings as unset so
compose overrides can disable them.

## [2.21.1] - 2026-06-10

### Fixed — Zombie keyboard listener panics (hotfix)
`MyDayView` discarded its `window_event_listener` handle behind a comment
claiming Leptos auto-removes it on unmount — it does not. Every unmounted
My Day instance left a zombie keydown listener that read disposed signals on
the next keypress, panicked the WASM runtime, and poisoned all event dispatch
(quick capture and toasts went dead until reload). The handle is now removed
in `on_cleanup`, matching the layout.rs convention.

### Fixed — Undo toasts (and other post-await toasts) never rendered
`push_toast`/`push_undo_toast` resolved `ToastState` via `use_context`, which
returns `None` in code resumed after an `.await` inside
`wasm_bindgen_futures::spawn_local` (no reactive owner) — so v2.21.0's undo
toasts, and several older success/error toasts pushed from API continuations,
were silently dropped. The helpers now fall back to a thread-local global
handle set when the app creates its `ToastState`.

## [2.21.0] - 2026-06-10

### Added — Local graph on node pages; orphans lens on the global graph
- Every node page gains a collapsible **Local Graph** panel: the node and its
  direct connections (outgoing edges + backlinks, deduped) in a small radial
  map. Click a neighbor to navigate; beyond 12 connections a "+N more" hint
  links to the full graph. Loads lazily on first open.
- The global graph's legend gains an **Orphans only** toggle: show just the
  nodes with no links anywhere — a maintenance lens for finding notes that
  never got connected. (Type and tag filters already existed.)

### Changed — Accessibility pass (SPA fundamentals)
- **Modals** (quick capture, command palette, delete confirm, help) now trap
  `Tab` focus inside the dialog and return focus to the triggering element on
  close; all carry `role="dialog"`/`"alertdialog"` + `aria-modal`. The delete
  confirmation autofocuses Cancel (the safe action) and closes on `Escape`.
- **Route changes** update `document.title` ("My Day — Ember Trove", …) and
  move focus to the main region so screen readers announce navigation.
- **Toasts** are a `role="status"` polite live region — save/delete/undo
  outcomes are announced.
- **Task tabs** (My Day / Inbox / Calendar) follow the ARIA tabs pattern:
  roving tabindex and left/right arrow keys switch tabs.
- **Priority dots** carry `title`/`aria-label` ("High priority") instead of
  being color-only.

### Added — Command palette actions
The Cmd-K palette now runs commands, not just node search: navigation
("Go to My Day / Inbox / Calendar / Dashboard / Graph / Notes / All Nodes /
Tags / Templates"), "New task (quick capture)", "New node…", "Toggle dark
mode", and "Help & shortcuts" — each matched against synonyms ("theme" finds
dark mode) and showing its global shortcut in the row so the palette teaches
the keyboard layer. On a node page, "Edit current node" and "Duplicate
current node" join the list. The empty-query view shows Recent plus the two
capture commands.

### Added — Keyboard inbox triage ("Process" mode)
A **Process** button on the Inbox opens a one-task-at-a-time triage card:
`t` adds to today, `s` schedules a due date, `a` attaches to a node (with the
debounced picker), `d` deletes (undoable), `j`/`k` skip/go back, `Esc` exits.
Handled tasks leave the working set; skipped ones come around again. The
working set is a snapshot, so nothing shifts mid-flow; the inbox refetches
once on exit. Shortcuts are documented in the Help modal.

### Added — Natural-language quick add
The quick-capture box (`n`) now parses date and priority tokens from the
first line: `buy milk friday p1` captures "buy milk" due next Friday at high
priority. Supported: `today`, `tomorrow`/`tmrw`, weekday names (`fri`,
`friday`, …), ISO dates (`2026-07-01`), and `p1`/`p2`/`p3` or
`!high`/`!medium`/`!low`. Chips under the box preview the interpretation live
before you submit; later lines (shared URLs, pasted text) are never scanned,
last token per category wins, and an input that is *only* tokens stays a
plain title. Parser: `common::quickadd` (unit-tested); the wire format gains
optional `due_date`/`priority` on `POST /api/inbox/quick` (older clients —
the iOS share sheet — are unaffected).

### Added — Unlinked mentions under "Linked Here"
The backlinks panel on a node page now lists **Mentions**: nodes whose text
contains this node's title without linking to it (full-text matches, minus
existing backlinks). Each row has a one-click **Link** action that rewrites
the first plain-text occurrence in the mentioning node into a wikilink —
prose casing is preserved via the alias form (`[[Title|prose text]]`), word
boundaries are respected, and text already inside `[[...]]` is never touched
(`common::markdown::link_first_mention`, unit-tested). The rewrite goes
through the normal node update path, so it versions, syncs wikilinks (the
mention immediately becomes a backlink), and respects edit permissions.

### Changed — Loading & theme polish
- Search results and the Templates gallery now show content-shaped skeletons
  while loading instead of bare "Loading…" text.
- With no stored theme preference, the app follows the OS
  (`prefers-color-scheme`) instead of defaulting to light — first paint (the
  static loading screen already honored the media query) and the app now agree.

### Added — Undo for task & note deletion (soft delete)
Tasks and notes previously hard-deleted instantly — including via the My Day
`d` shortcut — with no confirmation and no way back, while nodes/tags got
confirm modals. Deletion now follows the undo-toast pattern (instant action,
recoverable) instead of interrupting with dialogs:

- **API**: `DELETE` on tasks/notes tombstones the row (`deleted_at`,
  migration 030) instead of erasing it; new `POST /tasks/:id/restore` and
  `POST /notes/:id/restore` endpoints un-delete (authorization mirrors
  delete). Every live query — lists, feeds, dashboards, counts, calendar,
  backups — filters tombstones out. Tombstones older than 30 days are purged
  at API startup and daily thereafter.
- **UI**: every task/note delete (My Day rows + `d` key, Inbox cards, the
  node task panel, the notes feed) shows a "Task/Note deleted — Undo" toast
  for 8 s; Undo restores the item in place. "Clear all completed" gets a
  bulk undo ("Deleted N completed tasks — Undo"). The notes feed's inline
  are-you-sure confirmation is gone — delete is instant and recoverable.
  Node deletion keeps its specific confirm modal (nodes cascade to their
  tasks/notes/attachments, so a dialog is still warranted there).

### Added — Editor autosave & unsaved-work protection
The node editor could silently lose work: no autosave, no dirty tracking, and the
global `Escape` handler (or any sidebar click / tab close) discarded everything
since the last manual Save. Now:

- **Edit mode autosaves**: changes PATCH automatically 2 s after typing pauses
  (debounced; in-flight saves coalesce, with a recheck after each round-trip).
  Navigating away flushes any still-unsaved edits as the editor unmounts, and
  closing/refreshing the tab while dirty triggers the browser's native
  unsaved-changes prompt. Failed autosaves keep the edits locally and retry on
  the next change instead of hammering the API.
- **Create mode keeps a local draft**: `/nodes/new` content (title, body, type,
  status) persists to `localStorage` as you type, is restored on the next visit,
  and is cleared on successful create. A pristine scaffold is never persisted.
- **Save-state indicator** in the editor header ("Unsaved changes… / Saving… /
  Saved / Draft kept locally / Couldn't save — edits kept here"), `aria-live`
  so screen readers hear save outcomes. The manual Save button still works and
  navigates to the node view as before.

### Fixed — Mutations no longer fail silently (optimistic-rollback sweep)
A sweep of every `let _ = crate::api::…` fire-and-forget mutation in the UI
(18 sites). Previously a failed PATCH/DELETE after an optimistic update left
the screen showing success while the server kept the old state — no toast, no
rollback. Now every mutation surfaces an error toast on failure; optimistic
flips revert (task done-checkbox in My Day/Inbox/node task panel, My Day
add/remove, inline title/priority edits); task reordering refetches to restore
the server's order; "Clear all completed" reports how many deletes failed; and
note, edge, tag-detach, and node-link removals report errors. List refetches
now run only on success, so a dead network no longer triggers refetch storms.
The four `set_editor_pref` height-preference writes stay deliberately
fire-and-forget (cosmetic) and are annotated as such.

### Fixed — Failed node load can no longer be saved back as an empty node
In edit mode, if the initial `fetch_node` failed, the editor showed empty fields
with Save enabled — clicking it would overwrite the real node with an empty body.
A load failure now shows an error banner and keeps Save (and autosave) disabled.

### Changed — Version snapshots dedupe; "Edited" activity coalesces
With autosave PATCHing every few seconds, two server-side behaviors needed tuning
(both also improve manual saves):

- `PUT /nodes/:id` skips the `node_versions` snapshot when the body is unchanged
  from the latest stored version (title/status-only saves previously inserted
  pure duplicates). Snapshots are now awaited inline rather than spawned, so
  rapid saves can't record versions out of order.
- Consecutive `Edited` activity entries by the same user on the same node within
  15 minutes coalesce into one, so the dashboard recap shows one line per editing
  session instead of one per autosave.

## [2.20.4] - 2026-06-06

### Documentation — Rewrite local-dev docs for the Cognito reality (remove stale Keycloak)
Auth moved from Keycloak to Cognito long ago (`feat(auth): replace Keycloak with Amazon
Cognito`), but the README's "Local Development" walkthrough still described a Keycloak
setup that no longer exists in the compose — so following it failed. Fully rewrote it
(`README.md` → "Running Locally"): an **Option A — Full Docker stack** flow (verified:
`cp .env.local.example`, fill secrets, `--env-file deploy/.env.local up --build`,
`localhost:8003`) and an **Option B — native** flow (cargo + `trunk serve`, which proxies
`/api`), plus a **"bring your own Cognito"** section so a fresh cloner can stand up their
own user pool + app client + callback. Also: corrected the `COOKIE_KEY` guidance (the
all-zeros value is rejected, not "safe for local dev"), dropped dead env vars from the
config reference (`OIDC_EXTERNAL_URL`, `KEYCLOAK_ADMIN_*`), fixed the Key Features / Tech
Stack auth rows, added the `/api/auth/change-password` endpoint, and updated
`CONTRIBUTING.md`'s local-stack snippet. Known follow-up: local login still requires a
Cognito pool (no bundled local IdP) — documented as such.

### Tooling — Dependency bump
`taiki-e/install-action` 2.81.5 → 2.81.6 (Dependabot, github-actions group).

### Tooling — Local Docker stack: require a real COOKIE_KEY (was broken out of the box)
The local `deploy/docker-compose.yml` hardcoded an all-zeros `COOKIE_KEY`, which
the API correctly rejects at startup ("trivially weak") — so the api container
crash-looped and the local stack never came up. `COOKIE_KEY` is now required from
`deploy/.env.local` (`${COOKIE_KEY:?…}`), documented in `.env.local.example` with
`openssl rand -hex 64`. Verified the full stack (postgres + MinIO + api + ui/nginx)
boots and serves at `http://localhost:8003`.

### Tooling — Stop the recurring red `chore(deps)` CI from the rand 0.10 bump
Dependabot opened a weekly `rand` 0.9 → 0.10 PR whose CI failed every time:
rand 0.10 has a breaking `RngCore`/`fill_bytes` API change, and — more
fundamentally — `governor 0.10` (via `tower_governor 0.8`) still pins `rand ^0.9`,
so adopting 0.10 would force two `rand` versions into the tree in the CSPRNG path
that mints PKCE verifiers and OAuth state. Added a dependabot `ignore` for
`rand` `0.10.x` (with a dated rationale) so the bump is deferred until the
ecosystem supports a single-version migration. Closed the stale PR.

## [2.20.3] - 2026-06-05

### Changed — Loosen auth rate limits for active development
The strict `auth` nginx zone (login/callback/refresh/logout) was 10 r/m, burst 5.
During iterative login testing that throttled quickly, and — worse — `/api/auth/me`
(the session check hit on *every* app load) shared that budget: once it 429'd, the
SPA's AuthGate treated it as logged-out and looped login↔callback, re-saturating
the limiter. Two changes in `deploy/nginx.prod.conf`: (1) `/api/auth/me` now has
its own generous zone (120 r/m) via an exact-match `location =` so a session check
never trips the brute-force limiter; (2) the `auth` zone is loosened to 30 r/m,
burst 10. Deliberately relaxed for the active-development phase — revisit and
tighten later. Validated with `nginx -t`.

### Security/Tooling — Remove committed test private key; add a pre-commit secret scan
The 2.20.2 JWT regression test embedded a generated RSA **private** key (used only
to sign a test token). It was a throwaway with no production value — it never
protected real data and nothing needs rotation — but committing a `BEGIN … PRIVATE
KEY` block is wrong and tripped secret scanning. The test now uses only the
**public** key and drives the verification path with a bogus-signature token (still
reproduces the original panic without a crypto backend). Added a zero-dependency
secret scan to `scripts/hooks/pre-commit` that blocks staged private-key/AWS-key
material, and a normative "never commit private keys, even in tests" rule to
`.claude/POLICY.md` §1.

## [2.20.2] - 2026-06-05

### Fixed — Login still broken: JWT validation panicked → 502 on every authenticated request
A second 2.20.0 regression, exposed once the 2.20.1 callback fix let the flow
reach the API: every authenticated request (`/api/auth/me`, etc.) returned
**502** because the worker **panicked** validating the session JWT. Root cause:
the `jsonwebtoken` 9 → 10 bump. v10 ships **no built-in crypto backend** (v9
bundled `ring`); a backend feature must be enabled explicitly or the first RS256
verification panics — *"Could not automatically determine the process-level
CryptoProvider from jsonwebtoken crate features."* Our manifest enabled neither,
so login could never complete. Enabled the **`aws_lc_rs`** backend (the provider
rustls/the AWS SDK already use, so the tree stays single-crypto). Added an RS256
sign+verify regression test in `auth::oidc` — the existing middleware tests run
with `oidc = None` and never exercised the verify path, which is why CI stayed
green while prod crashed.
- **Security:** chose `aws_lc_rs` over `rust_crypto` deliberately — `rust_crypto`
  would pull the pure-Rust `rsa` crate (RUSTSEC-2023-0071, Marvin timing). `cargo
  audit` remains clean and no `rsa` crate enters the tree.

## [2.20.1] - 2026-06-05

### Fixed — Login left users on a blank "Redirecting…" page (CSP vs. inline script)
After login, Cognito redirects the browser to `/api/auth/callback`, which set the
session cookie and then bounced into the SPA via an **inline** `<script>
window.location.replace(…)</script>`. The 2.20.0 deploy added a strict
Content-Security-Policy (`deploy/nginx.prod.conf`) whose `script-src` uses a
per-request nonce + `'strict-dynamic'` with no `'unsafe-inline'`. The nonce is
stamped onto `<script>` tags by an nginx `sub_filter` that runs **only** in the
frontend `location /` block — not `location ~ ^/api/auth/` — so the callback's
inline redirect script carried no nonce and CSP blocked it. The redirect never
fired and the user was stranded on a blank page. The callback now issues a real
**HTTP 303 redirect** (`axum::response::Redirect`) instead of an inline script,
so it needs no nonce and the strict CSP stays fully intact (no `'unsafe-inline'`
re-introduced). Session/refresh/access cookies are unchanged.

## [2.20.0] - 2026-06-05

### Tooling — CI hardening (coverage floor + cargo-deny)
- The coverage job is now a **hard gate**: `cargo llvm-cov … --fail-under-lines 17`
  (line-coverage baseline ~18.7% on 2026-06-05). The floor is set below the baseline
  so it never blocks the current suite but does catch a regression; raise it as the
  suite grows.
- Added **`cargo-deny`** (`deny.toml` + a new CI job) for the supply-chain checks
  `cargo audit` does *not* perform: **licenses + bans + sources**. RUSTSEC advisories
  remain solely with `cargo audit` (`.cargo/audit.toml` stays the single source of
  truth), so the two gates don't overlap — the reason cargo-deny had been deferred.
  Workspace crates are marked `publish = false` (they're a self-hosted app, never
  published) and skipped via `[licenses].private`; three permissive transitive
  licenses (`BSL-1.0`, `CDLA-Permissive-2.0`, `bzip2-1.0.6`) are allow-listed with
  provenance comments.

### Added — Notes feed "Load more" paging
The Notes feed previously requested a single `per_page=1000` page (a hard
truncation past 1000 notes). It now pages: each fetch pulls `FEED_PAGE_SIZE`
(50) rows and a **Load more** button appends the next page until the feed is
exhausted. The server already supported `page`/`per_page` with `LIMIT/OFFSET`;
this is a UI change. A version-guarded fresh-load effect (the project's debounce
pattern) resets to page 1 and replaces the list when any filter/sort changes, so
a stale in-flight fetch can't clobber a newer one; "more available" is inferred
from a full page coming back. Removes the standing `notes.rs` TODO.

### Added — Webhook delivery is now wired (registered webhooks actually fire)
The `webhook_dispatch::dispatch` delivery path existed (tenant-scoped,
SSRF-hardened, HMAC-signed) but had **no callers**, so registered webhooks
never fired. It is now invoked from the node and task CRUD handlers:
`node.created` / `node.updated` / `node.deleted` (`routes/nodes.rs`) and
`task.created` / `task.updated` / `task.deleted` (`routes/tasks.rs`). Delivery
is scoped to the *resource owner's* own active webhooks (a node/task event only
fans out to the owner's endpoints — never cross-tenant). Event names are now
canonical `pub const`s + an `available_events()` allowlist in `common::webhook`
(used by `default_events`), so handlers and clients can't drift on spelling.
`task.*` joins `node.*` as a subscribable event; `default_events()` now
subscribes to all six. The crate-wide dead-code lint is satisfied without the
prior module-scoped `allow` (dispatch has real callers now).

> Behaviour note: deployments with webhooks that were registered while delivery
> was dormant will start receiving POSTs after this upgrade — that is the
> intended fix, but call it out in release notes.

### Tooling
- Dependency major bumps (resolving the remaining open Dependabot PRs):
  `reqwest` 0.12 → 0.13 (added the now-feature-gated `form` feature for the OIDC
  token/revocation calls; 0.13 also defaults `default-tls` to the modern rustls
  stack, consistent with our AWS-SDK TLS posture), `axum-extra` 0.10 → 0.12,
  `rand` 0.8 → 0.9 (`thread_rng()` → `rng()`), and `ammonia` 3 → 4 (markdown
  sanitizer; API-compatible).
- **Unblocked the deferred `sha2`/`hmac` bump.** `sha2` 0.10 → 0.11 and `hmac`
  0.12 → 0.13 are now bumped *together*, so both ride the same `digest` 0.11 and
  `Hmac<Sha256>` again satisfies `hmac::Mac` (the earlier single-crate bump broke
  because `hmac` 0.12 was still on `digest` 0.10 — see prior `[Unreleased]` note).
  `new_from_slice` moved to the `KeyInit` trait, now imported in
  `webhook_dispatch.rs`. The webhook HMAC-signing and PKCE S256 paths are
  unchanged in behaviour.

### Removed
- Deleted the orphaned `ui/src/components/modals/link_picker.rs` "Phase 4" stub
  (`#![allow(dead_code)]`, zero call sites, UI text still read "Link picker coming
  in Phase 4"). Node-to-node linking has shipped via the graph view's inline edge
  creation (`POST /edges`) since Phase 4, making the modal dead. Also removed two
  orphaned task-sort helpers in `ui/src/components/task_common.rs`
  (`sort_tasks_full` + its sole consumer `priority_weight`, superseded by
  `sort_tasks_by_order`) and the never-mounted `LegendShape` graph-legend
  component (the edge legend `LegendEdge` remains in use).

### Changed
- Dropped the crate-wide `#![allow(dead_code)]` (with its stale "Phase 1 skeleton"
  rationale) from `api/src/main.rs` and `ui/src/main.rs`, restoring real dead-code
  lint coverage across both binaries. Genuinely-retained dead code is now scoped
  with localized `#[allow(dead_code)]` + justification instead of a blanket
  relaxation: the sqlx-deser-only `SummaryRow.rn` / `SearchRow.updated_at` fields,
  the deliberate `IconButtonVariant::Accent` palette variant, and the
  not-yet-wired webhook delivery module (`api/src/webhook_dispatch.rs`).

### Tooling
- Bumped `actions/cache` from v4 to v5.0.5 (SHA-pinned, `# v5.0.5`) across all CI jobs
  to move off the deprecated Node.js 20 runtime (GitHub forces Node 20 actions onto
  Node 24; v5 targets Node 24 natively). Clears the CI deprecation annotation.
- Dependency bumps (consolidating Dependabot #5, #6, #8, #9 into one resolved lockfile):
  `jsonwebtoken` 9 → 10 (OIDC JWT verification; our `Validation` config is explicit —
  RS256-pinned, audience + issuer pinned, `exp` enforced — so the major bump is
  behaviour-preserving), `zip` 3 → 8 (backup/export), `gloo-net` 0.6 → 0.7 (UI HTTP),
  `leptos` 0.8.16 → 0.8.19, plus the weekly minor/patch group (`tokio`, `uuid`,
  `wasm-bindgen`, `web-sys`, `tower-http`, `utoipa`, … ). `sha2` 0.11 (Dependabot #7)
  is **deferred**: it pulls `digest` 0.11 while `hmac` is still on `digest` 0.10, so
  `HmacCore<Sha256>` stops satisfying `hmac::Mac` and the build breaks — revisit once the
  RustCrypto `digest` 0.11 ecosystem (incl. `hmac`) is released.

### Documentation
- Corrected `CLAUDE.md`'s stale environment note: `gh` is now installed (Homebrew) and
  authenticated, and is the supported way to push from tool shells (the sandbox keychain
  does not unlock non-interactively).

## [2.19.3] - 2026-06-05

### Tooling
- Enforced the zero-panic policy as lints instead of leaving it to review:
  `clippy::unwrap_used`, `expect_used`, and `panic` are denied in
  `[workspace.lints.clippy]` (each crate opts in with `[lints] workspace = true`),
  with test code exempted via `clippy.toml` (`allow-*-in-tests`). The clippy gate
  now fails on a stray panic path; previously the rule was documented but unchecked
  (`-D warnings` does not enable the restriction lints by default).
- Made `scripts/verify.sh` pass `--workspace --exclude ui` explicitly (matching CI
  and the git hooks) rather than relying on `default-members`.
- Adopted default `rustfmt` (edition 2024) as an enforced standard: one-time
  workspace reformat, plus `cargo fmt --all --check` in the pre-commit hook, CI
  (`fmt` job), and `scripts/verify.sh`. CI previously never checked formatting.
- Added version-controlled git hooks (`scripts/hooks/`, installed via
  `make hooks-install`): pre-commit runs fmt + clippy; pre-push runs the test
  suite + the wasm32 UI lint.
- Added a `Makefile` with `hooks-install`, `fmt`, `lint`, `test`, `coverage`,
  and `verify` targets wrapping the canonical commands.
- Added a CI `coverage` job (`cargo llvm-cov` over api + common, report-only).
- Pinned all third-party GitHub Actions to commit SHAs and added Dependabot
  (`cargo` + `github-actions`, weekly, targeting `develop`).
- Declared `rustfmt` in `rust-toolchain.toml` components (required by the CI fmt job).

### Changed
- Migrated all `ui/` required-context lookups from `use_context::<T>().expect(..)`
  to the idiomatic `expect_context::<T>()` (behaviour-identical; satisfies the new
  `expect_used` lint, which treats a missing provider as a wiring invariant rather
  than a policed panic). Replaced one infallible `and_hms_opt(0,0,0).unwrap()` in
  `project_dashboard.rs` with `and_time(NaiveTime::MIN)`.

### Documentation
- Documented the `expect_context` carve-out and the lint enforcement in
  `.claude/POLICY.md` §3, `.claude/rules/leptos.md`, and `CLAUDE.md`.
- Added a `.claude/` knowledge tree (`POLICY.md`, `ERRORS.md`, `ROADMAP.md`,
  `rules/`, `patterns/`) that the previously-dangling `CLAUDE.md` references now
  resolve to, and slimmed `CLAUDE.md` to a lean always-loaded core.
- Documented the development workflow/standards in `README.md` and aligned
  `CONTRIBUTING.md` with the enforced hooks and formatting.

### Fixed
- `ui/src/components/node_list.rs`: replaced two sort closures with `sort_by_key`
  (clippy `unnecessary_sort_by`, surfaced when rustfmt collapsed the block bodies).

## [2.19.2] - 2026-05-31

### Security — Removed `script-src 'unsafe-inline'` from the CSP (last review finding)
The edge CSP's `script-src` no longer carries `'unsafe-inline'` — it uses a
per-request nonce plus `'strict-dynamic'`. The reverse proxy injects the
request's `$request_id` into every `<script>` tag (`sub_filter`) and emits the
matching `nonce-…` in the header, so the inline service-worker registration,
the `WebAssembly.instantiateStreaming` shim, and Trunk's module bootstrap run
without `'unsafe-inline'`; `'strict-dynamic'` lets the nonced bootstrap load
the per-build, content-hashed WASM-glue JS it imports (no fragile per-build
hash pinning). `'wasm-unsafe-eval'` and `'unsafe-eval'` remain (required by
wasm-bindgen's glue), and `style-src` keeps `'unsafe-inline'` for the
loading-screen `<style>` and Tailwind. Injected inline scripts (e.g. via an
ammonia-sanitizer bypass) can no longer execute. This closes the final
outstanding item from the security reviews/audit (sprints 7–9).

## [2.19.1] - 2026-05-31

Security sprint 9 — hardening for the blind spots flagged by the deep audit's
completeness critic (all Low). The same pass confirmed activity-log read
scoping, backup/restore authorization, rate-limiting coverage, and a full
sqlx-parameterization sweep are **clean** (no findings).

### Security — Cognito admin client no longer leaks provider internals
Every `CognitoAdminClient` operation wrapped the raw AWS/Cognito error string
into the client-facing response, leaking the User Pool ID and internal
exception types (notably `UsernameExistsException`, which re-opened a
user-enumeration oracle via the invite endpoint). Errors now map to a generic
message with the detail logged server-side. The `find_user_by_email`
`ListUsers` filter also escapes `\` and `"` (defense-in-depth, independent of
the upstream `garde(email)` validation).

### Security — Backup restore is bounded against decompression bombs
The admin-only restore now caps per-entry (512 MiB) and cumulative (2 GiB)
extracted size, and rejects attachment archive paths containing `..` before
they are used as S3 keys.

## [2.19.0] - 2026-05-31

Security sprint 8 — follow-ups from a deep, adversarially-verified security
audit, plus the auth-flow items deferred from v2.18.0. (Still deferred: the
CSP `'unsafe-inline'`/`'unsafe-eval'` removal, which needs a nonce/hash on the
Trunk bootstrap and browser verification.)

### Security — Graph & edge endpoints are now tenant-scoped
The graph surface was the last endpoint family trusting client-side filtering:
- `PUT /graph/positions` (batch) had **no ownership check** — any authenticated
  user could overwrite the layout coordinates of *any* node, and the array was
  unbounded. The write is now owner-scoped (rows for nodes the caller doesn't
  own are dropped) and capped at 2000 entries.
- `GET /graph/positions` and `GET /edges` returned **every** node position /
  edge in the system (leaking other owners' node UUIDs). Both are now scoped to
  the caller's own nodes (admins still see all).

### Security — Node ownership can no longer be hijacked
A user granted `Owner` on a shared node could revoke or downgrade the canonical
creator's permission row, locking them out (`require_role` consults only the
permissions table). The creator's row (`nodes.owner_id`) is now immutable except
by an admin.

### Security — Authentication hardening
- The JWT **issuer** (`iss`) is now validated (`set_issuer`) in addition to the
  existing RS256 / audience / expiry checks, and an **access token presented in
  place of an ID token** on the session path is rejected (`token_use`).
- The OAuth **`state`** is now bound to the initiating browser via a short-lived,
  encrypted `SameSite=Lax` cookie that the callback must match — closing a
  login-CSRF / session-fixation gap.

### Security — Webhook SSRF & cross-tenant fan-out
- Webhook URLs are now DNS-resolved at registration and rejected if any resolved
  IP is private/link-local/IMDS; the dispatcher no longer follows redirects.
- Webhook delivery is filtered to the resource owner's own webhooks.

### Security — Hardening & cleanup
- Share-invite email HTML body now escapes user-controlled values (node title,
  inviter) to prevent HTML/phishing injection.
- `/api/auth/refresh` and change-password return generic error messages
  (upstream Cognito detail is logged, not reflected).
- Attachment upload now uses a content-type **allowlist** (was a bypassable
  blocklist); downloads already send `nosniff`.
- `CreateEdgeRequest.label` and search-preset fields are length-validated.
- `create_webhook` masks the secret in its response (consistent with list/update).
- `COOKIE_SECURE` now defaults to `true` (the dev compose opts out for http).
- Markdown `style` attributes are filtered to a safe CSS property allowlist
  (colour/emphasis kept; `position`/`z-index`/`url()` stripped) — removing the
  clickjacking-overlay vector while preserving inline colours.
- Removed the dead Keycloak realm seed file (contained hardcoded example
  passwords) and theme; the project is Cognito-only.

### Fixed
- Replaced three `.expect()` calls on the SES invite path with graceful skips
  (no-panic guarantee).

## [2.18.0] - 2026-05-31

Security sprint 7 — authorization hardening, from a comprehensive review
prompted by the growing personal-data surface. Fixes the low-deploy-risk
broken-access-control issues; login-flow, CSP, and rendering items
(JWT issuer validation, OAuth `state` CSRF binding, webhook SSRF, CSP
`unsafe-inline`, ammonia `style` CSS) are tracked as follow-ups.

### Security — Search results are now scoped to the caller
The global search endpoint extracted no auth claims and the query layer
had no owner predicate, so any authenticated user could read **every
other user's** node titles, note-body snippets, and task titles via
`GET /api/search`. `SearchRepo::search` now takes the caller's subject
and scopes the `valid_nodes` CTE / node query by `owner_id`; admins pass
`None` to search across all owners. (Was a system-wide read breach of the
most sensitive content; required no special access.)

### Security — Node-link authorization
- `GET /nodes/:id/links` now requires `require_viewer` (was an
  unauthenticated read — any user could enumerate any node's links).
- Node-link `update`/`delete` are now scoped by `node_id` as well as
  `link_id`, so a user with editor rights on one node can no longer
  mutate a link belonging to another node (IDOR).

### Security — Template reads scoped to the owner
`GET /templates` and `GET /templates/:id` returned any user's templates
(bodies are user-authored). Both are now owner-scoped (admins see all),
matching the existing write-path checks.

### Security — Notes feed is bounded + LIKE-safe
`GET /notes/feed` had no `LIMIT` (a full-table scan; the admin path
serialized every owner's notes, and `q=%` made it trivial). It is now
bounded by a server-clamped page size, and `%`/`_`/`\` in the text
filter are escaped so they match literally instead of as wildcards.

### Fixed — Webhook secret masking no longer panics on multibyte secrets
`mask_secret` byte-sliced `&s[..4]`, panicking when the 4th byte fell
mid-UTF-8. Truncation is now char-safe.

### Security — Attachment downloads send `X-Content-Type-Options: nosniff`
Defense-in-depth alongside the existing `Content-Disposition: attachment`
so a stored file can't be MIME-sniffed into an executable type.

## [2.17.1] - 2026-05-30

### Fixed — `require_role` preserves the structured error variant
`require_role` wrapped `PermissionRepo::find` in
`.map_err(|e| ApiError::Internal(e.to_string()))`, flattening every repo
error — including the structured `NotFound` / `Forbidden` variants — into
a generic `500 Internal`. The `?` operator already converts
`EmberTroveError` to `ApiError` via the `From` impl in `error.rs`, which
preserves the variant. Dropped the redundant `map_err` so permission
failures surface the correct status. No behaviour change on the success
path; internal error fidelity only.

## [2.17.0] - 2026-05-30

### Changed — Resizable, per-task-persisted task editing
Task title inline-edit moved from a single-line `<input>` to the shared
`ResizableEditor` (drag-resizable textarea) across My Day / Kanban
(`KanbanTaskRow`), the node `TaskPanel`, and the Inbox — save on
Ctrl/Cmd+Enter, cancel on Escape. The dragged height is persisted
per-task server-side via the `editor_prefs` table and re-applied on next
open through a `TaskEditorHeights` context map provided by each list view.
Long task titles can now be edited comfortably without a cramped field.

## [2.16.0] - 2026-05-30

### Added — Shared editor components + server-side editor preferences
- **`NodePicker`** — a debounced type-ahead node selector (extracted from
  the task form) replaces the parent-node `<select>` in the Notes compose
  box and is now shared by both the note and task forms.
- **`ResizableEditor`** — a shared resize-y textarea used by the feed
  compose box and node note create/edit, reporting its height on mouseup.
- **`editor_prefs` table** (migration `029_editor_prefs.sql`) +
  `EditorPrefRepo` + `GET`/`PUT /editor-prefs` persist per-item editor
  heights server-side. Note editor heights are applied and saved.

### Fixed — Note focus scroll lands on long node bodies
Extended the `focus_note` retry schedule (added 3000 ms / 5000 ms steps)
so the deep-link scroll still reaches a note after a long node body
finishes rendering.

## [2.15.1] - 2026-05-30

### Changed — Markdown rendering in task titles
Task titles now render inline Markdown (bold, italic, strikethrough,
inline code, links) wherever they are displayed — task row, task panel,
Inbox, and calendar — via a new `render_markdown_inline` helper. Block
syntax is flattened to a single line so truncated rows keep their layout.
Notes were already block-rendered everywhere.

## [2.15.0] - 2026-05-30

### Added — Note click-through focus and delete
Clicking a node-attached note in the feed now deep-links to
`/nodes/:id?note=<id>`; the NotePanel auto-expands and scrolls to / flashes
the target note (cards carry a `data-note-id`), mirroring task
click-through. Notes can be deleted from the feed with an inline
confirm via owner-checked `NoteRepo::delete` + `DELETE /notes/:id`.

## [2.14.0] - 2026-05-30

### Added — Notes feed filter & sort toolbar
The Notes feed gains a toolbar: sort (newest / oldest / recently updated),
node filter (All / Uncategorized / a specific node), a date range, a
debounced text search, and Reset. Server-side, `feed_for_owner` and
`feed_all` collapse into a single `feed(owner, NoteFeedFilter)` using
guarded SQL (`$n IS NULL OR …`) and an enum-driven `ORDER BY`.

## [2.13.0] - 2026-05-30

### Added — Standalone (inbox) notes
Notes can now be posted without a parent node, like inbox tasks.
`node_notes.node_id` is nullable (migration `028_note_node_id_nullable`);
`Note.node_id` / `FeedNote.node_title` became `Option`; the feed query
switched `JOIN` → `LEFT JOIN`; `POST /notes` accepts a `node_id` in the
body or none at all. The Notes view gains a compose box, and node-less
notes render an "Inbox" pill.

## [2.12.1] - 2026-05-30

### Security — Dropped the legacy AWS-SDK rustls 0.21 chain
Set `default-features = false` on `aws-sdk-{s3,cognitoidentityprovider,sesv2}`
and dropped their legacy `rustls` feature (which pulled
`aws-smithy-runtime/tls-rustls` → hyper-rustls 0.24 / rustls 0.21 /
rustls-webpki 0.101.7), keeping the modern `default-https-client`
(rustls 0.23 + aws-lc-rs, already in tree via reqwest). Removed the
RUSTSEC-2026-0049 / 0098 / 0099 / 0104 ignores — the affected package is
gone and `cargo audit` exits 0 (548 deps, down from 556). Verified with a
live S3 TLS round-trip (fake credentials → parsed `403 InvalidAccessKeyId`
= a real handshake on the aws-lc-rs connector).

## [2.12.0] - 2026-05-29

### Added — Per-request tracing & metrics
`tower-http`'s `TraceLayer` emits a per-request INFO span
(method / uri / request-id / latency) and a `RequestMetrics` set of atomic
counters bucketed by status class, surfaced in the admin `/api/metrics`
endpoint under a new `requests` field. No new dependencies.

### Changed — PKCE verifiers moved to Postgres
PKCE verifiers moved from an in-memory `Arc<Mutex<HashMap>>` to Postgres
(migration `027_pkce_verifiers.sql`, new `PkceRepo`, `AppState.pkce`).
In-flight logins now survive an API restart or redeploy, which previously
produced `invalid_code_verifier` at the callback. `take` consumes-once
(`DELETE … RETURNING`) and a sweeper clears expired rows.

### Security — UI container runs as non-root
The UI image is now `nginxinc/nginx-unprivileged:alpine`, listening on
8080; the proxy, compose, and k8s port references were updated to match,
and `Permissions-Policy` was added to the UI image's own nginx config.
Closes the deferred Docker-hardening gap (S3-4).

### Changed — Consolidated cargo-audit configuration
The two divergent cargo-audit ignore lists collapse into a single
`.cargo/audit.toml` (one source of truth, dated rationale); CI runs a bare
`cargo audit`.

## [2.11.2] - 2026-05-29

### Changed — Shared `IconButton` component for inline actions
Inline-edit Save/Cancel controls had drifted across panels: the Kanban
task row and Inbox used amber text-label buttons, while other panels used
hand-rolled icon-only buttons with copy-pasted Tailwind hover classes.
Extracted a single `IconButton` component (`ui/src/components/icon_button.rs`)
with tooltip, accessible label, hover-color variants
(Neutral / Save / Danger / Accent), an optional disabled signal, and a
`stop_propagation` flag for buttons inside clickable rows. Converted the
text-label Save/Cancel in `task_row` (Kanban) and `inbox_view` to icons,
and deduplicated the existing icon-only inline buttons in `links_panel`,
`note_panel`, `tag_manager`, `task_panel`, and `templates_view` onto the
shared component. Modal-footer and full-form CTAs intentionally keep their
text labels. No API or behaviour changes.

## [2.11.1] - 2026-05-29

### Changed — Pinned Rust toolchain bumped 1.92 → 1.96
The pinned toolchain in `rust-toolchain.toml` lagged the locally-installed
and CI/Docker stable (all 1.96), which produced recurring `E0514`
"incompatible version of rustc" conflicts in the shared `target/` dir
whenever a non-rustup cargo touched the build. Bumped the pin to `1.96`
to align every build surface on one compiler. Dropped the now-false
"pinned to rustc 1.92" rationale on the CI `sqlx-cli` install (kept the
`--version 0.8.6` pin). No application behaviour changes.

### Fixed — Two new clippy 1.96 lints
- `unnecessary_sort_by` in `node_list.rs` — node "modified" sorts now use
  `sort_by_key` (`std::cmp::Reverse` for descending).
- `manual_checked_ops` in `project_dashboard.rs` — the project completion
  percentage uses `checked_div` + `map_or` instead of a manual `if > 0` guard.

## [2.11.0] - 2026-05-28

### Added — Harmonized add-task forms (shared `NewTaskForm`)
The in-node add-task UI and the Inbox add-task UI had drifted apart —
different controls, different layout, different validation feedback.
Extracted the in-node form into a reusable `NewTaskForm` component
(icon `+` button, priority / due / recurrence chips, inline
validation error) and wired both `TaskPanel` and Inbox to it so the
two entry points are visually and behaviourally identical. Inbox
additionally gains an **optional node picker** so a captured task can
be linked to a node at creation time.

### Fixed — My Day tasks now stick until removed or completed
A task added to My Day (its `focus_date` set via the lightbulb)
silently dropped out of the **Today** zone at midnight: the read
filter matched `focus_date == today`, but the lightbulb writes a
literal date, so the next day the task no longer matched. Carry-forward
tasks (a past-but-open `focus_date`) must stay in Today until the user
manually removes them (clears `focus_date`) or completes them.

The Today-zone read boundary is now `focus_date <= today` and the
Backlog boundary is `focus_date` none-or-future, mirroring the server
`list_my_day` carry-forward predicate. The "carried from" badge now
renders in the Today zone as well, so carried items are clearly
labelled.

---

## [2.10.1] - 2026-04-28

### Fixed — Sidebar header truncated "Ember Trove" after the (?) icon landed
The new help-toggle button added in v2.10.0 plus the existing
dark-mode toggle plus an inline version pill all competed for the
same horizontal slot in the sidebar header.  At the default
`md:w-64` width (16rem) the title got truncated to "Ember Tro…".

Stacked the version under the title (`flex flex-col` on the inner
container instead of `flex items-baseline`).  Title now owns its own
line and the version reads as a footnote underneath, matching the
visual weight it actually deserves.  No width change to the sidebar,
so main-content viewport stays the same.

---

## [2.10.0] - 2026-04-28

### Added — In-app help (Shortcuts / Concepts / Workflow)
The Apr-2026 UX pass added a real conceptual model on top of the
schema (focus_date is binary, PARA grouping via `contains` edges,
Carryover automatic, etc).  None of that was discoverable from the
UI.  This release surfaces it.

- **`ShortcutsModal` is now `HelpModal`** — same `?` shortcut, same
  modal pattern, but tabbed: **Shortcuts** (existing keyboard
  reference, unchanged), **Concepts** (10 short definitions of the
  data model — Nodes, Tasks, Notes, focus_date vs due_date, PARA,
  Inbox, Carryover, Pinning, Tags vs Areas, Recent + Search), and
  **Workflow** (7 numbered steps for the day-to-day loop, capture
  → triage → focus → end-of-day → weekly review).
- **`(?)` icon in the sidebar header** — small `help_outline` button
  next to the dark-mode toggle.  Discoverable for users who don't
  know the `?` shortcut yet; both paths flip the same signal via the
  new `ShowHelp` context.
- **Version stamp** in the modal footer — auto-fills from
  `CARGO_PKG_VERSION` at compile time so it can never drift behind a
  release.

### Implementation notes
- `ui/src/components/modals/shortcuts.rs` deleted; replaced by
  `ui/src/components/modals/help.rs`.  Content tables are static
  (no localStorage, no API) — written deliberately as headings +
  short bullets so updates are surgical.
- `ShowHelp(RwSignal<bool>)` newtype provided at the layout root;
  `SidebarHeader` reads it as an `Option<ShowHelp>` (no crash if
  someone uses the sidebar outside the layout).  Same signal that
  the `?` keyboard handler already toggles, so mouse and keyboard
  share one source of truth.

### Discipline note (carried into the release checklist)
When a future release changes a user-visible model or workflow,
update the corresponding tab in `help.rs`.  Stale help is worse
than no help — but the static-content + version-stamp design
makes the rot visible (the footer says which version the help
matches; if Concepts mention a feature that no longer exists, it's
on the next release to fix).

---

## [2.9.0] - 2026-04-28

### Added — Dashboard PARA + pinning + activity recap (UX phase 7)
The Project Dashboard is now organised the way a BASB / PARA user
actually thinks about projects: grouped under their parent **Area**,
with the most-active and **pinned** projects floated to the top of
each group, and a *what changed in the last 48 hours* recap at the
top of the page so you don't have to drill into each project to see
what moved.  This is the seventh and final phase of the Apr-2026 UX
pass.

- **PARA grouping.**  `ProjectDashboardEntry` gains `area_id` and
  `area_title` fields, populated server-side from the `edges` table
  via a new `NodeRepo::area_for_nodes` query.  An Area "owns" a
  Project via an `edge_type = 'contains'` edge from the Area to the
  Project; oldest such edge wins when a project belongs to multiple
  Areas (`ROW_NUMBER() OVER (PARTITION BY project ORDER BY
  created_at)`).  Projects with no Area parent land in an
  **Ungrouped** bucket at the bottom of the list.
- **Pinning.**  `ProjectDashboardEntry.pinned` is now populated
  from `nodes.pinned`.  New `NodeRepo::set_pinned` + handler at
  `PUT /api/nodes/:id/pin` body `{"pinned": bool}` (placeholder
  route test from earlier finally has a real handler under it).
  Click the ★ next to a project's title to pin / unpin; pinned
  projects sort to the top of their Area, then by `last_activity_at`
  desc.  Optimistic UI with toast + rollback on failure.
- **Activity recap section.**  New
  `ActivityRepo::list_recent_for_owner` JOINs `activity_log` to
  `nodes` so the user's recent activity surfaces in one round-trip
  with parent-node titles.  New endpoint
  `GET /api/dashboard/activity?since=<rfc3339>&limit=<n>` (defaults
  48h / 50 rows).  The dashboard renders this above the project
  groups, split into "Today" and "Yesterday" sub-headings; hidden
  entirely when there's nothing to recap so empty cases don't
  generate visual noise.
- **`RecentActivityEntry`** DTO added to `common::activity`
  (`#[serde(flatten)]`'s an `ActivityEntry` plus a `node_title`).

### Implementation notes
- Dashboard fetch is now two LocalResources (projects + activity)
  driven by a single shared `dashboard_refresh` signal, so a pin
  toggle re-fetches both and the optimistic ★ state lines up with
  the re-sorted project order.
- Sort within each Area: pinned DESC then `last_activity_at` DESC.
  Pinned-vs-pinned and unpinned-vs-unpinned both honour recency, so
  pinning isn't a hard freeze.
- Stub repos (`StubNodeRepo`, `StubActivityRepo`) updated for the
  new trait methods — required by CLAUDE.md per-trait-method
  invariant.

### Tests
- `dashboard_activity_route_registered` — route registration
  regression test.
- `node_pin_route_registered` (pre-existing placeholder) — was
  vacuously passing on the OIDC=None test path; now backed by a
  real handler.
- API total: 61 (was 60); common total: 40 (unchanged).

### Out of scope (deferred / intentionally not in v2.9.0)
- Multi-Area projects: currently we surface the oldest containing
  Area only; rendering one project under multiple Areas would
  duplicate cards on the dashboard, which we judge worse than
  picking a stable parent.  If a real use case appears, expose a
  "primary area" field separately.
- Per-project sort customisation: only pinned-vs-recent for now.
- Activity recap on mobile is a single column; no pagination yet
  even though `since`/`limit` are query-tunable.

---

## [2.8.0] - 2026-04-28

### Added — Cmd-K command palette (UX phase 6)
A floating overlay over the current view that lets you jump to any
node, search nodes, or create a new one without breaking out of where
you are.  Replaces `/`'s old behaviour of navigating to the full-page
`SearchView` (still reachable by URL).

- **Hotkeys to open:**
  - `⌘K` / `Ctrl-K` — works anywhere, even mid-edit (one of the few
    shortcuts that intentionally bypasses the input-focus guard, since
    it's a system-wide affordance the user expects to always work).
  - `/` — repurposed from full-page navigation to opening the palette.
- **Sections:**
  - **Recent** (top 5 from `crate::recent::read_recent`) when query is
    blank — instant fast path, no typing.
  - **Matches** (live, 300ms-debounced) when query is non-empty.  Calls
    the existing `node_picker_search` (returns up to 8 results).  Stale
    responses dropped via the canonical version-counter pattern from
    `.claude/patterns/reactive-effect-debounce.rs`.
  - **Create node titled '<query>'** as the bottom action whenever the
    query is non-empty.  Always present even when there's an exact
    match — sometimes you want to create another node with the same
    title.
- **Keyboard model inside the palette:**
  - `↑` / `↓` move the highlight; `Enter` picks; `Esc` closes.
  - Typing resets the highlight to the first item so `Enter` always
    lands somewhere sensible.
  - Backdrop click also closes.
- **"Create node" picks** open the structured `CreateNodeModal`
  pre-filled with the typed title (new `initial_title` prop on
  `CreateNodeModal` alongside the existing `initial_body` for
  fast-capture handoff).

### Implementation notes
- New file: [`ui/src/components/modals/command_palette.rs`](ui/src/components/modals/command_palette.rs)
  with a typed `PaletteAction` enum (OpenNode / CreateNode) so the
  Enter dispatch is exhaustive — no string-keyed payload.
- The palette's open state lives in `layout.rs` as a single
  `RwSignal<bool>`; the `⌘K` listener and the `/` shortcut both flip
  it.  No global state pollution, no app-wide context.
- The two `window_event_listener` registrations in `layout.rs` are
  intentionally separate: the `/`-handler short-circuits on any
  modifier (correct for `n`, `g`, `?`), so `⌘K` needs its own
  listener that explicitly only fires on the modifier path.
- `ShortcutsModal` updated — `/` now reads "Open command palette",
  `⌘K` added as the alternate shortcut.

### Out of scope (deferred)
- Filter chips (type / tag) inside the palette — the existing
  `SearchView` still owns advanced filtering.  The palette is
  optimised for "I know roughly what I'm looking for, just get me
  there fast."
- Search-result snippets inside the palette — list shows title +
  type icon only.  `SearchView` is still the place for snippet
  preview + sort + pagination.
- Mobile gesture for opening (no on-screen keyboard equivalent of
  `⌘K`).  PWA users who installed the home-screen icon get the same
  three shortcuts the manifest declared in v2.4.0 (Quick capture, My
  Day, Inbox); the palette is desktop-first.

---

## [2.7.0] - 2026-04-28

### Added — Kanban keyboard triage (UX phase 5)
The My Day Kanban now drives from the keyboard.  Inbox-zero / triage
loops that previously needed mouse clicks per row become a single
`j j j t Space d` rhythm.  Sits cleanly on top of the v2.6.x
`KanbanTaskRow` foundation — no row layout changes, just new context
plumbing for focus + edit cursors.

**Shortcuts** (active on `/tasks/my-day`, suppressed when an input,
textarea, select, button, or contenteditable has focus):

| Key            | Action                                                       |
|----------------|--------------------------------------------------------------|
| `j` / `↓`      | Focus next task (across both zones, in display order)        |
| `k` / `↑`      | Focus previous task                                          |
| `Enter`        | Open the focused task in its parent (or `/tasks/inbox`)      |
| `Space`        | Toggle done on the focused task                              |
| `t`            | Toggle the focused task between Today and Backlog            |
| `e`            | Open inline edit on the focused task                         |
| `d`            | Delete the focused task                                      |

`s` (snooze) from the original Phase 5 spec is intentionally absent.
With `focus_date` binary (today | None) under the v2.6.0 model,
"snooze" is the same gesture as "remove from today" — already covered
by `t` from the Today zone.

### Implementation notes
- New context types in [`task_row.rs`](ui/src/components/task_row.rs):
  `FocusedTaskId(RwSignal<Option<TaskId>>)` and
  `EditingTaskId(RwSignal<Option<TaskId>>)`.  `MyDayView` provides
  both at the top of the view; `KanbanTaskRow` reads them to render a
  focus ring (inset amber `box-shadow`) and to drive its inline edit
  form.  Mouse and keyboard share one focus cursor — clicking a row
  also moves the keyboard cursor there.
- The window keydown handler lives in `MyDayView` so it auto-detaches
  when the user navigates elsewhere (Leptos drops the
  `window_event_listener` handle on view unmount).  Modifier keys
  (Ctrl / Cmd / Alt) are reserved for app-level shortcuts (e.g. the
  forthcoming Cmd-K palette) and never consumed.
- Pencil-button click and `e` shortcut now share one mechanism:
  both write to the `EditingTaskId` context signal, so opening edit
  from either path is identical.
- `j` / `k` after navigation scroll the focused row into view via
  `scrollIntoView({block: "nearest"})` — quiet, no flash.
- `ShortcutsModal` (`?`) reorganised into three groups: **Anywhere**,
  **My Day Kanban**, **Node view** — mirrors where the shortcuts are
  actually active.

### Out of scope (not regressed by this release)
- Capture-from-anywhere (`n`) and search (`/`) shortcuts unchanged —
  still listed under "Anywhere" in the help overlay.
- The Cmd-K palette (Phase 6 / v2.8.0) will repurpose `/` to open a
  floating palette over the current view; until then `/` still
  navigates to the full-page `SearchView`.

---

## [2.6.2] - 2026-04-28

### Added — Click-to-navigate + inline edit on Kanban tasks
Real-world feedback after a few hours with v2.6.0/v2.6.1: the Kanban
rows had no way to open the parent node, no way to edit a task's
title/due-date/priority/recurrence inline.  Both fixed without
sacrificing drag-to-swap-zones.

- **Row click navigates** to the task's origin:
  - Task with parent → `/nodes/{node_id}?task={task_id}`
  - Standalone (Inbox) task → `/tasks/inbox?task={task_id}`
  - The destination view (`NodeView` / `InboxView` / `TaskPanel`)
    scrolls the matching `[data-task-id="<id>"]` row into view and
    briefly flashes it amber via the new `focus-task-flash` CSS
    keyframe.  Driven by `crate::focus_task::schedule_focus_task`,
    which retries a few times to handle the LocalResource-load race.
    The `?task=` param is `replaceState`'d out so a refresh doesn't
    re-fire the highlight.
- **Pencil button** added between the zone-swap button (☀ / ×) and
  the delete button.  Opens an inline edit form with title, priority
  (low/medium/high chips), due date, and recurrence (daily / weekly /
  biweekly / monthly / yearly).  Save persists via PATCH; Esc cancels.
  No `focus_date` field — focus is binary, owned by the zone-swap
  button.
- **Action-button click handlers all `stopPropagation()`** so they
  never trigger the row-click navigation.  Drag still works because
  HTML5 dragstart fires only on mousedown + movement; click fires on
  mousedown + mouseup without movement.

### Fixed — Hover-flicker on rapid mouse-over
The row's `class=move ||` re-evaluated on every status change,
swapping class strings and occasionally leaving a transient border
artifact when the cursor swept the list quickly.  Class string is
now static; the only mutable bit (opacity for done tasks) lives in a
clean `style=move ||` attribute that Leptos diffs without surprises.

### Changed — Parent-node chip is now amber
The project name above each task title was the same colour as the
title meta and easy to miss.  Now `text-amber-700` (light) /
`text-amber-400` (dark) with semibold uppercase tracking, matching
the app's primary accent (Today-zone left border, priority dots,
focus-task flash, ☀ icons).  The icon (`rocket_launch` for project
tasks, `inbox` for standalone) gets the same amber tint.

### Behavioural clarification (no code change, captured in CHANGELOG
### so the model is unambiguous)
A task in the Today zone that you don't complete by end of day does
**not** drop into limbo.  Its `focus_date` stays at the date you
last set it.  Tomorrow, "today" advances by one day, the partition
flips it into the **Backlog** zone, and `KanbanTaskRow` adds a
"carried from Apr 28" amber badge so you can see it slipped.
`TaskRepo::list_open_for_owner` returns every open task regardless
of `focus_date`, so the task is always visible somewhere until it's
completed (status=Done) or cancelled — at which point it's done, and
correctly disappears from the backlog query.

---

## [2.6.1] - 2026-04-28

### Removed — `/plan` route and morning-ritual surface
The Kanban shipped in v2.6.0 made `/plan` redundant.  Side-by-side
review with the user:

| `/plan` section | Where it lives now | Verdict |
|---|---|---|
| Carry-over count | Kanban backlog rows show "carried from X" badge | Redundant |
| Inbox count | Kanban backlog includes Inbox-chipped rows | Redundant |
| Due today | Kanban sorts due-first; deadlines float to top | Redundant |
| Yesterday recap | Nowhere | User opted not to keep it |
| "Start my day" CTA + `et.plan.last_planned_at` stamp | Drove the banner on `/tasks/my-day` | Banner removed too |

Net deletion:

- `ui/src/components/plan_view.rs` (entire file, plus its `pub mod`
  in `components/mod.rs`).
- `<Route path=path!("/plan") view=PlanView />` and the import in
  `layout.rs`.
- "Plan" sidebar link in `sidebar.rs`.
- "Plan your day — review yesterday and inbox" banner block in
  `my_day_view.rs` (and its `planned_today()` import).
- `LAST_PLANNED_AT_KEY` localStorage key — no code reads or writes
  it anymore; existing stored values become inert and harmless.

The Kanban's per-zone empty states (introduced in v2.6.0 — "Nothing
on today's list — drag or tap ☀ on a backlog task below" /
"Your backlog is empty.") already replaced what the v2.5.0 cold-start
copy used to point at, so nothing else needed touching.

### Roadmap impact
The Apr-2026 UX phase plan now spans phases 1–4 + this trim, with
Phase 5 (Inbox keyboard triage on the shared `KanbanTaskRow`) on
deck for v2.7.0.  No other phases changed.

---

## [2.6.0] - 2026-04-28

### Changed — My Day is now a two-zone vertical Kanban (UX phase 4)
Direct response to user feedback that the planning workflow was unclear:
"how do I push today's tasks to another day?" and "how do I pull an
old task into today?" had no good answers in v2.5.x.  Replaces the
group-by-project layout with a Kanban so both questions become "drag
between zones, or tap the button."

- **Top zone — Today.** Tasks with `focus_date == today`.  The "what
  I committed to do today" surface.
- **Bottom zone — Backlog.** Every other open task across every node,
  sorted by `due_date ASC NULLS LAST`, then priority desc, then
  `created_at ASC`.  Powered by a new server query
  `TaskRepo::list_open_for_owner` exposed at `GET /api/tasks/all`.
- **Two equivalent ways to swap a task between zones:**
  - Tap the ☀ "Add to today" button (in backlog) or × "Remove from
    today" button (in today) on any row.  Always visible — never
    hover-to-reveal — so the touch path matches the desktop path.
  - Drag the row from one zone to the other.  HTML5 native drag and
    drop; the destination zone fires the same `PATCH /api/tasks/:id`
    the tap button would.  Touch never fires `dragstart` so iPhone
    users simply tap.

### Simplified mental model
- **`focus_date` is binary.** Only `Some(today)` or `None`.  No more
  "schedule for next Tuesday" affordance on My Day rows.  The task
  editor still lets you change `due_date` (the external deadline);
  `focus_date` is purely the Kanban zone.  This is a deliberate
  simplification after the user said "the date the task should be
  worked can be simply 'today' or 'not today'."
- **Carry-over is no longer a separate concept on My Day.**
  Carryovers (open tasks whose `focus_date` is in the past) just
  appear in the backlog with a small "carried from May 2" badge for
  context.  The badge tells you the task has been sitting; the
  ☀ tap (or drag to today) brings it back.
- **`/plan` Carry Over section becomes a count.** "N tasks carried
  over from earlier days → /tasks/my-day".  The triage UI lives in
  one place — the Kanban — and the morning ritual just nudges the
  user toward it.

### Added — shared `KanbanTaskRow` component
Lives in `ui/src/components/task_row.rs`.  Drives both Kanban zones
via a `KanbanZone::Today | Backlog` enum that swaps the zone-swap
button.  Foundation for v2.7.0 (keyboard triage `j/k/m/c/d/e`) which
will plug in here without touching layout code.

### Removed
- Dedicated **Carry Over section** in My Day (logic merged into the
  backlog zone with a "carried from X" badge).
- The reschedule date popover that briefly lived on carryover rows in
  v2.4.1 / v2.5.0 — under the binary `focus_date` model there's
  nothing to "reschedule to a specific day", and the editor still
  handles `due_date` mutations.
- `ui/src/components/carryover.rs` (deleted; its CarryoverSection
  was used only by the now-deleted carry-over surface in MyDayView
  and by the simplified count on `/plan`).

### Backend
- **New trait method** `TaskRepo::list_open_for_owner(owner_id) ->
  Vec<MyDayTask>` and `StubTaskRepo` impl in `api/src/tests.rs`.
- **New route** `GET /api/tasks/all` (auth required) returning
  every open task for the caller, joined with parent node title.
  Sort: due_date ASC NULLS LAST, then priority desc (high→low),
  then created_at ASC.  No new schema, no migration.
- **Route-registration regression test** `tasks_all_open_route_registered`.

### Out of scope (deferred)
- Filter / sort affordances on the backlog (project filter, "high
  priority only" toggle).  Default sort is good enough for v2.6.0;
  filters arrive when the backlog gets large enough to need them.
- Inline task edit on Kanban rows.  Edit currently means: navigate to
  the task's parent node and edit there.  Inline edit returns in a
  later phase — keyboard triage (Phase 5) will need it.
- Shared TaskRow for `/tasks/inbox` and `task_panel` — InboxView and
  TaskPanel still use their existing row implementations.  Migrating
  them is a follow-up cleanup since v2.6.0 already validates the
  shared row in two zones.

---

## [2.5.1] - 2026-04-28

### Fixed — Real-world feedback on the v2.5.0 planning ritual
Surfaced after a day's use.  Three bugs and a labeling fix; no schema
or API surface change.

- **`/plan` "items to triage" no longer counts done/cancelled tasks.**
  `TaskRepo::list_inbox` returns *all* standalone tasks regardless of
  status, so the Inbox section was showing "3 items to triage" even
  when all three were already completed.  Filter applied client-side
  via `task_common::status_done` so the count reflects open work only.
  Confirmed in browser before/after — a user with 0 open + 3 done
  inbox tasks now correctly sees "Inbox is empty".  Server-side fix
  deferred to v2.6.0 since it would require a coordinated change with
  `InboxView` (which already partitions correctly on the client).
- **Carry-over rows now show the parent node name as a visible chip.**
  Previously the parent label rendered in a small grey meta line that
  got `truncate`d to nothing on narrow viewports and was invisible
  whenever the action buttons consumed row width.  Lifted to its own
  full-width meta row above the title with a `rocket_launch` /
  `inbox` icon mirroring the iconography used in `MyDayGroup`, so
  context survives at any width.
- **My Day clarifying subhead.** The page just said "My Day" with a
  date.  When a user triaged carryovers via the "Today" button (which
  sets `focus_date = today`) they saw tasks with future `due_date`s
  show up and were confused.  Subhead now reads "tasks you're focused
  on today (focus date = today; due date is separate)".  Honest and
  short.
- **"due" prefix on date labels in MyDayTaskRow.** A row showing "May 6"
  in the corner is ambiguous — looks like a focus date, looks like a
  deadline, looks like nothing in particular.  Now reads "due May 6"
  (or "⚠ due May 6" when overdue) with a "External deadline" tooltip,
  so the date's meaning is unambiguous at a glance.

### Out of scope for this point release
The refactor work surfaced by the user's "can we reuse code?" question
— extracting a shared `TaskRow` used by `InboxView`, `MyDayTaskRow`,
`task_panel`, `CarryoverRow`, and `plan_view::CalRow` — and the new
**Backlog tab** in `TasksView` showing all open tasks across nodes
both move into v2.6.0 (which displaces the original "Inbox keyboard
triage" plan to v2.7.0; keyboard triage will sit cleanly on top of
the unified `TaskRow`).

---

## [2.5.0] - 2026-04-27

### Added — Morning Planning Ritual at `/plan` (UX phase 3)
A once-per-day surface that turns "look at My Day" into "plan your
day."  Inspired by Sunsama's daily ritual but stripped down — no
dragging, no time-blocking, no AI scheduling.  Just the four things
you actually need to decide before the day starts.

- **`/plan` route** ([`ui/src/components/plan_view.rs`](ui/src/components/plan_view.rs))
  with four sections:
  1. **Yesterday** — done / open / cancelled counts for tasks whose
     `focus_date` was yesterday.  Derived client-side from
     `fetch_my_day(yesterday)` filtered to `focus_date == yesterday`
     so day-2 carryovers aren't double-counted with the carry-over
     section.
  2. **Carry over** — reuses the v2.4.1 `CarryoverSection` so the
     Today / Reschedule / Drop actions match the My Day surface.
  3. **Inbox** — count + jump-to button.
  4. **Due today** — read-only peek at tasks with `due_date == today`,
     pulled from the existing month-window calendar fetch.
- **"Start my day" CTA** stamps `et.plan.last_planned_at` in
  localStorage with today's date, then navigates to `/tasks/my-day`.
- **My Day plan-your-day banner** appears at the top of `/tasks/my-day`
  whenever `et.plan.last_planned_at != today`, so the ritual is
  discoverable from the user's normal entry point — no need to know
  the URL.  Dismisses itself once the user confirms today.
- **My Day cold-start empty state** rewritten to surface both the `n`
  shortcut and a "Plan your day" CTA, instead of assuming the user
  already has a project to attach tasks to.
- **Sidebar entry "Plan"** with a `wb_twilight` icon, just above
  Tasks, so the ritual is one click from anywhere.
- **`CarryoverSection` extracted** from `my_day_view.rs` into its own
  `crate::components::carryover` module so both `/plan` and
  `/tasks/my-day` import the same component.

### Design notes (decision log)
- **No new server endpoints.**  Yesterday's stats, carryover, inbox,
  and today's calendar are all derived from the existing
  `fetch_my_day` / `list_inbox` / `fetch_calendar_tasks` endpoints.
  Keeps the phase small and avoids a schema/API surface change for a
  pure UX layer.
- **`/plan` over a banner-only surface.**  A dedicated route is
  bookmarkable, can be set as the PWA home-screen shortcut later, and
  doesn't compete with the carry-over section for vertical space on
  My Day.
- **`et.plan.last_planned_at` is per-device.**  localStorage means
  different devices need to be planned independently.  This matches
  how the user actually works (morning planning happens on the laptop
  they have at hand) — a server-side stamp would be over-engineered.

### Out of scope (left for later)
- Time-blocking / hour-budget warnings (Sunsama-style).
- Goal/objective alignment, OKR rollups.
- Auto-redirect of the PWA `start_url` to `/plan` until planned —
  considered for Phase 6 if the banner alone isn't enough nudge.

---

## [2.4.1] - 2026-04-27

### Added — Carry-over section in My Day (UX phase 2)
The server already carried unfinished tasks forward (`focus_date < today`
and not done both surface in `list_my_day`), but the UI wove them
silently into today's groups with only a tiny "carried over" badge.
Easy to miss, no triage path. Today's "Did I plan this?" question
required reading every row.

- Tasks with `focus_date < today` now render in a dedicated **Carry
  Over (N)** section pinned above today's groups
  ([`my_day_view.rs`](ui/src/components/my_day_view.rs) — partition step
  in the main render closure plus new `CarryoverSection` and
  `CarryoverRow` components).
- Three single-tap actions per row:
  - **Today** — `focus_date = today`, stays in My Day.
  - **Reschedule** — toggles a small date input; the picked date becomes
    the new `focus_date`.
  - **× (Drop)** — clears `focus_date`; the task drops back to the
    Inbox (or stands alone if it was already orphaned).
- Section is hidden when there are no carryovers — first-time users
  never see an empty "Carry Over (0)" header.
- All actions go through the existing `PATCH /tasks/:id` endpoint via
  `UpdateTaskRequest::focus_date: Some(Some|None)`; no schema change.
- Toast on each action so the result is visible without scanning the
  newly re-rendered list.

This phase deliberately stays small — it surfaces the existing
carryover signal without adding triage rituals or batch ops. Phase 3
(morning-planning ritual) will reuse this `CarryoverSection` so the
component pulls double-duty.

---

## [2.4.0] - 2026-04-27

### Added — iOS Quick Capture (UX phase 1)
First piece of a six-phase second-brain/GTD usability pass.  Closes the
single biggest mobile friction point: there was no way to land a thought
in Ember Trove from an iPhone without unlocking, opening the PWA,
navigating, and pressing `n` (which doesn't exist on iOS soft
keyboards).

- **`POST /api/inbox/quick`** — auth-required endpoint that takes
  `{title, body}`, coalesces them into one Task title (max 500 chars,
  Unicode-safe truncation, control chars stripped), creates the task
  with `node_id IS NULL` so it lands in the existing tasks-Inbox view.
  See [`common::inbox::coalesce_capture`](common/src/inbox.rs:62) for
  the rules and round-trip tests.
- **PWA Web Share Target** — `manifest.json` declares
  `share_target.action = "/share"`.  The service worker (`ui/public/sw.js`,
  cache bumped to `ember-trove-v5`) intercepts that POST, forwards the
  multipart fields to `/api/inbox/quick`, and 303s to
  `/tasks/inbox?captured=1`.  Result: Trove appears in the iOS / Android
  Share Sheet for any app's text or URL.
- **PWA shortcuts** — manifest declares three home-screen long-press
  shortcuts (Quick capture, My Day, Inbox).
- **`FastCaptureModal`** (`ui/src/components/modals/fast_capture.rs`) —
  one autofocused textarea, Cmd/Ctrl+Enter saves, Esc closes,
  "More fields…" hands off to the structured `CreateNodeModal` with
  the draft pre-filled (no lost typing).  The `n` shortcut now opens
  this instead of the structured modal — friction floor restored.
- **InboxView toast on capture** — reads the `?captured=1` marker, fires
  a success toast, and `replaceState`s the URL clean so a refresh
  doesn't re-fire it.

### Decision log
- Capture target is a `Task` (with `node_id IS NULL`), not a `Node`.
  Tasks already drive the Inbox triage flow the user does daily, and
  Notes require a parent node so couldn't be the inbox surface.  An
  `Inbox` `NodeType` was considered and rejected — would have needed a
  migration plus duplicate sidebar/filter wiring for no behavioural win.
- The structured `CreateNodeModal`'s "default type from active filter"
  behaviour was kept.  The friction it caused only existed because `n`
  used to open it for ad-hoc dumps; now `n` opens fast-capture, and
  filter-aware defaults are correct when the structured modal is
  reached deliberately (e.g. from a future "+" on a filtered All Nodes
  view).

### Follow-ups
- Apple Shortcut export for Siri "Capture to Trove" — deferred; the
  Web Share Target reaches ~95% of the win without distribution.
- A `description: Option<String>` field on `Task` so >500-char captures
  don't truncate.  Not blocking — share-sheet captures from Safari /
  Mail / Messages are well under that limit in practice.

---

## [2.3.9] - 2026-04-27

### Fixed — Auth callback no longer renders raw JSON 500 to the browser
- **`/api/auth/callback` now redirects on every failure mode instead of
  returning a JSON `ApiError`.**  Cognito redirects the browser directly
  to the callback URL, so a 500 + `{"error":"internal error"}` body was
  rendered by the browser as the literal page contents — the user saw a
  wall of JSON whenever the OAuth handshake failed.  The handler now
  wraps its work in an inner `try_callback` and converts any `ApiError`
  into a 303 redirect to `frontend_url`, where the SPA's `AuthGate`
  starts a fresh login flow.  A missing PKCE verifier (entry evicted
  by the 10-min TTL or wiped by a container restart) and a missing
  OAuth `state` query param both short-circuit cleanly to the same
  redirect path.
- **`OidcClient::exchange_code` reclassifies Cognito 4xx as
  `Unauthorized`, not `Internal`.**  An `invalid_code_verifier` /
  `invalid_grant` from Cognito is an auth-flow failure caused by stale
  browser state, not a server bug.  This stops the case from
  generating ERROR-level log noise and aligns it with the existing
  treatment in `exchange_refresh_token`.
- **Regression coverage** — added `auth_callback_redirects_on_misconfig_instead_of_json_500`
  and `auth_callback_redirects_when_state_param_missing` in
  `api/src/tests.rs`, asserting `303 See Other` + `Location:
  http://localhost:3000` rather than the previous JSON 500.

### Known follow-up (not in this release)
- The PKCE verifier is still kept in an in-memory
  `Mutex<HashMap<String,(String,Instant)>>` on `AppState`, so every
  container restart wipes in-flight OAuth flows and mid-login users
  bounce back to the login screen.  Moving the verifier to a
  short-lived encrypted cookie (the `PrivateCookieJar` is already in
  scope on `login` / `callback`) would eliminate both the restart
  volatility and the 10-minute TTL race entirely.  Tracked as a
  separate task.

---

## [2.3.8] - 2026-04-26

### Security / CI hygiene
- **Bumped `rustls-webpki` 0.103.12 → 0.103.13** to resolve
  RUSTSEC-2026-0104 ("Reachable panic in certificate revocation list
  parsing").  The bump applies cleanly to the modern path
  (reqwest + jsonwebtoken).  The legacy 0.101.7 path pulled in by
  `aws-smithy-http-client → hyper-rustls 0.24 → rustls 0.21` has no
  upstream fix; we don't feed CRLs to the AWS SDK rustls config, so the
  panic is unreachable in practice.  Added
  `--ignore RUSTSEC-2026-0104` to the cargo-audit step in `ci.yml`
  with a dated rationale alongside the existing 0098 / 0099 ignores
  (same legacy path).  Drop once `aws-smithy-http-client` bumps to
  `rustls 0.23+`.

---

## [2.3.7] - 2026-04-26

### Fixed — Mobile UI
- **Project Dashboard: project title now visible on portrait phones** —
  the dashboard card top row packed title + status + 4 count badges +
  progress bar onto a single horizontal flex row, which crushed the
  title to zero width on narrow viewports and left users with no way
  to identify which project a card referred to.  Below `sm:`, the row
  now stacks: the title (with rocket icon) gets its own full-width
  line, and the status / activity / count badges / progress bar wrap
  underneath as a flex-wrap meta row.  Desktop layout is unchanged.
- **Sidebar: portrait drawer is always fully expanded** — when the
  user collapsed the sidebar on desktop and resized to mobile (or
  loaded mobile with a stale collapsed preference), the slide-in
  drawer kept its `w-72` width but rendered icon-only content inside,
  wasting half the screen with no way to expand because the collapse
  toggle is `hidden md:flex`.  `SidebarCollapsed` is now a read-only
  `Signal<bool>` derived from `!is_mobile && collapsed_state`, where
  `is_mobile` is driven by a `(max-width: 767px)` `MediaQueryList`
  listener in `Layout`.  The desktop collapse preference is preserved
  across resize round-trips.  Children unchanged (they only call
  `.get()`).

---

## [2.3.6] - 2026-04-21

### Security
- **`GET /api/nodes/titles` IDOR fix** — the wiki-link autocomplete
  endpoint previously returned every node title and slug in the database
  to any authenticated user, including Viewers with no permission grants
  on any shared node.  Handler now extracts the caller's claims and
  scopes the query to nodes owned by the caller or explicitly shared
  with them via the `permissions` table.  Admin role bypasses the scope
  filter (unchanged behaviour for admins).

### Changed — Backup / restore trust model
- **Any admin may operate on any backup** — the per-creator ownership
  checks on `GET /admin/backups`, `DELETE /admin/backups/{id}`,
  `GET /admin/backups/{id}/download`, `GET /admin/backups/{id}/preview`,
  and `POST /admin/backups/{id}/restore` have been removed.  The admin
  role is explicitly trusted to repair the entire system, so one admin
  blocking another from restoring a legitimately-created backup was a
  capability gap, not a protection.  `require_admin` still gates every
  handler.
- **`GET /admin/backups` now lists every backup**, not only those
  created by the caller.  Added `BackupRepo::list_all`.
- **Admin backups are exempt from the 5-minute rate limit** — the
  throttle was defence against untrusted-user abuse; admins are
  categorically outside that scope and may legitimately chain backups
  around a risky migration.

### Fixed — Robustness
- **`webhook_dispatch`: reqwest client build failure now aborts the
  dispatch** with a warn log instead of silently falling back to a
  default client with no timeout — a slow webhook receiver on the
  fallback client would pin the tokio task indefinitely.
- **`list_open_for_nodes`: unknown task status / priority now errors**
  instead of silently rendering as Open / Medium on the project
  dashboard — a future migration adding an enum variant would have
  corrupted the dashboard view with the old fallback.

---

## [2.3.5] - 2026-04-21

### Fixed
- **Node editor: Save button reachable on mobile portrait** — the editor
  header was a single `justify-between` row with title + 5-6 controls,
  which overflowed horizontally on narrow viewports so the Save button
  was off-screen right and users had to horizontally scroll to commit
  their edits.  Below `md:`, the header now stacks vertically (title
  row on top, controls row below with `flex-wrap`), keeping Save and
  Cancel always visible without horizontal scrolling.  Desktop layout
  is unchanged.

---

## [2.3.4] - 2026-04-21

### Changed
- **Skeleton loaders replace "Loading…" text** — Suspense fallbacks in
  My Day, Inbox, Notes, Project Dashboard, and NodeView now render a
  pulsing skeleton shaped like the content about to load (rows, cards,
  or article).  Removes the layout jump when data arrives and signals
  that the app is actually working.
- New `ui/src/components/skeleton.rs` module with reusable
  `SkeletonBar`, `SkeletonListRow`, `SkeletonList`, `SkeletonCard`,
  `SkeletonCards`, and `SkeletonArticle` components.

---

## [2.3.3] - 2026-04-21

### Changed
- **Sidebar · Favorites are collapsible per sub-group** — the "Web Links"
  and "Nodes" sub-sections under Favorites each have an independent
  expand/collapse toggle (chevron + count in the header).  Both are
  collapsed by default and state persists per-user in `localStorage`
  under `et.fav.web.expanded` / `et.fav.nodes.expanded`.  Keeps the
  sidebar compact as favorite lists grow.

---

## [2.3.2] - 2026-04-21

### Changed
- **NodeView header: mobile overflow menu** — on narrow viewports the four
  action buttons (Export, Edit, Duplicate, Delete) collapse into a single
  kebab (`⋮`) menu. The header no longer wraps on small screens, and the
  desktop cluster is unchanged at `md:` and above. Click-outside and
  item-click both close the menu; loading / disabled states preserved.
- **CHANGELOG sync** — backfilled releases 2.2.4 → 2.3.1 from internal
  notes and re-anchored ongoing releases to this file.

---

## [2.3.1] - 2026-04-21

### Changed
- **Ghost icon buttons are discoverable** — global `input.css` rule adds
  a subtle hover / focus-visible background to any `<button>` whose only
  child is a Material Symbols icon and that does not already define its
  own background.  Surface small action buttons (edit, delete, pin,
  toggle my-day) that were previously nearly invisible.

---

## [2.3.0] - 2026-04-21

### Changed
- **IA: `/tasks/*` consolidation** — My Day, Inbox, and Calendar are now
  three tabs inside a single Tasks area instead of three sidebar peers.
  New `TasksView` wrapper with a `role="tablist"` tab bar preserves each
  inner view's behaviour unchanged.
  - New URLs: `/tasks/my-day`, `/tasks/inbox`, `/tasks/calendar`.
  - Legacy `/my-day`, `/inbox`, `/calendar` redirect for bookmarks / PWA.
  - PWA `start_url` moved from `/my-day` to `/tasks/my-day`.
  - Service-worker `CACHE_NAME` bumped v3 → v4 to evict pre-consolidation
    bundles on next visit.

---

## [2.2.7] - 2026-04-21

### Added
- **Keyboard focus ring (a11y)** — `:focus-visible` rule in `input.css`
  applies an amber outline to buttons, `[role=button]`, anchors, and
  summary elements.  Fires only for non-pointer focus, so mouse clicks
  never produce a ring.  `!important` wins against per-component
  `focus:outline-none` utilities.

---

## [2.2.6] - 2026-04-21

### Changed
- **Dashboard sort: most-recently-active projects first** —
  `ProjectDashboardEntry.last_activity_at = MAX(node.updated_at, MAX(tasks.updated_at))`
  surfaces the 2–3 projects currently in flight at the top of the
  dashboard.  Each card displays a compact "Updated 3h ago" label
  (hidden below `sm:` to preserve the mobile layout).

### Added
- `TaskRepo::max_task_updated_for_nodes` method; `format_relative_short`
  UI helper in `format_helpers.rs`.

---

## [2.2.5] - 2026-04-21

### Removed
- **Quick Add floating action button** — the amber FAB in the lower-right
  was rarely used and often occluded content.  Quick capture remains
  accessible via the `n` keyboard shortcut.

---

## [2.2.4] - 2026-04-18

### Security
- **rustls-webpki name-constraint bypass** — bumped `rustls-webpki`
  0.103.10 → 0.103.12 to resolve RUSTSEC-2026-0098 / 0099.  Bumped the
  `aws-smithy-runtime` stack to the latest as a follow-up.
- **cargo-audit hygiene** — expanded `ignore` list with dated rationale
  for the remaining transitive 0.101.7 path (AWS endpoints only, rustls
  0.21).  CI is green on a clean advisory database.

### Documentation
- CLAUDE.md: release is not done until every workflow on the pushed ref
  is green; a successful `Release` alongside a red `CI` still leaves
  `master` broken for the next merge.

---

> Note: releases 1.76 through 2.2.3 are tracked in the internal release
> notes (see `.claude/MEMORY.md`) rather than this file. Major themes
> during that period: backup/restore with schema v2 (2.1.0), enhanced
> dashboard with project status and open tasks (2.2.0), security
> hardening sprints (1.95 → 1.98), PWA offline (1.93.0), graph-view
> improvements, task panel refactor, and multi-user permissions.

---

## [1.75.12] - 2026-04-06

### Fixed
- **Graph view: Auto-arrange now persists positions to the database** — added a batch `PUT /graph/positions` endpoint so all node positions are saved in a single transaction after auto-arrange runs.

---

## [1.75.11] - 2026-04-06

### Changed
- **Housekeeping**: removed dead `force_layout()` function, updated module doc comment, bumped `api` version to match current release, standardized `edition = "2024"` across all crates, added CHANGELOG gap note for versions 1.52.0–1.75.3.

---

## [1.75.10] - 2026-04-05

### Changed
- **UI: unified save/cancel buttons across all sections** — replaced text-label buttons with consistent icon-only buttons (`check` for save, `close` for cancel) everywhere:
  - Task panel, My Day view, Note panel, Links panel, Tag Manager, Templates view
- **UI: unified add/cancel toggles** — section header "Add" buttons now use icon-only (`add` ↔ `close`) in Task panel, Note panel, Tag Manager, and Templates view
- All icon buttons share the same visual language: `p-1.5 rounded-lg`, green hover for save, stone hover for cancel

---

## [1.75.9] - 2026-04-05

### Fixed
- **Graph view: Auto-arrange now centers the graph in the viewport** — removed the force simulation that was pushing nodes far apart. The hierarchical BFS layering alone produces a clean, non-overlapping layout instantly.
  - Nodes are now centered in the viewport after auto-arrange (not anchored to a corner)
  - Minimum zoom is 0.5x so nodes stay readable at any graph size
  - Disconnected components are tiled in a grid with proper spacing
  - Computation is now near-instant (no 300-iteration force loop)

---

## [1.75.8] - 2026-04-05

### Changed
- **Graph view: unified toolbar design** — all controls (Add Edge, Fit, Auto-arrange, zoom) are now in a single cohesive container with consistent height, dividers, and visual treatment.
- **Graph view: manual zoom input** — the zoom percentage is now an editable number field. Type any value (e.g. `100` for 100%) and press Enter to set it exactly. The field syncs bidirectionally with wheel and pinch-to-zoom gestures.

---

## [1.75.7] - 2026-04-05

### Fixed
- **Graph view: tighten auto-arrange spacing** — nodes now cluster closer together with reduced spacing constants (120→80px horizontal, 110→90px vertical), stronger edge attraction, and weaker repulsion. Layout anchored to upper-left corner instead of centered for immediate visibility.

---

## [1.75.6] - 2026-04-05

### Added
- **Graph view: Auto-arrange button** — smart layout algorithm that re-arranges all nodes to eliminate overlap (shapes + titles + tag dots) with optimal spacing for readability.
  - **Hierarchical placement** — root nodes (no incoming edges) placed in a top row, then BFS layers fan out below; hubs sorted toward the center of each layer.
  - **Multi-component support** — disconnected subgraphs are arranged in a grid, each independently laid out.
  - **Enhanced force refinement** — envelope-based repulsion prevents text overlap, same-type nodes get extra separation, component separation force keeps subgraphs apart.
  - **Auto-fit viewport** — after layout, pan and zoom automatically adjust to frame all nodes.
  - **Progress spinner** — full-screen overlay with animated spinner and message during computation.

---

## [1.75.5] - 2026-04-05

### Changed
- **Graph view: significantly expanded work area** — virtual canvas enlarged from 1000×700 to 3000×2000 (~6× more space) with proportionally scaled margins and minimap.
- **Graph view: auto-grow canvas** — force layout bounds now dynamically expand based on node count (up to 4× for 200+ nodes), so the canvas grows with your database.
- **Graph view: "Re-layout" button** — new toolbar button that re-runs the force-directed simulation to spread nodes apart when the graph gets crowded.
- **Graph view: wider zoom range** — zoom out to 0.05× (was 0.1×) and zoom in to 16× (was 8×) for finer control over large graphs.

---

## [1.75.4] - 2026-04-05

### Changed
- **CI/CD: migrate GitHub Actions to Node.js 24-compatible versions** — upgraded `actions/checkout` v4→v6, `docker/build-push-action` v6→v7, `docker/login-action` v3→v4, `docker/setup-buildx-action` v3→v4 to eliminate Node.js 20 deprecation warnings.

---

<!-- Note: versions 1.52.0–1.75.3 (24 releases) are documented in git commit history: https://github.com/jchultarsky/ember-trove/tags -->

---

## [1.51.0] - 2026-03-29

### Added
- **Calendar view** — new sidebar entry (between My Day and Dashboard) showing a month grid of tasks that have a due date. Navigate forward/backward by month with chevron buttons or jump to the current month with "Today". Each day cell shows colour-coded chips (priority tint + text) for its tasks; done/cancelled tasks are struck through. Clicking a chip opens the node detail view. Today's cell is highlighted with an amber ring. The grid is Mon–Sun with leading blank cells for offset days.
- **`GET /api/calendar?year={y}&month={m}`** endpoint — returns `Vec<MyDayTask>` for tasks whose `due_date` falls within the given calendar month. Accessible to any authenticated user; results scoped to the caller's own tasks.

---

## [1.50.1] - 2026-03-29

### Fixed
- **Task edit form consistency** — the inline edit form in `TaskPanel` previously only allowed changing the title. It now also exposes a priority `<select>` (Low / Medium / High) and a `<input type="date">` for the due date, matching the fields available when creating a task. All three fields are saved in a single `UpdateTaskRequest`.

---

## [1.50.0] - 2026-03-29

### Fixed
- **My Day carry-over** — tasks previously disappeared from "My Day" when the date rolled over to a new day. The query now returns tasks whose `focus_date` is on or before today, unless the task is already `done` or `cancelled`. Incomplete tasks from prior days are carried forward automatically until marked done or removed from My Day. A small history-icon badge shows the original focus date for carried-over tasks.

---

## [1.49.1] - 2026-03-29

### Fixed
- **Admin `is_owner` in NodeView** — `is_owner` is now `true` when the authenticated user carries the `"admin"` role, regardless of who created the node. Previously admin users saw no "Add note", "Edit permissions", or "Pin" controls on nodes they did not own. Computed as `user.sub == n.owner_id || user.roles.contains("admin")` using the `roles: Vec<String>` field already present in `UserInfo`.

---

## [1.49.0] - 2026-03-29

### Added
- **Drag-and-drop image upload in Markdown editor** — drag one or more image files onto the editor textarea to upload them inline. The file is sent to the existing `POST /nodes/{id}/attachments` endpoint and the resulting URL is inserted as `![filename](url)` at the cursor position. A `![uploading-N…]()` placeholder is inserted immediately while the upload is in-flight and replaced (or removed on failure) once the request completes. An amber inset ring appears on the textarea during drag-over. Only `image/*` MIME types are accepted; non-image files are silently skipped.
- **Clipboard paste image upload** — `Ctrl+V` / `Cmd+V` with an image on the clipboard (e.g. a screenshot) triggers the same upload pipeline. `ev.prevent_default()` is called only when at least one image item is found in the clipboard data, so text paste is unaffected.
- A "Uploading image…" spinner badge appears in the top-right corner of the editor pane while any upload is in progress (`img_uploading: RwSignal<bool>`).

---

## [1.48.2] - 2026-03-29

### Fixed
- **Admin sees all nodes in list view** — `list_nodes` was always setting `params.subject_id = Some(claims.sub)`, which restricts results to nodes the caller owns or holds an explicit permission row for. Admin users now skip this filter (`subject_id` left as `None`), causing the SQL `IN (SELECT node_id FROM permissions …)` clause to be omitted entirely and all nodes to be returned.

---

## [1.48.1] - 2026-03-29

### Fixed
- **Admin bypasses per-node permission check** — `require_role()` in `api/src/auth/permissions.rs` now returns `Ok(())` immediately when the caller's JWT contains `"admin"` in its `roles` claim (populated from Cognito `cognito:groups`). Previously an admin user received 403 when opening any node they had not explicitly been granted a permission row for.

---

## [1.48.0] - 2026-03-27

### Added
- **Graph minimap** — small 160×112 px overview panel fixed at the bottom-right corner of the graph view. Shows all node positions as colour-coded dots (matching the node-type fill colours), faint edge lines, and an amber viewport indicator rect that reflects the current pan/zoom state. Clicking anywhere on the minimap pans the main graph to centre on that graph coordinate. The panel is hidden while the graph is loading or empty. Implemented using four new constants (`MINI_W`, `MINI_H`, `MINI_SCALE_X`, `MINI_SCALE_Y`) and a reactive `{move || {}}` block; the viewport rect updates via inner reactive closures so pan/zoom changes update only those SVG attributes without re-rendering the full minimap.

---

## [1.47.0] - 2026-03-27

### Added
- **Graph edge delete** — hovering an edge now shows a red "Delete edge" button at the bottom of the hover card. Clicking it calls `DELETE /api/edges/{id}` and removes the edge from the graph reactively without a page reload.
- **Add Edge mode in graph** — new "Add Edge" toolbar button (top-right, amber when active). Click it to enter edge-create mode (cursor → crosshair). Click a source node (amber dashed ring appears), then a target node to open a type-picker popup (edge type select + optional label). Confirm to create the edge immediately. Node dragging is disabled while in this mode; Cancel or clicking the toolbar button again exits.
- **Edge count badge on node cards** — nodes that participate in at least one edge now show a `link` icon + count badge below the date in the card's top-right corner. `Node` DTO gains `edge_count: u32`; the `list_nodes` SQL query uses a `LEFT JOIN` subquery to count edges (source OR target) per node.

---

## [1.46.0] - 2026-03-27

### Added
- **Template picker in quick-capture modal** — the FAB / `n`-shortcut modal now shows a "Template (optional)" select alongside the Type select. Choosing a template pre-fills the Notes textarea and sets the node type to match; `template_id` is passed in `CreateNodeRequest` for activity-log attribution.
- **Template picker in node editor (create mode)** — a compact "— Template —" select appears in the node editor header only when creating a new node. Selecting a template overwrites body and type. Both pickers use `LocalResource<Vec<NodeTemplate>>` mirrored into an `RwSignal` for untracked reads in `on:change` closures.

---

## [1.45.3] - 2026-03-27

### Changed
- **Node card body preview expanded to 3 lines** — CSS class changed from `truncate` (1 line) to `line-clamp-3`; `body_preview` character cap raised from 120 to 300 to ensure 3 lines of text are available at typical card widths.

---

## [1.45.2] - 2026-03-27

### Changed
- Documentation update: README, CHANGELOG, `docs/deploy-aws.md`, and `CLAUDE.md` updated with session learnings (boto3 Cognito CSS application, SVG z-order, `pointer-events`, newtype context pattern, Cognito CSS allowed-class list).

---

## [1.45.1] - 2026-03-27

### Changed
- **`n` keyboard shortcut now opens quick-capture modal** — previously `n` navigated to the full NodeEditor (`View::NodeCreate`); now it opens the same lightweight `CreateNodeModal` as the FAB, making both entry points consistent. `ShowCapture` context signal lifted to the App root so the keyboard handler and Layout share state without prop-drilling.

---

## [1.45.0] - 2026-03-27

### Added
- **Graph tag filter** — clicking a coloured tag dot on any graph node filters the graph to show only nodes that share that tag (and their connecting edges). The active dot renders larger with an amber stroke. A "Tag filter active · ×" row appears in the legend panel to clear the filter. Clicking the same dot again also clears it. Tag filter combines with the existing type-filter toggles.

---

## [1.44.1] - 2026-03-27

### Fixed
- **Graph tag dots hidden by title pill** — tag dots were rendered at `cy+27`, inside the title background pill (`cy+22` to `cy+36`), causing the pill to paint over them. Fixed by moving dots to `cy+42` (below the pill's bottom edge) and rendering the dot block after the title `<text>` element in SVG order so they always paint on top.

---

## [1.44.0] - 2026-03-27

### Added
- **Node-type icons on graph shapes** — Material Symbols Outlined ligature centred on each node shape (white, semi-transparent, `pointer-events: none`). Uses the same `type_icon()` helper as the sidebar and node lists. SVG `style=` attribute used to avoid Leptos 0.8 `attr:` prefix serialisation bug.

---

## [1.43.0] - 2026-03-27

### Added
- **Graph view tag colour overlay** — up to 5 small filled dots (r=3.5, white outline) rendered below each node shape, one per tag, using the tag's hex colour. Dots are horizontally centred and spaced 9 px apart. No backend changes required.

---

## [1.42.0] - 2026-03-27

### Added
- **Collapsible markdown preview in node editor** — the live preview pane can be toggled via a visibility icon button in the editor header. Initial visibility is determined from `window.innerWidth` (≥ 768 px → visible; mobile → hidden by default). Toggle state stored in `show_preview: RwSignal<bool>`. Amber styling on the button when preview is active.

---

## [1.41.0] - 2026-03-27

### Added
- **Saved search presets** — migration 017 adds `search_presets` table (owner-scoped). New DTOs: `SearchPresetId`, `SearchPreset`, `CreateSearchPresetRequest` in `common`. New repo: `SearchPresetRepo` / `PgSearchPresetRepo`. Routes: `GET /api/search-presets`, `POST /api/search-presets`, `DELETE /api/search-presets/{id}`. UI: "Presets ▾" dropdown in the SearchView filter bar — load a preset to restore all filters, delete with ×, or save the current search via an inline form. Total tests: 55.

---

## [1.40.0] - 2026-03-27

### Added
- **Node tagging from list view** — each node card in the list view now has a tag-picker dropdown. All tags are fetched once per list render; per-card `show_picker: RwSignal<bool>` controls visibility. Dropdown shows a colour swatch, tag name, and an amber checkmark for applied tags. Clicking attaches or detaches the tag immediately and refreshes the list. Fixes attachment drop-zone compile error by adding `DragEvent` and `DataTransfer` to web-sys features.

---

## [1.39.0] - 2026-03-27

### Added
- **Graph pinned-node highlight** — an amber hollow ring (`stroke: #f59e0b`, r=29) is drawn behind the node shape for pinned nodes, making them visually distinct in the graph view.

---

## [1.38.0] - 2026-03-27

### Added
- **`p` keyboard shortcut to toggle pin** — pressing `p` while a node detail is open toggles the node's pinned state (same as the pin button in the toolbar). `current_node_pinned: RwSignal<bool>` context is provided from the App root; `NodeView` writes it on load and keeps it in sync. Toast feedback. `ShortcutsModal` updated.

---

## [1.37.0] - 2026-03-27

### Changed
- **Attachment bulk upload** — the single-file picker is replaced by a drag-and-drop drop zone accepting multiple files simultaneously. Files are uploaded sequentially with a live `n/total` progress counter. A clear button resets the pending queue. No backend changes.

---

## [1.36.0] - 2026-03-27

### Added
- **Node pinning** — migration 016 adds `pinned BOOLEAN DEFAULT FALSE` to the `nodes` table. `PUT /api/nodes/{id}/pin` toggles pin state (owner-only). Node list sorted `pinned DESC, updated_at DESC`. Amber `push_pin` icon on pinned cards. Pin toggle button in the node-detail header.

---

## [1.35.0] - 2026-03-27

### Changed
- **Search ranking improvements** — `ts_rank_cd` now uses length normalisation (`|1`) so long documents do not unfairly dominate results. Fuzzy (ILIKE-only) body matches receive a 0.05 rank floor to distinguish them from zero-score results. The `12%` raw relevance figure in SearchView is replaced with a 3-bar visual indicator.

---

## [1.34.0] - 2026-03-27

### Fixed
- **Notes panel scrolling** — notes list now has `max-h-[28rem] overflow-y-auto` so long note histories scroll within the panel instead of expanding the page. A note-count badge is shown next to the panel header.
- **CI test stability** — `AppState` in tests now uses `..Config::default()` to avoid compilation failures when `Config` gains new fields.

---

## [1.33.0] - 2026-03-27

### Added
- **Bulk permission management** — new "Bulk Permissions" view in the admin sidebar. Groups all permission rows across all nodes; supports inline role-change and revoke; resolves Cognito usernames for display; filter input for large permission lists; owner rows are read-only.

---

## [1.32.0] - 2026-03-27

### Added
- **Node templates** — migration 015 adds `node_templates` table. CRUD routes at `/api/templates`. `TemplatesView` in sidebar with inline Markdown editor and "Use" button. `TemplatePrefill` context pre-fills `NodeEditor` when creating a node from a template. Activity action `CreatedFromTemplate` recorded on use.

---

## [1.31.0] - 2026-03-27

### Added
- **Keyboard shortcuts help modal** — pressing `?` toggles an overlay listing all global shortcuts. Escape also closes it. Rendered via Leptos `<Portal>` (`ShortcutsModal` component).

---

## [1.30.0] - 2026-03-27

### Added
- **Node version history** — migration 014 adds `node_versions` table. `NodeVersionRepo` / `PgNodeVersionRepo` snapshot the node body on every save (fire-and-forget). Routes: `GET /api/nodes/{id}/versions`, `POST /api/nodes/{id}/versions/{vid}/restore`. `VersionPanel` collapsible timeline UI in the node-detail view.

---

## [1.29.0] - 2026-03-27

### Added
- **Activity / audit log** — migration 013 adds `node_activity` table. `ActivityAction` enum with 10 variants (Created, Updated, Published, Archived, TagAttached, TagDetached, PermissionGranted, PermissionRevoked, AttachmentUploaded, AttachmentDeleted). `GET /api/nodes/{id}/activity` returns a timestamped log. `ActivityPanel` collapsible timeline UI in the node-detail view. All mutating route handlers instrumented.

---

## [1.28.0] - 2026-03-25

### Added
- **Node export** — `GET /nodes/{id}/export?format=markdown|json` returns a file download. Markdown includes YAML front-matter (title, type, status, tags, timestamps). JSON serialises the full Node DTO. A download icon in the node-view toolbar triggers the browser's native save dialog.
- **Public sharing links** — owners can generate opaque share tokens (`POST /nodes/{id}/share`). Sharing a token URL (`/share/<token>`) renders a read-only public node view with no login required. Tokens can be listed and revoked from the new "Public Links" panel in the node view. Migration 012 adds the `share_tokens` table (with optional `expires_at`).

## [1.27.0] - 2026-03-25

### Added
- **SES invite notification** — when an existing Cognito user is granted access to a node, an HTML+text email is sent via AWS SES v2 with the node title, role, and a direct link. New users continue to receive only the Cognito welcome email (no duplicate). Controlled by the optional `SES_FROM_EMAIL` env var; if unset the invite still works, the email is simply skipped. Send failures are logged as warnings and do not affect the API response.
- **Global keyboard shortcuts** — `n` new node · `g` graph · `/` search · `Esc` back to node list. Suppressed inside inputs, textareas, selects, contenteditable elements, and when Ctrl/Meta/Alt is held.

## [1.26.0] - 2026-03-25

### Added
- **GitHub CD automation** — `LIGHTSAIL_HOST`, `LIGHTSAIL_SSH_KEY` secrets and `DEPLOY_ENABLED=true` repository variable are now set. Every push of a `v*.*.*` tag triggers the existing `release.yml` workflow: creates a GitHub Release, SSH-builds the Docker images on the EC2 host, force-recreates the containers, and health-checks the API. No more manual deploy steps.

### Fixed
- **Permission panel ownership gating** — `PermissionPanel` now accepts `is_owner: bool`; the invite button, role-change dropdown, and revoke button are hidden for viewers and editors (they only see a read-only role badge).
- **`is_owner` computation** — `node_view.rs` previously treated every authenticated user as owner. It now correctly compares `auth.sub == node.owner_id`.
- **Revoke button visibility** — Replaced the unreliable `opacity-0 group-hover:opacity-100` pattern (broken in Tailwind v4) with an always-visible muted `text-stone-300 hover:text-red-500` style, consistent with the note-edit button fix in v1.24.1.

## [1.24.1] - 2026-03-24

### Fixed
- **Note edit button always visible** — Replaced `opacity-0 group-hover:opacity-100` CSS pattern (unreliable in Tailwind v4 due to `@media (hover:hover)` scoping) with an always-rendered button in muted `stone-300` that brightens to `amber-500` on hover. The pencil icon is now permanently visible on every note card.

## [1.24.0] - 2026-03-24

### Added
- **Editable notes** — Notes can now be edited after creation. Each note in the panel shows a pencil icon on hover (owner only); clicking it switches to an inline textarea with Save / Cancel controls and Ctrl+Enter shortcut. The API gains `PATCH /notes/:id` (owner-scoped); the `Note` DTO gains `updated_at`; notes display a `· edited` badge when `updated_at` differs from `created_at` by more than 2 seconds. Migration `010_notes_updated_at.sql` adds the column + trigger and back-fills existing rows from `created_at`.
- **Editable task titles** — Each task row gains an edit pencil icon in its hover-action strip. Clicking it replaces the title with an inline input; Enter saves via `PATCH /tasks/:id`, Escape cancels. All reactive closures capture only `Copy` signal types to stay `FnMut`-compatible with Leptos 0.8.

### Changed
- Notes are returned newest-first by the API (`ORDER BY created_at DESC`) — the panel now displays them in that order (most recent at the top).

## [1.23.0] - 2026-03-24

### Fixed
- **Portal modals** — `DeleteConfirmModal` and `LinkPickerModal` now use Leptos `<Portal>` (same fix as v1.22.0 for `AddFavoriteModal`). Both were rendered inside ancestor elements that could carry a CSS `transform`, trapping their `position:fixed` backdrops.

### Changed
- **Permission panel — inline role editing** — Each permission row in the "Sharing" section now shows an inline `<select>` dropdown (owner / editor / viewer) instead of a static badge. Changing the role calls `PUT /permissions/{id}` immediately, with a "saving…" state while the request is in flight. The `update_permission` API helper was added to `ui/src/api.rs`.

### Added
- **API integration tests** — `api/src/tests.rs` contains 36 router-level integration tests run via `tower::ServiceExt::oneshot` with stub repositories and a lazy pool (no live database required). Tests cover: health endpoint shape, route registration for every domain (nodes, edges, tags, search, graph, notes, favorites, permissions — standalone and per-node), auth-guard behaviour, and permission DTO serialisation. Total test count: **63** (41 API + 22 common).

## [1.22.0] - 2026-03-24

### Fixed
- **Add-Favorite dialog confined to sidebar**: The "Add to Favorites" modal was rendered inside the sidebar's `<aside>` DOM node, which carries a CSS `translate-x-*` transform for the mobile slide-in animation. Even with `md:transform-none`, the transform created a new stacking context that trapped `position:fixed` children inside the sidebar's bounding box (~230 px wide), making the dialog unusable — especially in collapsed mode. Fixed by wrapping the modal backdrop in Leptos 0.8's `<Portal>`, which teleports the DOM nodes to `<body>`, completely bypassing any ancestor stacking context.

## [1.21.2] - 2026-03-23

### Fixed
- **Health-check tooling missing from runtime image**: `debian:trixie-slim` does not include `wget`; `docker exec deploy-api-1 wget …` always exited non-zero, causing every production deploy to fail at the verification step. Added `wget` to the `apt-get install` list in the API runtime stage so the deploy health-check command works as intended.

## [1.21.1] - 2026-03-23

### Fixed
- **Health endpoint rate-limiting**: `/api/health` is now exempt from the `tower_governor` rate-limit layer. Monitoring tools and the deploy health-check (`wget` inside the API container) connect directly without nginx headers, which caused the rate-limiter key extraction to fail and return 500, making every production deploy appear unhealthy. The health route is now handled by a separate sub-router that does not pass through `GovernorLayer`.

## [1.21.0] - 2026-03-24

### Added
- **Standalone permission routes**: `GET /api/permissions[?node_id=<uuid>]` lists all grants (optionally filtered to a node); `PUT /api/permissions/{id}` updates the role on an existing grant; `DELETE /api/permissions/{id}` revokes a grant by ID directly — complementing the existing nested routes under `/api/nodes/{id}/permissions`.
- **`UpdatePermissionRequest` DTO** and **`PermissionListParams` DTO** added to the `common` crate.
- **`list_all` and `update` methods** added to `PermissionRepo` trait and `PgPermissionRepo`.
- **Rate limiting** via `tower_governor 0.8`: 10 requests/second per peer IP (burst cap 100) applied globally to all API routes. A background task prunes stale IP entries every 60 seconds.
- **Unit test suite expansion**: 16 new tests — permission repo helper round-trips, governor config validity, and DTO serde/validation in `common`.

## [1.20.2] - 2026-03-24

### Fixed
- **502 Bad Gateway on login in local Docker stack**: nginx's default 4 KB `proxy_buffer_size` was too small for the `/api/auth/callback` response, which sets large `Set-Cookie` headers containing JWT access/id/refresh tokens. Increased `proxy_buffer_size` and `proxy_buffers` to 32 KB in `deploy/nginx.conf`.

## [1.20.1] - 2026-03-24

### Fixed
- **Production deploy health check**: replaced fixed `sleep 10` with a 5 s × 12 retry loop (up to 60 s total). The API container starts quickly but OIDC discovery and database migrations take 5–15 s; the fixed sleep was not sufficient, causing false-negative deploy failures even when the deployment itself succeeded.

## [1.20.0] - 2026-03-23

### Added
- **Local development workflow**: `docker-compose.yml` now supports a fully self-contained local stack with one command:
  `docker compose -f deploy/docker-compose.yml --env-file deploy/.env.local up --build`
- **`minio-init` service**: auto-creates the `ember-trove` S3 bucket on first boot so attachment uploads work without any manual MinIO setup.
- **`deploy/.env.local.example`**: committed template documenting the three variables that need real values (`OIDC_CLIENT_SECRET`, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`).
- **Cognito localhost callback**: registered `http://localhost:8003/api/auth/callback` and `http://localhost:8003` as allowed redirect/logout URLs so Cognito OIDC authentication works in the local Docker stack.

### Fixed
- **`API_EXTERNAL_URL` for local dev**: corrected from `:3003` (direct API port) to `:8003` (nginx proxy) so OIDC redirect URIs match the registered Cognito callback.
- **`cargo audit` paste warning silenced**: `RUSTSEC-2024-0436` (`paste` unmaintained, warning-level only via Leptos transitive dep) added to ignore list — Leptos owns that upgrade path.
- **`tar` 0.4.45 in `Cargo.lock`**: carried forward from v1.19.1 patch.

## [1.19.3] - 2026-03-23

### Fixed
- **Deploy concurrency guard**: added `concurrency: group: production-deploy, cancel-in-progress: true` to `release.yml` so rapid successive tag pushes no longer pile up concurrent Docker builds on the Lightsail VM.

## [1.19.2] - 2026-03-23

### Fixed
- **Production deploy timeout extended to 60 minutes**: Rust rebuild on a cold Lightsail VM regularly exceeded the previous 30-minute SSH timeout, causing deploy failures even when the build was progressing normally.

## [1.19.1] - 2026-03-23

### Fixed
- **Patched `tar` 0.4.44→0.4.45** (RUSTSEC-2026-0067: `unpack_in` symlink chmod; RUSTSEC-2026-0068: PAX size header parsing — both medium severity).

## [1.19.0] - 2026-03-23

### Added
- **`cargo audit` job in CI**: scans `Cargo.lock` against the RustSec advisory database on every push; blocks merges when fixable vulnerabilities are present.
- **Migration validation job in CI**: runs `sqlx migrate run` against an ephemeral Postgres 16 service container on every push to catch SQL errors before deploy.
- **Docker build validation job in CI**: builds both `api` and `ui` images (no push) using GitHub Actions layer cache to catch `Dockerfile` errors in CI.
- **Automated production deploy in `release.yml`**: pushing a version tag now SSHs into the Lightsail server, rebuilds images, restarts services, and verifies health — controlled by the `DEPLOY_ENABLED` repository variable.

### Fixed
- **`release.yml` no longer fails on every branch push**: the `secrets` context is not valid in job-level `if` conditions; switched to `vars.DEPLOY_ENABLED` (repository variables are allowed at job level).
- **"Add to Favorites" dialog now centers on the full screen**: Tailwind's `translate-x-0` left a `transform: translateX(0)` on the sidebar even on desktop, creating a CSS stacking context that trapped `position: fixed` overlays inside the sidebar bounds. Added `md:transform-none` to remove the transform at the desktop breakpoint; mobile slide animation is unaffected.
- **Patched `aws-lc-sys` 0.38→0.39** (RUSTSEC-2026-0048/0044, high severity) and **`rustls-webpki` 0.103.9→0.103.10** (RUSTSEC-2026-0049).

### Changed
- **Rust toolchain pinned to 1.92** via `rust-toolchain.toml` for reproducible CI builds (AWS SDK requires ≥ 1.91.1).
- **GitHub Actions opted into Node.js 24** via `FORCE_JAVASCRIPT_ACTIONS_TO_NODE24: true`; removes deprecation warnings ahead of GitHub's June 2026 forced migration.

## [1.18.0] - 2026-03-22

### Fixed
- **PKCE (S256) added to OIDC login flow**: Cognito app clients created after November 2024 silently reject token exchanges without PKCE (`invalid_grant`). Login now generates a `code_verifier` (32 random bytes, URL-safe base64), derives `code_challenge = BASE64URL(SHA256(verifier))`, and stores the verifier in a `SameSite=Lax; HttpOnly; Secure; path=/api/auth/callback` cookie consumed once in the callback handler.
- **Blank page after login on production**: Two root causes resolved:
  - CSP `script-src` was missing `'unsafe-inline'`, which silently blocked Trunk's inline `<script type="module">` bootstrap. Added `'unsafe-inline'` to `nginx.prod.conf`.
  - `WebAssembly.instantiateStreaming` hung indefinitely on the nginx reverse-proxy + preload-hints configuration. Added a regular (non-module) `<script>` patch to `ui/index.html` that replaces `instantiateStreaming` with an `arrayBuffer()` fallback before Trunk's module bootstrap runs.

## [1.17.0] - 2026-03-22

### Added
- **`version` and `timestamp` fields on `GET /health`**: health response now includes the running binary version and a UTC timestamp, enabling CI/CD pipelines to verify the deployed version without admin credentials.
- **30-second request timeout**: all API requests now return `408 Request Timeout` if processing exceeds 30 seconds, preventing hung connections under load.
- **`X-Request-Id` middleware**: every response carries a `X-Request-Id` UUID header (generated server-side if not provided by the client) for distributed tracing and log correlation. Header is exposed in CORS so browser clients can read it.

### Changed
- Updated `tower-http` workspace dependency to enable `timeout`, `request-id`, and `propagate-header` features.
- Stale doc comment in `AuthClaims.roles` updated to reference Cognito groups instead of Keycloak realm roles.

## [1.16.0] - 2026-03-21

### Added
- **Unit test coverage**: 27 tests total (up from 9).
  - `common::admin` — 8 tests for `AdminUser::display_name()` and `CreateAdminUserRequest` validation.
  - `common::auth` — 4 tests for `UserInfo::from(AuthClaims)`, serde round-trip, and `#[serde(default)]` on `roles`.
  - `api::wikilink` — 7 edge-case tests (whitespace trimming, empty targets, pipe with empty target, duplicates, adjacent links).

## [1.15.0] - 2026-03-21

### Added
- **Operational metrics endpoint**: `GET /api/metrics` (admin-only) returns a JSON snapshot for monitoring:
  - `version` — API binary version.
  - `uptime_secs` — process uptime since last restart.
  - `db.pool_size` / `db.pool_idle` — PostgreSQL connection pool utilisation.
  - `counts.*` — row counts for `nodes`, `edges`, `tags`, `notes`, `tasks`, `attachments`, `user_favorites`.
- `AppState` now records `started_at: Instant` for uptime tracking.

### Fixed
- Removed unused `post` import from `api/src/routes/favorites.rs`.

## [1.14.0] - 2026-03-21

### Changed
- **Admin user management migrated to Amazon Cognito**: replaced Keycloak Admin REST API client (`keycloak.rs`) with `CognitoAdminClient` (`cognito.rs`) backed by the AWS SDK.
  - All admin endpoints (`GET/POST /api/admin/users`, `DELETE /api/admin/users/{id}`, `PUT /api/admin/users/{id}/roles`, `GET /api/admin/users/roles`) now operate against the Cognito User Pool.
  - Users are identified by email; Cognito groups replace Keycloak realm roles.
  - `CreateAdminUserRequest` no longer requires a separate `username` field — email is used as the Cognito username.
  - Welcome email uses Cognito's built-in `AdminCreateUser` invite flow.
  - Dead `api/src/admin/keycloak.rs` removed.

## [1.13.0] - 2026-03-21

### Added
- **Automated backup script** (`deploy/backup.sh`): streams `pg_dump` output through gzip and uploads directly to S3-compatible object storage in a single pipeline.
  - `list` subcommand shows all stored backups.
  - `restore <file>` subcommand streams a backup from S3 back into PostgreSQL.
  - Auto-prunes oldest backups once count exceeds `BACKUP_RETAIN` (default 30).
  - Reads `deploy/.env.prod` automatically; all vars overridable via environment.
  - Supports custom `S3_ENDPOINT` for MinIO/Lightsail Object Storage.
  - Cron example: `0 2 * * * /home/ubuntu/ember-trove/deploy/backup.sh >> /var/log/ember-backup.log 2>&1`

## [1.12.0] - 2026-03-21

### Added
- **Graph type-filter**: each node type in the legend is now a clickable toggle. Clicking hides/shows all nodes of that type (dims to 40% with a "hidden" badge). Edges are automatically hidden when either endpoint type is filtered out.
- **Graph "Fit" button**: toolbar button (top-right of graph view) resets pan and zoom to the default view, bringing all nodes back into frame.

## [1.11.0] - 2026-03-21

### Added
- **Inline attachment preview**: images (any `image/*` type) and PDFs render inline inside the Attachments panel via a toggle eye-icon button.
  - Images: `<img>` with `max-h-96 object-contain` — respects aspect ratio, fits any width.
  - PDFs: `<iframe>` at 500 px height for in-page browsing.
  - Download and delete buttons remain visible for all attachment types.

### Fixed
- Clippy `collapsible_if` warnings in `favorites_section` resolved.
- "Favorites" section header in dark mode uses `stone-400` for better legibility.

## [1.10.0] - 2026-03-21

### Added
- **Sidebar Favorites**: pin any internal node or external URL to the sidebar for one-click access.
  - Favorites section sits between the search bar and "All Nodes", visible in both expanded and collapsed sidebar modes.
  - Add favorites via an in-modal picker: "Internal Node" tab (live search + select) or "External URL" tab (URL + label inputs).
  - Node favorites navigate to the node's detail view on click; URL favorites open in a new browser tab.
  - Reorder favorites with up/down arrow buttons (visible on hover).
  - Remove any favorite with the trash icon (visible on hover).
  - Favorites are user-scoped and persisted in PostgreSQL (`user_favorites` table, migration `009_favorites.sql`).
  - New API endpoints: `GET /api/favorites`, `POST /api/favorites`, `DELETE /api/favorites/{id}`, `PATCH /api/favorites/reorder`.

## [1.9.2] - 2026-03-19

### Fixed
- **Username display**: sidebar now falls back to `email` before `sub` UUID when the identity provider does not populate the `name` claim (Cognito default behaviour).
- **Cognito logout loop**: logout handler now redirects through Cognito's `end_session_endpoint` with `logout_uri`, clearing the Cognito SSO session cookie so the browser lands on the login page instead of immediately re-authenticating.
- **nginx proxy buffer**: raised `proxy_buffer_size` to 128 KB in `nginx.prod.conf` to accommodate large JWT `Set-Cookie` headers that exceeded the default 4 KB buffer and caused `502 Bad Gateway` on `/api/auth/callback`.

## [1.9.1] - 2026-03-19

### Added
- **Production AWS stack**: `deploy/docker-compose.prod.yml` — four-service compose (postgres, api, ui, nginx proxy) with `COOKIE_SECURE=true` and Cognito / Lightsail Object Storage environment variables.
- **Production nginx config**: `deploy/nginx.prod.conf` — TLS termination (Let's Encrypt), HSTS header, ACME challenge passthrough, and generous proxy buffers for JWT headers.
- **Env template**: `deploy/.env.prod.template` with documented placeholders for all production secrets.
- **AWS deployment guide**: `docs/deploy-aws.md` — step-by-step guide covering Lightsail, Route 53, Cognito, Object Storage, IAM, Certbot, and auto-renewal.

### Changed
- Replaced Keycloak with **Amazon Cognito** as the production identity provider. Local development continues to use Keycloak via `docker-compose.yml`.

## [1.9.0] - 2026-03-18

### Added
- **JWT expiry redirect**: `parse_json` helper now redirects to the login page when both the access token and refresh token are expired, instead of looping on 401.
- **Single-user mode**: node list, tag list, and notes feed return all data regardless of `owner_id`; any authenticated user can add notes to any node.
- **Mobile-responsive layout**: hamburger top bar on narrow viewports; sidebar slides in as a full-height overlay with a backdrop dismiss.

## [1.8.0] - 2026-03-18

### Added
- **Backchannel logout**: Keycloak logout now revokes the refresh token server-side via the OIDC revocation endpoint, preventing token reuse after sign-out.
- **Full-system backup**: admin-only `GET /api/admin/backup` streams the entire database as NDJSON; `POST /api/admin/restore` replays it with a preview/confirm wizard in the UI.
- **Streaming download**: backup endpoint streams response bytes directly from the database without buffering the full payload in memory.

### Fixed
- Search placeholder no longer shows stale text after clearing the search input.
- Logout correctly terminates the Keycloak SSO session via `end_session_endpoint` redirect.
- JWT `aud` claim made optional; Keycloak audience mapper configured in realm export.
- 401 reload loop: app children are lazily instantiated so a failed token refresh does not trigger an infinite reload cycle.

## [1.7.0] - 2026-03-17

### Added
- **Backup / restore UI**: admin panel with a multi-step preview/confirm wizard for full-system backup and restore.
- **Task sync**: task toggle is propagated across My Day and NodeView via a shared `TaskRefresh` context signal.

### Fixed
- Session cookies cleared with correct path on logout.
- `end_session_endpoint` rewritten with `OIDC_EXTERNAL_URL` so the browser receives a browser-reachable Keycloak URL.
- Post-logout redirect URI added to Keycloak client config.

## [1.6.0] - 2026-03-17

### Added
- **Extended search**: full-text and fuzzy search now covers notes and task text in addition to node titles and bodies.

## [1.5.0] - 2026-03-17

### Added
- Collapsible panels in NodeView.
- Dashboard sidebar item renamed for clarity.

### Fixed
- Notes feed expands to full available width.
- My Day and Dashboard empty states are vertically and horizontally centred.

## [1.4.0] - 2026-03-17

### Added
- **Notes**: per-node append-only timestamped notes with a global feed view (`/api/notes/feed`).

## [1.3.0] - 2026-03-17

### Added
- **Tasks**: per-node task lists with create / toggle / delete / My Day scheduling (`/api/nodes/{id}/tasks`).
- **My Day view**: aggregated view of all tasks scheduled for today with focus-date planning.
- **Project Dashboard**: task counts and status summary for Project-type nodes.
- **Node templates**: pre-filled Markdown templates for each node type (article, project, area, resource, reference).

## [1.2.0] - 2026-03-17

### Added
- Quick-capture FAB: floating amber button (bottom-right) opens a modal for rapid node creation with title, type, and optional notes fields; Ctrl+Enter to save, Esc to cancel; navigates to new NodeDetail on success.

### Changed
- **Ember warm theme**: replaced all cool-gray tones with Tailwind `stone` palette and blue accents with `amber`/`orange`, delivering a warm "winter fire" aesthetic consistent across both light and dark modes.
  - Light mode: `stone-50` parchment background, `stone-900` text, `amber-600` primary actions.
  - Dark mode: `stone-950` near-black background, `stone-100` text, `amber-400` links and accents.
  - Graph edges: References use `amber-600`, WikiLinks use `orange-400`.
  - Keycloak login theme updated to match warm ember palette.

## [1.1.0] - 2026-03-17

### Added
- Keycloak login theme: CSS-only dark theme matching app palette.
- Wiki-link `[[title]]` syntax: auto edge creation, UI autocomplete, click navigation, unresolved strikethrough.
- CI/CD: `.github/workflows/ci.yml` (cargo check/clippy/test + WASM job) and `.github/workflows/release.yml` (cargo-dist cross-platform binaries).
- User management UI + Keycloak admin integration.

## [1.0.0] - 2026-03-17

### Added
- Initial production release.
- All 8 implementation phases complete: workspace skeleton, OIDC auth, Node CRUD + Markdown editor, knowledge graph (edges + tags), full-text/fuzzy search, attachments + S3, per-node permissions, Docker multi-stage + K8s deployment.
