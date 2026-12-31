# Ember Trove — Roadmap & Architecture Decisions

Living document: current state, backlog, and the decisions behind the architecture.
Keep it current as part of each change (see `POLICY.md` §10).

## Current state (2026-12-21)

v4.3.0 is live. The ontology rewrite (#204, S0 to S13) and the readiness
slices (prep, Agenda, waiting on, debrief, park with a handover, weekly
review) are built. Work now follows issues from daily use. No issue is
open; tower-http 0.7 (#101, closed) waits on reqwest;
Dependabot ignores it until then.

- **Tokens delete a task** (unreleased, #572; no migration): the new
  `tasks:delete` scope, implied by no other. Restore stays closed.
- **Tokens remove a link** (v4.14.0, 2026-12-30, PRs #568, #569; no
  migration): the new `edges:delete` scope, implied by no other. The same
  release takes the five waiting Dependabot updates.
- **Saved versions can be deleted** (v4.11.0, 2026-12-26; owner decision; no
  migration): one, or all the old ones, by the node's owner, in the app or
  with the new `versions:delete` scope. The reason: a password cleaned out of
  a body stayed readable in Versions.
- **Old tokens have their own group** (v4.10.0, 2026-12-24, PR #546; owner
  request; no migration): active first, "Expired and revoked" below.
- **The tokens page leads with the list** (v4.9.0, 2026-12-24, PRs #543,
  #544; owner request; no migration): the create form opens from "New
  token". `scripts/save-token.sh` saves a token to a Mac's Keychain
  (`save-token codex` for Codex's).
- **Tokens publish a node** (v4.8.0, 2026-12-24, PR #539; owner decision;
  no migration): `nodes:publish` beside `nodes:write` lets a token set
  Draft or Published, an archived node included. Archiving stays in the
  app. A token gains it only at a renewal.
- **v4.6.0 shipped 2026-12-23** (PRs #532, #533; migration 083, after a
  Lightsail snapshot). Tokens delete and correct any of their owner's notes
  (owner decisions, 2026-12-23): the new `notes:delete` scope, and
  `notes:edit` without its "written with a token" limit. The owner writes
  through an assistant, so the mark says how, not whose. No page showed the
  trash until the entry below.
- **Deleted notes** (v4.7.0, 2026-12-23, PR #536; owner decision; no
  migration; with ammonia 4.2.7 for RUSTSEC-2026-0716):
  `/notes/trash` lists a person's own deleted notes and restores them, and
  History says when a note was deleted or brought back. Notes only: a
  deleted task or capture has its Undo toast and no page.
- **A note's own date** (v4.6.0, PR #532; owner decision 2026-12-23;
  migration 083, backup format 29). `node_notes.dated_at` is
  the date an author gives a note; its place is `Note::at()`. It reverses
  ONTOLOGY §9.2's "their timestamp is not [editable]"; `created_at` is
  kept and shown ("added"). Known
  effect: a note filed before the last event is not in the prep sheet's
  "what changed since", which goes by the same date.

- **v4.4.0 shipped 2026-12-22** (PRs #521, #523, #524; no migration):
  the usage report over time on Admin → Usage; the Agenda lists a task
  due today (it vanished on its due date) and says when it has nothing;
  and (#520, owner decision 2026-12-21) the
  `notes:edit` token scope. A token corrects the text of a token-written
  note at the version it read; never a typed note, a colour or a delete;
  no copy of the replaced words is kept.

- **v4.3.0 shipped 2026-12-21** (PR #522; no migration): usage counts
  for work done through the API. Token calls are counted by route (every
  one was `closed` in production: the `/api` prefix), what a token did is
  counted under the app's own action names (`token_action:<action>`) and
  shown beside the app's count, and the review, the prep sheet, Vaults,
  parking, the debrief, waiting-on and decisions get names. Counts from
  before it hold none of this. The usage report over time (weeks, rhythm,
  features by purpose; `common::usage_report`) followed on 2026-12-21,
  from the same counts: nothing new is stored (shipped in 4.4.0).

- **v4.5.1 shipped 2026-12-22** (PRs #526 to #528; no migration; owner
  decisions of the day, "reliable over fast"): the Release workflow waits
  for CI on the tagged commit before it publishes or deploys anything
  (`scripts/wait-for-ci.sh`); CI lints the shell scripts and workflows
  (`scripts/lint-scripts.sh`); every image is `tag@sha256`. Production's
  Postgres had run the 2026-02 image (16.13); this deploy recreated it.
  **To check by 2027-01-05:** Dependabot opens digest PRs for the compose
  images (proxy, Postgres). If not, those pins need another way.

- **v4.5.0 shipped 2026-12-22** (PR #525; no migration; owner decisions
  of the day): the Agenda is My Day's one list of what to do next. It
  replaced the Today/Focus zone and the Overdue section: Overdue first,
  then Today (tasks marked for today whatever their date, due today,
  events), then three working days ahead, with full task rows.
  Decisions stay pinned; the Backlog holds the rest.

- **v4.2.0 shipped 2026-12-19** (PR #518, #517; no migration): the
  `files:delete` token scope (its Activity line written with the delete
  or the delete not made), `nodes:rename` beside `nodes:write` (the old
  title kept in a `renamed` line, in the rename's transaction), and a
  token's upload limit raised to the app's 50 MB.

- **v4.1.0 shipped 2026-12-19** (PR #509, #507; no migration): the
  `tags:write` token scope (create, attach, detach; never rename or
  delete), a node's link count on its own read, a tag comes off a node
  only for its owner or the node's owner, and an account holds at most
  1,000 tags. #517 (`files:delete`, `nodes:rename`, a token's upload
  limit to 50 MB) is decided and with the issue monitor.
- **v4.0.2 shipped 2026-12-19** (PRs #504 to #513; no migration):
  workflow housekeeping. The macOS workflow, a duplicate cert workflow and
  the cargo-dist setup are gone; CI jobs have time limits and replaced PR
  runs are cancelled; each release job has only the permissions it uses;
  Dependabot watches the images and Playwright; dependency updates.
- **v4.0.1 shipped 2026-12-17** (PRs #500 to #502; no migration):
  dependency updates and a merge test that no longer depends on timing.
- **v4.0.0 shipped 2026-12-17** (PR #499; no migration): sqlx 0.9.1. Major
  for the stricter `verify-*` below; the app itself is unchanged. Decision:
  TLS by `tls-rustls-aws-lc-rs-native-roots`, so one TLS stack and no
  OpenSSL, with the host's CA store kept (`tls-rustls-aws-lc-rs` alone
  trusts a built-in list and would break a private CA installed on the
  host). Checked against 0.8.6 side by side: every `sslmode` with and
  without TLS on the server (rustls refuses a self-signed CA certificate
  served as the server's own under `verify-*`; OpenSSL did not: accepted,
  it fails closed and production has no TLS inside its Compose network),
  and 82 migrations with the same checksums
  both ways round, so the image before it can start on the database after
  it. `repo::pool_options`' transaction check stays, though sqlx 0.9 fixes
  the leak it was written for.
- **v3.78.0 shipped 2026-12-16** (#494, PR #495; no migration): token
  scopes `people:details` (one person's whole card) and `people:edit`
  (`PATCH /people/{id}`, only the fields it names, at a required version).
- **v3.77.0 shipped 2026-12-16** (PR #493; no migration): a failed upload
  says which file and why; a file over 50 MB is not sent.
- **v3.76.0 shipped 2026-12-15** (#485, #487, #488; no migration): the
  bell and the weekly review leave out the tasks of parked and closed
  Projects (`MyDayTask::set_aside`); a token's row says what it can't do;
  debriefs and "No debrief needed" with `events:write`; `files:read` and
  `files:write`, 10 MB for a token. Skipped by the owner: jump moves in
  Focus.
- **v3.75.0 shipped 2026-12-15** (#481, #482; no migration): Renew can
  change a token's scopes, the only way to; the Agenda's Today lists
  everything in My Day.
- **v3.74.0 shipped 2026-12-14** (#472, #473, #478; no migration): Move to
  top and bottom in Favorites, `favorites:write`, and a parked Project's
  tasks in a closed fold on My Day.
- **v3.73.0 shipped 2026-12-14** (#470): Admin → Usage counts token calls
  by route and outcome, with no token named.
- **v3.72.0 shipped 2026-12-13** (#465): a token parks, re-opens and, with
  `projects:close`, closes a Project.
- **v3.71.0 shipped 2026-12-13** (#467; migrations 081 and 082, backup
  format 28): decisions on My Day, tasks on the Agenda's later days, the
  undated sweep in the review, a suggested due date.

- **Readiness, slice 5: the debrief** (#457; no migration, no backup
  change). `POST /nodes/{id}/debrief` writes the Brief, a note and the
  tasks in one transaction through the shared helpers
  (`brief::save_on`, `note::insert_note`, `task::insert_task`,
  `task_waiting::set_on`). Owner decisions of 2026-12-09: one save for
  everything; "they owe" waits since the call's day; the Brief block is
  optional and closed.
- **The weekly review, slice 3** (#460, D6; migration 080). The bell's
  `WeeklyReview` item (`notification::weekly_review`, keyed by the
  week's Monday so "Reviewed" lasts the week) from the reader's review
  day (`review_settings`, Friday by default) to Sunday; the Review page
  chooses the day and dismisses it. #460 is complete.
- **The weekly review, slice 2** (#460; migration 079, backup 27).
  `node_notes.debrief_of` (set by the debrief route), `review_marks`
  (per reader, screen state), `ListedEvent.debriefed` /
  `no_debrief_needed` on every event answer, and the Review page's
  "Calls not debriefed" (`common::review::calls_to_debrief`). Slice 3
  (the Friday nudge) is left.
- **The weekly review, slice 1** (#460; no migration, no route). A page
  over reads that exist (`/tasks/all`, `/events`, `/dashboard/quiet`);
  rules in `common::review`. Owner decisions of 2026-12-09 (D1 to D7)
  are in the issue. Slice 2 (calls not debriefed: migration 079,
  `node_notes.debrief_of`, `review_marks`) and slice 3 (the Friday
  nudge) follow.

- **Readiness, slice 2: who a Waiting task waits on** (#455; migration
  078, backup 26). Its own table `task_waiting`; a party of the setter's
  own (person or company), named by the mentions rule; the day stamped
  with the reader's today on becoming Waiting, editable; no backfill.
  Owner decisions of 2026-12-09: reuse tasks, person or company, auto
  and editable.
- **Readiness, slice 4: the Agenda on My Day** (#453; no migration, no
  route). Every event in today plus two working days (owner-approved
  recommendations of 2026-12-09), Prep on a Project's. `node_kind` on
  `ListedEvent`. Calls are recorded by Muse with `events:write`.
- **Readiness, slice 3: the prep sheet** (#449; no migration, no route).
  A view over the Project page's own reads; rules in `common::prep`.
  "Since" is the last occurred event, else 30 days (owner-approved
  recommendations of 2026-12-09). Slice 2 (#455) gave "They owe" a real
  party and day.
- **Readiness, slice 1: parking with a handover, and the quiet review**
  (#443; migration 077, no backup change). The handover note is the Brief;
  quiet is 60 days with no touch (`common::quiet`, decided in Rust);
  "Keep active" is `project_review_kept` (screen state, purged, not backed
  up). Owner decisions of 2026-12-08 in the issue.
- **Mentions everywhere a person writes** (#426; v3.61.0 task titles, migration 075;
  v3.62.0 Briefs, migration 076, backup format 25; v3.63.0 captures and templates,
  no table). Shared texts keep rows under S9's rules (`task_mentions`,
  `brief_mentions`); owner-only texts are named from the reader's own People on
  each answer (`own_names`). Template writes became owner-only (no admin bypass).
  Captures are not in "Mentioned in".
- **API tokens, stage 1** (v3.49.0 shipped 2026-12-06; #412; migration 068; owner
  decisions of 2026-12-05 in the issue, review comment of 2026-12-06):
  read-only `nodes:read`, the API tokens page, revoke and revoke all.
- **API tokens, stage 2** (v3.50.0 shipped 2026-12-06; #412; migration 069): `notes:write`
  adds notes only (no edit, delete or restore), marked "via API token"
  in History, the name told to the author alone.
- **API tokens, stage 3** (v3.51.0 shipped 2026-12-06; #412; migration 070; owner decision of
  2026-12-06 relayed on the issue): `nodes:write` saves a body (with a
  required `expected_updated_at`, nothing else in the request) or a
  Brief; old body in Versions, old Brief in History, both marked.
  **Next:** `nodes:delete` stays unbuilt and off until the owner asks.
- **API tokens, renew and self-check** (v3.52.0 shipped 2026-12-06; #412; Muse's friction report of
  2026-12-06): Renew on the page (one step, same name/note/scopes, old revoked)
  and `GET /api/tokens/current` for a token's own expiry. No migration.
- **API tokens, `people:read`** (v3.53.0 shipped 2026-12-06; #412; owner decision of 2026-12-06,
  relayed by Muse, shape confirmed in chat: a separate scope, matching
  fields only): the People directory for a token. No migration.
- **API tokens, `tasks:write`** (v3.54.0 shipped 2026-12-06; #412; owner decision of 2026-12-06
  in chat): create and update tasks, never delete. No migration.
- **API tokens, the create scopes** (v3.54.0 shipped 2026-12-06; #412; owner decision of
  2026-12-06 in chat): `nodes:create`, `edges:write`, `people:write`,
  `events:read`, `events:write`; create only. No migration.
- **Search reads the last word as a prefix** (v3.55.0 shipped 2026-12-06; #420): typeahead
  in full-text search, and the header search says No results. No migration.
- **Owner grants again** (v3.55.0 shipped 2026-12-06; #412 friction entry 5; migration 071):
  35 nodes lacked their owner's grant; a restore now adds them too.
- **Errors are JSON everywhere** (v3.56.0 shipped 2026-12-06; #412): extractor and
  rate-limiter refusals say why as `{"error": …}`; README names a task's fields. No migration.
- **Recent is the account's** (v3.57.0 shipped 2026-12-06; #422): `recent_nodes`
  (migration 072), the same list on every device with current titles; the
  browser's old list is seeded once. Owner only, no token, not backed up.
- **Vault references, part A** (#417; shipped in 3.58.0): `[name](vault:slug)`, a lock
  chip with no address (the reader's registry decides where a click goes),
  presets only, insert form, export as `Vault: "name"`, Data health
  (malformed + convert). No migration.
- **Vault references, part B** (#417; shipped in 3.59.0): an account's own vaults
  (`vault_providers`, migration 073; `/vaults` page and API; backup format
  23; purged with the account). Every reader's own registry decides chips,
  clicks, conversion, "unknown" and the export.
- **Notifications** (#433): the bell. Worked out on read for the
  browser's day (no sweep: Trove stores no time zone); only marks are
  stored (`notification_marks`, migration 074, 30 days, purged, not backed
  up). Deferred: notifications about other people's actions, email/push.
- **Be ready when a quiet customer project returns** (brainstorm of
  2026-12-06): prep → call → debrief → park. Approved on 2026-12-08 and
  built as the readiness slices above.
- **v3.48.0 shipped: usage counters** (PR #411; migration 067; owner decision of
  2026-12-05: anonymous is fine). Pages by route, steps between pages
  and a short list of actions, per day, no account. Admin → Usage. The
  question it should answer over time: does the journal-and-people use
  move towards planning (My Day, Plan, Focus, tasks put in a day)?
- **v3.38.0 shipped: S11a, Events** (#379, PRs #380, #381 and #382;
  ONTOLOGY §10, §11, §14; owner decisions of 2026-11-30: an event
  follows its node and one on no node is its author's alone; at most
  one Project or Area, plus the owner's People; a day and an optional
  time as written; occurred = its day has passed; its own sidebar
  entry). Migrations 062 (`events`) and 063 (`event_people`),
  `common::event`, `repo/event.rs`, the routes, the capture
  destination, the purge, the merge tool, backup format 20; the Events
  page, the Events section on a Project and an Area, occurred events in
  History, people on an event (each account's own). **Next:** S11b
  (calendar view). Rules: "Events" in `.claude/rules/api.md` and
  `.claude/rules/leptos.md`.
- **v3.47.1 shipped: security review of 3.43 to 3.47** (PR #410;
  2026-12-05): two independent reviews, no high or medium findings.
  `DataKey::open` wipes its buffer, `reseal` also matches the place,
  `every_page` keeps each id once and the dashboard pages by title.
- **v3.47.0 shipped: three follow-ups** (PRs #407, #408, #409;
  2026-12-05): a shared editor can add a note from the node page
  (`ViewedNode.may_edit`); the dashboard reads every page of projects
  (`repo::node::every_page`, past the list's 200 cap); the Calendar's
  tasks follow their node like its events (`owned_or_granted`). History
  paging decided against for now (see S6d's entry). No migration.
- **v3.46.0 shipped: the deletion preview counts waiting tasks** (PR #406;
  2026-12-05): `NodeDeletionPreview.waited_on`, links from tasks still to
  do on other nodes to the node's tasks, per reader (`shown_to`). Closes
  S5d's "not counted in the node deletion preview".
- **v3.45.0 shipped: a person's events** (PR #405; 2026-12-05): `GET /people/{id}/events` and the
  person page's Events section (`PersonEvents`). Closes S11a's "a
  person's page does not list the events they are named on".
- **v3.44.0 shipped: data key rotation** (PR #404; 2026-12-05): `DATA_KEY_PREVIOUS` reads during a
  rotation, `ember-trove-api data-key rotate` / `status` (`key_rotation`),
  README "Rotating the data key". No migration. Not done on production:
  rotating there is the owner's call (a new key to keep a copy of).
- **v3.43.2 shipped: dependency updates** (PR #403): jsonwebtoken 12 (stricter header checks), gloo-net 0.8, minor bumps.
- **v3.43.1 shipped: the macOS build is its own daily workflow** (PR #398), so GitHub's macOS capacity no longer reddens CI on a release. Removed 2026-12-19 (owner decision): prod is Linux and the hooks cover the Mac.
- **v3.43.0 shipped: how many automatic backups are kept is a setting** (PR #397; migration 066).
- **Automatic backups kept: a setting** (2026-12-04, owner request): Admin → Backup,
  1 to 100 or the default 10; applied by the next automatic backup.
- **v3.42.5 shipped: the data key is wiped from memory once the cipher holds it** (PR #396).
- **v3.42.4 shipped: chrono replaced by `time`** (PR #395). The 2026-12-03 review list is done.
- **chrono replaced by `time`** (RUSTSEC-2026-0543): `common::when` holds `Timestamp`,
  `TimeOfDay` and the date helpers; the wire format is chrono's, held by its tests.
- **Old typed-text GETs removed** (2026-12-04): the six searches are
  POST only; `GET /people` refuses a `q`. The e2e fixtures post too.
- **v3.42.3 shipped: the GET forms of the six searches are gone** (PR #394): typed text is read from a POST body only.
- **v3.42.2 shipped: typed text in bodies** (PR #393; from the 2026-12-03 review): the six reads
  that took typed text in a query string have POST twins, and the app
  uses them. **Next release:** remove the old GETs (`GET /search`,
  `/people?q=`, `/nodes/lookup`, `/notes/feed`, `…/candidates`,
  `/nodes/resolve-titles`); move the e2e fixtures that still call them
  (`request.get('/api/people?q=…')`, `/api/nodes/lookup?q=…`) first.
  Still left from the review: chrono's unmaintained notice.
- **v3.42.1 shipped: fixes from the security review of v3.17.0..v3.42.0**
  (PR #392; no high findings). Restore writes only what the API would
  (attachment keys, members, links, webhook addresses); the service worker
  keeps no exports or attachment files; no archive values or raw token key
  ids in the logs; images keep no size. No migration. Left: typed text in
  query strings (people, search, lookup, notes feed, dependency picker) to
  POST bodies; chrono's unmaintained notice (a move to `jiff` or `time`).
- **v3.42.0 shipped: S13, the mixed graph** (#390, PR #391; owner decisions of 2026-12-03: the
  caller's own People and Companies only, no admin bypass; tasks still to
  do behind the legend's filter, off by default; dragged places kept per
  account; no mentions). `GraphRepo::list_people`/`list_companies`/
  `list_tasks`/`list_links`/`save_vertex_positions`, `common::graph`
  (`drawn_links`, `drawn_positions`, `drawn_vertices`, `shown_links`),
  `graph_vertices.rs`. Migration 065, backup format 22. The last slice
  of the ontology rewrite (#204).
- **v3.41.0 shipped: S12b, the next milestone on a Project's card** (#388, PR #389; developer's
  decisions by the owner's standing word of 2026-12-01: the page sends
  its own `today`, no day means no milestone, shown on active, parked
  and Focus cards, one line with no task count).
  `EventRepo::next_milestones`, `plan::NextMilestone`, `ReadersDay`.
  No migration, backup format still 21. **Next:** S13 (mixed graph).
- **v3.40.0 shipped: S12, the Project Plan** (#386, PR #387; ONTOLOGY
  §10; owner decisions of 2026-11-30: a timeline of days and no bars,
  the Plan in place of Events on a Project, a Milestone switch in the
  event form, the dashboard card's next milestone left to S12b).
  `common::plan` (pure), `NodePlanSection` over the page's two reads
  (events and tasks; `NodeTasks` is now read once by `NodeView`). No
  migration, no route, backup format still 21. **Next:** S12b (the
  next milestone on the dashboard card), then S13 (mixed graph).
- **v3.39.0 shipped: S11b, the Calendar over events, due dates and
  birthdays** (#383, PRs #384 and #385; ONTOLOGY §11; owner decisions
  of 2026-11-30: a birthday is a month and a day with the year when
  known; the day composer makes a task, an event or a capture; the
  Calendar stays a Tasks tab). Migration 064 (a person's birthday),
  `common::birthday`, `GET /people/birthdays` (owner only), backup
  format 21; `common::calendar`, three reads merged by day in the
  page, `DayComposer`. **Next:** S12 (Project Plan). Left open: the
  calendar's tasks are the caller's own while events follow their node
  (#383); closed 2026-12-05, the tasks follow their node too. Rules: "Birthdays" in `.claude/rules/api.md`, the Calendar
  in `.claude/rules/leptos.md`.
- **v3.37.0 shipped: S10c, Company account numbers** (#376, PRs #377
  and #378; ONTOLOGY §8.1, §14; owner decisions of 2026-11-29: a data
  key of its own in the environment, backups hold the ciphertext,
  account numbers only, no key = feature off). `api/src/data_key.rs`
  (AES-256-GCM, `aws-lc-rs`), migration 061 (`company_accounts`),
  `common::company_account`, `repo/company_account.rs`, the routes,
  backup format 18; the Account numbers section on a company's page
  (applied at once, hidden until shown, never in a draft). `DATA_KEY`
  is set on the server and the owner keeps a copy. Key rotation came
  later (2026-12-05: `DATA_KEY_PREVIOUS`, `data-key rotate`). **Next:** S11a. Rules: "Company account numbers" in
  `.claude/rules/api.md`, "Account numbers" in
  `.claude/rules/leptos.md`.
- **v3.36.0 shipped: S10b, People linked to Companies** (#373, PRs
  #374 and #375; ONTOLOGY §8.1; owner decisions of 2026-11-29: account
  numbers split off into their own slice, several companies per person
  with a title per link, the link replaces the text line, deleting a
  company puts its name back as text). Migration 060
  (`person_companies`, both ends of one owner by composite foreign
  keys), `common::company_link`, `repo/company_link.rs`, the routes,
  the merge tool, backup format 17; the Companies section on a
  person's page, the People section on a company's, "From your People"
  on the Companies page. **Next:** account numbers (encryption, the
  key, backups: owner decisions), then S11a. Rules: "People linked to
  Companies" in `.claude/rules/api.md` and `.claude/rules/leptos.md`.
- **v3.35.0 shipped: S10a, the Company entity** (#368, PRs #369 and
  #370; ONTOLOGY §8, §14; owner decisions of 2026-11-28: the core
  record, backups hold a company in full, the domain warning is keyed
  on the website only, no suggestions from `people.company` until
  S10b). Migration 059, `common::company`, `/api/companies`, backup
  format 16, the purge; `/companies`, `/companies/{id}`, the editor
  with its draft and domain warning, sidebar and palette entries.
  With it: the person-editor fixes of PR #371 and the review leftovers
  of PR #372 (dialogs that give up on a request with no answer, a
  save's answer bound to its opening, no draft offered while its save
  is on its way). Not built, on purpose: companies in the palette's
  search and in global search (nothing of a company is indexed).
  Not covered by a test: the merge and cascade dialogs asked at once,
  and the late-answer paths after a give-up. **Next:** S10b (links
  between people and companies, account numbers, what `people.company`
  becomes). Rules: "Companies" in `.claude/rules/api.md` and
  `.claude/rules/leptos.md`.

- **v3.34.0 shipped: help lines in the Brief editor** (#317, PR #318).
  Pitch says it takes Markdown; Points says one point per line and
  counts what the text will save as. Points also read numbered lists
  and task boxes as markers (`common::brief`). No migration.

- **v3.33.0 shipped: S8c, merge two saved people** (#363, PRs #364
  and #365; ONTOLOGY §7.1, §7.3; owner
  decisions of 2026-11-19). One person is kept, the other's details,
  memberships and mentions move to them, and the other is deleted, in
  one transaction, after the plan is shown (`common::person_merge`,
  `repo/person_merge.rs`, `modals/merge_people.rs`). **No text is
  rewritten:** the old id is an alias (`person_aliases`, migration 058)
  that mention reads and writes go through, and that opens nothing
  else. A person's save now carries the version it was made from.
  Backup format 15. Not built, by decision: an undo, a report of
  leftover mentions, and "Update" for stale labels. A form set aside
  (a kept draft, an Undo, back from the merge dialog) goes back onto
  the person as they are now (`PersonFormDraft::rebased_on`). The four
  low findings left from its reviews (a merge POST that never settles,
  "Couldn't merge" for a failed plan read, a kept draft promised with
  nothing typed, the cascade and merge dialogs both open) were fixed
  with S10a's release. **Next:** S10a
  (the Company entity). Rules: "Merging two people" and "Aliases" in
  `.claude/rules/api.md`, "Merging two people is one dialog" in
  `.claude/rules/leptos.md`.

- **v3.32.0 shipped: S9, mentions of people in text** (#360, PRs #361
  and #362; ONTOLOGY §7.3, §14; owner decisions of 2026-11-18). `@` in a body or a note picks one of your
  People; the text holds `@[name](person:id)`. A mention is real only
  if it has a row (`node_mentions`, `note_mentions`, migration 057),
  made by the account saving the text for its own person. Another
  reader gets the current name and nothing else, while the person's
  owner can still open the node. No lookup by id. Backup format 14.
  The page checks what it rendered: a mention that did not come out as
  its own element shows the text with its raw HTML as words. Nothing
  writes a person's current name into a text: an "Update" for stale
  labels was built and taken out after three reviews (see leptos.md).
  **Next:** S8c (the merge tool: rewrite tokens and move rows; a
  report of leftover tokens; a version on `PUT /people/{id}`; and, if
  wanted, bringing labels up to date on a parser input that is the
  same for every reader). Rules:
  "Mentions of people in text" in `.claude/rules/api.md`, "Mentions of
  people" in `.claude/rules/leptos.md`.

- **v3.31.0 shipped: S8b, what a collision offers** (#357, PRs #358
  and #359; ONTOLOGY §7.1; owner decisions of 2026-11-18). A new person who collides can be added to
  the person who has the address, for review in their editor
  (`common::person_carry`, in the browser, no new route). On a node the
  notice puts that person there with the Role and Note typed. Editing a
  saved person offers opening only. **Next:** S9 (@-mentions), then S8c
  (the merge tool: give `PUT /people/{id}` a version first). Rules:
  "What the notice offers" in `.claude/rules/leptos.md`.

- **v3.30.0 shipped: S8a, email is identity** (#353, PRs #355 and
  #356; ONTOLOGY §7.1; owner decisions of 2026-11-18). A save that adds an address another of the account's
  People lists is refused (409 with those People; no "Save anyway").
  The rule is a database trigger under a lock per account (migration
  056), not a unique index or a `person_emails` table: People who
  already share an address stay editable, and Data health lists them
  (`shared_email`). `email_key` / `person_email_key` is what "the same
  address" means. No backup format change. Later: an index once no
  address is shared. Rules: "Email is identity" in
  `.claude/rules/api.md`; "A refused person save" in
  `.claude/rules/leptos.md`.

- **v3.29.1 shipped: task moves between accounts** (#351, PR #352;
  owner decision 2026-11-18):
  only the owner of the Project a task is on moves it to another
  person's Project (`require_owner_to_move_out`); an editor still moves
  it between Projects of one account. Closes the two gaps the review of
  #349 left: a task kept after a share ends, and the count of hidden
  prerequisites told to its new Project's owner. With it: the proxy's
  access log keeps the path alone, and Postgres logs errors tersely.
  The hidden-home rule stays as it is (same decision). No migration;
  the deploy restarts the database for a few seconds (its command line
  changed), so the VM snapshot is taken first.

- **v3.29.0 shipped: links not shown** (#349, PR #350; ONTOLOGY §14;
  owner decisions of 2026-11-17). Whoever may edit a node is told how many of its links
  lead to a node that neither they nor its owner can see, and may remove
  them together: `ViewedNode.links_not_shown`,
  `DELETE /nodes/{id}/edges/not-shown`, a marker in the page header and
  a line in Connections. Until removed such a link stays a real link.
  The task rule of 3.26.0 gets the same owner half: an editor of a
  shared Project is no longer told of the owner's private
  prerequisites. No migration, no backup change. **Not in it:** a Data
  health entry for nodes with links not shown; any change to who may
  add a link. **Open, with the owner** (from the review): a task moved
  to its editor's own Project tells them the count; the hidden-home
  rule has no owner half. Rules: "Links not shown" in
  `.claude/rules/api.md` and `.claude/rules/leptos.md`.

- **v3.28.0 shipped: S7b, blockers** (#346, PRs #347 and #348;
  ONTOLOGY §6.4, §9.3, §14). Display only: what a node or a task waits
  for, never enforced. Owner decisions (2026-11-17): a blocked Project
  says so on its page and its dashboard and Focus card; the card also
  counts its blocked tasks; a link the source's owner isn't shown gets
  its own release right after. No migration, no backup change, no new
  write path. PR 1 (rules and API): `common::blockers`
  (`satisfies_dependency`, `still_waits`, `is_blocked`, `passes_on`,
  `chain`), `ViewedNode.blocked_by`, `GET /nodes/{id}/blockers`, the
  cards' `blocked_by` and `blocked_tasks`, `TaskDependencies.also`. PR 2
  (the app): the "Blocked" chip on the page and the cards, "Met" or the
  state on "Depends on" rows, "Further down the chain" under them and
  in the task editor. **Next, by the owner's decision:** a node's
  editors are told how many of its links they aren't shown and may
  remove them (the gap described under "Blockers" in
  `.claude/rules/api.md`). **Not in this slice:** a "Blocked" chip in
  the node list or the graph; the calendar's task rows. Rules:
  "Blockers" in `.claude/rules/api.md`; "Blockers on the page" and
  "Never read a `LocalResource` inside a `Memo`" in
  `.claude/rules/leptos.md`.

- **v3.27.1 shipped: "Add Edge" is offered only to someone who may add
  a link** (PR #345; owner decision of 2026-11-17, after the review of
  S7a). Connections showed the add form to every reader, and a viewer
  got the server's refusal. It is offered to the node's owner, an admin,
  or a shared editor: the page reads the reader's own grant when the
  section is opened (`may_add`, `common::permission::holds_editor`);
  unknown or unreadable means not offered. The role comparison is
  `PermissionRole::satisfies` in `common`, used by the API's per-node
  check too. No migration, no route or payload change. Rule: the "Add
  Edge" bullet under "A node's links are read once for its page" in
  `.claude/rules/leptos.md`.

- **v3.27.0 shipped: S7a, reverse indexes** (#342, PRs #343 and #344;
  ONTOLOGY §6.3, §6.5, §14). Owner decisions (2026-11-16): the hand-made
  "derived from an Area" links are filing and are fixed in Data health;
  "Linked Here" folds into Connections. No migration, no backup change.
  PR 1 (rules and API): `common::connections` (every link type and
  direction has one group), `node::is_live`, `EdgeType::removable_by`,
  the links answer with each end's kind and standing and `may_remove`,
  `still_used_by` in the deletion preview (read per reader), no Area as
  a `derived_from` origin, Data health's `DerivedFromArea` rule with
  `FiledRef` and `FilingFix`, the reversed convert. PR 2 (the app):
  `node_connections.rs` (`NodeLinks`, one read of a node's links for the
  page; grouped Connections; "Unlinked Mentions"), the delete warning
  and the archive notice, the Data health fixes and "Fix all". **Not in
  this slice:** blockers (S7b); a "Derived from X" line in the page
  header (wrong on about 80 pages until the old links are fixed); the
  few `references` links that run backwards, the owner's to turn by
  hand. Rules: "Reverse indexes" and "Node deletion preview" in
  `.claude/rules/api.md`; "A node's links are read once for its page" in
  `.claude/rules/leptos.md`.

- **v3.26.1 shipped: a task's webhook events follow its node's rights**
  (PR #341; owner decision of 2026-11-16, after the security review of
  S5d). `task.created`, `task.updated` and `task.deleted` went to the
  hooks of the task's author whatever their rights on its node now; they
  are sent only while the author can still see the node (owns it or
  holds a grant: `dispatch_task_event`, `NodeRepo::visible_titles`). The
  node `dispatch` refuses a task event; `list_active_for_event` reads
  only the receiver's hooks. An admin's hooks follow the same rule
  without the admin role. No migration. **Noted for the owner, not
  changed:** a suspended account's webhooks keep firing, for node events
  too. Rule: the `dispatch_task_event` bullet under "Security rules" in
  `.claude/rules/api.md`.

- **v3.26.0 shipped: S5d, a task can depend on another task** (#338,
  PRs #339 and #340; ONTOLOGY §9.3, §6.4). Owner decisions (2026-11-16):
  build it lean with its UI; a task may depend on any task its person can
  see. Migration 055 (`task_dependencies`, no account column); backup
  format 13; a Lightsail snapshot was taken before the tag. PR 1 (data
  and API): the rules in `common::task_dependency`;
  `repo::task_dependency` (the loop check under an advisory lock with a
  two-second lock timeout, lists cut to what the reader sees, the
  picker's candidates); five routes on `task_router`; `blocked_by` on the
  node's task list and the three feeds. PR 2 (the app): the editor's
  "Blocked by" and "Blocks" lists, the picker and the "Blocked" chip
  (`task_dependencies.rs`). **Changed by the reviews, against the plan:**
  the plan said a prerequisite someone isn't shown could not be removed
  by them. It still decides loop refusals, so an editor could have left
  one in another person's tasks for good. Whoever may edit a task is now
  told how many it has that they aren't shown, and can remove them (the
  hidden-home rule, #228); the limit of 50 counts every link; no webhook
  is sent for a dependency. **Not in this slice:** blockers through a
  chain and node-level blockers (S7b); a chip on the dashboard cards; a
  place for read-only readers to open the list; a count of dependencies
  in a Project's delete confirmation (it would have to be worked out per
  reader); a Data health rule. **Noted for the owner, not changed:**
  someone who may only view a task can make their own tasks wait for
  it. (Task webhooks going to the task's author whatever their rights
  now was noted here too; fixed right after, owner decision of
  2026-11-16: `dispatch_task_event`.) Rules: "Task dependencies" in
  `.claude/rules/api.md` and `.claude/rules/leptos.md`; the picker
  bullet in `.claude/rules/e2e.md`.

- **v3.25.0 shipped: S5c, a task needs a Project** (#335, PRs #336 and
  #337; ONTOLOGY §9.3, §9.1). Migration 054 turned tasks with no node
  into captures and made `node_tasks.node_id` `NOT NULL`; backup format
  still 12; a Lightsail snapshot was taken before the tag. PR 1 (the
  rule): `POST /tasks` without a node and `PATCH` with `node_id: null`
  are 422s decided from the request alone; `GET /tasks/inbox` and Data
  health's `orphan_task` rule are gone; a restore lands a task with no
  node as a capture (`capture::from_nodeless_task`) and the preview says
  so; the service worker's cache is v19. PR 2 (the type follows):
  `Task.node_id: NodeId`, `BackupTask` for what an archive holds, and
  the arms for a task on no node removed (`require_task_editor`,
  `reorder`, `TaskParent::NoProject`, `task_href`). My calls, approved in
  the plan: the capture's text (the title; a due date in front; "Done:"
  or "Cancelled:"); priority and My Day not carried; no format bump.
  **Not in this slice:** a database rule that a task's node is a
  Project. The API refuses it and Data health lists older data; a
  database rule would make a restore of an older archive rewrite tasks
  on an Area or a Reference. **Noted for the owner, not changed:** an
  editor of a shared Project can move a task to a Project only they see.
  Rules: "Task rules", "Captures" and "What a backup holds" in
  `.claude/rules/api.md`; the task-fixture and served-report bullets in
  `.claude/rules/e2e.md`.

- **v3.24.0 shipped: S5b, tasks no longer repeat** (#332, PR #333;
  ONTOLOGY §9, owner ruling 4 of 2026-10-30). Migration 053 drops
  `node_tasks.recurrence` and `recurrence_parent_id`; backup format 12;
  a Lightsail snapshot was taken before the tag. Gone: `RecurrenceRule`,
  `series_effect`, `create_occurrence` / `retract_occurrence`,
  `UpdateTaskRequest.today` and `common::task::local_today`,
  `recurrence_links` in the archive, the Repeat choice and the repeat
  mark. A task that repeated is a one-time task, live or restored from an
  older archive. My calls, approved in the plan: the columns are dropped
  and nothing is kept aside; a tab left open across the release has its
  Repeat pick ignored, not refused; no restore-preview warning; the
  `repeat` glyph stays in the icon font until the next icon change.
  Rules: "Task rules" and "What a backup holds" in
  `.claude/rules/api.md`. A migration's test now stands on the schema
  before it (`apply_migrations` in `pg_tests.rs`).

- **v3.23.0 shipped: S6d, the History facet** (#329, PRs #330 and #331;
  ONTOLOGY §9.2, §10). Migration 052, backup format 11; a Lightsail
  snapshot was taken before the tag. PR 1 (data and API):
  `node_notes.edited_at` (set only when a note's words change; existing
  marks kept by `note::legacy_edited_at`), `ReaderNote` (`may_edit`,
  `may_remove`: the write rules, read for the reader),
  `ActivityAction::is_history` and `GET
  /nodes/{id}/activity?scope=history|audit` (it says in `x-ember-more`
  when there are more), `lifecycle_changed`, `common::history` (the
  merged chronology, pure). PR 2 (UI): `HistoryPanel` replaces the Notes
  section (notes and changes in one keyed list; a change line opens to
  what it holds), Activity asks for the audit scope, "Version History"
  is "Versions", the Notes feed shows the mark and offers Delete by
  `may_remove`. Rules: "History and notes" in `.claude/rules/api.md`,
  and the History bullet in `.claude/rules/leptos.md`. Owner decisions, 2026-11-14: Notes becomes
  History, Versions, Activity is the audit trail only, existing "edited"
  marks kept, publishing and archiving recorded.
  Follow-ups noted, not done: ~~a non-owner editor can't add a note from
  the node page~~ (fixed 2026-12-05, `ViewedNode.may_edit`); History is not
  paged (one node has 123 notes; decided 2026-12-05 not to build yet: the
  section shows five and folds the rest, and the notes read is tens of
  KB. Revisit past ~1,000 notes on one node, with a cursor over the
  merged notes, changes and events); Events join History in S11a.

- **v3.22.0 shipped: S6b and S6c, the cascade** (#326, PRs #327 and
  #328; ONTOLOGY §4.1). No migration, backup format unchanged. PR 1
  (rules and API): `common::cascade` (the plan, one pure function shared
  by the preview and the write), `GET /nodes/{id}/project-state/cascade`,
  the `confirm` token on `PUT /nodes/{id}/project-state` (412 without it
  or when the plan changed), the reopen rule (422), History's
  `cascade_closed` (ids stored, titles resolved for each reader), the
  Data health rule `open_under_closed_project`. PR 2 (UI): the
  confirmation dialog (`modals/cascade_confirm.rs`, one for the app),
  `project_state::declare` asking on a 412, `StillOpenNotice` on a closed
  project's page, Data health's "Close them…" and its state fixes through
  the same dialog. Rules: "The cascade" in `.claude/rules/api.md` and
  `.claude/rules/leptos.md`. Owner decisions, 2026-11-14: the catch-up is
  offered, never automatic; under a closed master a sub-project is
  neither made active nor parked; an open project may be given a closed
  home, and Data health lists it.
  **For the owner to confirm** (ONTOLOGY §15): an active sub-project
  moved under a closed master may still be parked; the cascade does not
  go through a sub-project its actor can't edit, open or closed.
  Known and left: an admin closing someone else's project with no share
  of their own closes it alone, with no dialog; the chip and the notice
  are offered to the owner, not to other editors.

- **v3.21.0 shipped: S6a, project states** (#320, PRs #321 and #322;
  ONTOLOGY §4, §4.1). PR 1
  (data and API): migration 051 (`nodes.project_state`,
  `project_state_at`; each label read once, no label parks),
  `common::project_state`, `PUT /nodes/{id}/project-state`
  (`NodeRepo::set_project_state`: the stamp, the History entry and, on a
  terminal state, the caller's own Focus entry, in one transaction),
  Focus and the dashboard on active projects, the Data health rule
  `label_reads_as_another_state`, backup format 10 (PR #321, merged).
  PR 2 (UI): the state chip on the Project page (`ProjectStateChip`; the
  page owns the state), the dashboard's Parked group and Park / Make
  active buttons, the Projects list's State filter, Data health's fix
  buttons, and My Day's rule (`Task::asks_for_attention`: a task of a
  project that is not active is out of Today and Overdue, and stays in
  the Backlog, marked).
  One release for both, after a Lightsail snapshot. Rules:
  "Project states" in `.claude/rules/api.md`. Owner decisions,
  2026-11-13: parked tasks leave Today and Overdue; a collapsed Parked
  group; un-parking returns a project to Focus; parking a master parks
  only the master.
  **For S6b (the cascade):** S6a lets a project be complete or cancelled
  with open tasks and active sub-projects under it, and migration 051
  closes the projects whose label says so (on production, as counted on
  2026-11-13: 32, none with an open task). S6b
  needs a catch-up: offer the cascade for a project closed before it
  existed. Also open there: "no active child under a closed master"
  (S6c), and whether parking should ever reach sub-projects (owner said
  no for now; production has none).
  Follow-up noted, ~~not done~~ fixed 2026-12-05: the dashboard asked the
  node list for 500 rows and the list caps at 200; it now reads every
  page (`repo::node::every_page`).

- **v3.20.0 shipped: S5a, task states** (#314, PRs #316 and #319;
  ONTOLOGY §9.3). PR 1 (data and API): migrations 049 (`waiting`) and 050 (`in_progress` → open,
  `completed_at`), `TaskStatus` Open / Waiting / Done / Cancelled, backup
  format 9. PR 2 (UI): the state picker (`StatePicker`, on the shared
  `SegmentedRadio`), a Waiting task out of Today and Overdue in My Day
  (`TaskStatus::is_actionable`, `Task::in_my_day`,
  `Task::in_overdue_zone`), the completion date on done tasks. Not
  changed: the Project page still calls its done and cancelled tasks
  "completed". One release for both, after a Lightsail snapshot.
  Rules: "Task rules" in `.claude/rules/api.md`. Owner decisions,
  2026-11-13: the picker's three states; Waiting leaves Today and Overdue;
  **S6a (project states, with parked) comes next**, before S5b to S5d.

- **v3.19.0 shipped: the home chip and the end of the Status scrape** (PR #310; owner
  requests, 2026-11-12). `node_home::HomeChip` shows a node's home in the
  page header and edits it; it shares one refresh counter with
  Connections' `HomeRow`. `ProjectDashboardEntry.status_section`,
  `markdown::extract_section` and the card's Status block are gone: the
  Brief is the project's narrative. The owner removed the Status section
  from the project template.
- **v3.18.1 shipped: the Status sections become Briefs** (PR #309; owner decision
  2026-11-11). `backfill::status_into_brief` runs once at startup:
  a project with a Status section and no Brief gets the section as its
  Brief (`common::brief::status_section`), dated by the node's
  `updated_at`; the old body is in `node_versions`. Production had 70
  such projects (of 128, one owner) on 2026-11-11. Left for the owner:
  drop the Status section from the project template. After that, the
  dashboard's scrape (`extract_section` in `dashboard_entries`,
  `ProjectDashboardEntry.status_section`) and its card block can go.
- **v3.18.1 also: a dashboard card shows the Brief, the Status section and
  the open tasks together** (owner decision 2026-11-11). The Brief no
  longer hides the body's `## Status` section: most projects still have
  that section and no Brief. The owner will drop the Status section from
  the project template once the Briefs are written; the scraping
  (`extract_section` in `dashboard_entries`) can go then.
- **v3.18.0 shipped: Focus** (#282, proposal B; PR #307).
  `project_focus` (migration 048), `/api/focus`, the dashboard's Focus
  section and the toggle on the Project page. Rules in
  `common::project_focus`; see "Focus" in `.claude/rules/api.md`. Backups
  are format 8. Owner decisions at the merge (2026-11-11): a project
  that drops out keeps its entry; archives carry why-lines, as they do
  captures and people. Not done, on purpose: a palette command, suggestions
  (§4.4 of the proposal), the why-line editor on the Project page.
  **For S6:** the terminal state must join
  `common::project_focus::holds_focus` (and the SQL in
  `repo/project_focus.rs::shows`), and the route that closes a project
  must delete the caller's own Focus entry, so re-opening doesn't restore
  it. **Parked is decided** (owner, 2026-11-12; ONTOLOGY §4, §4.1, §15):
  a real, declared, non-terminal state for a project set aside on
  purpose. It is built with the closed state in S6 and joins
  `holds_focus` there. Still to settle in S6's plan, with the owner:
  whether parking a master parks its sub-Projects; how a parked project
  shows on the dashboard, in the node list and in My Day (its tasks);
  whether un-parking shows it in Focus again (an entry that drops out is
  kept, so it would unless the park route deletes it); whether parking is
  a History entry like a status change.
- **v3.17.1 shipped: the Brief leads the Project page** (PR #306), above the body (owner
  decision 2026-11-11; `SectionShell`'s `lead`).
- **v3.17.0 shipped: the Project Brief's UI** (#282, part 2; PR #305). `BriefPanel`
  (`ui/src/components/node_brief.rs`) is the Brief section of a Project
  page; `BriefBody` also renders it on the dashboard card, which falls
  back to the scraped `## Status` section only for a project without a
  Brief. "Move Status section into Brief" is
  `common::brief::move_status_section`. Not done: the stale threshold
  (`STALE_AFTER_DAYS`, 14) as a per-user setting (there is no settings
  page yet), and wiki links inside a Brief (it renders like a note).
  **Focus** (#282, proposal B) is the next piece and has its own PR.
- **v3.17.0 also holds three owner decisions on the audit** (#281; PR #304). A note or
  task follows its node's rights (a revoked share ends the author's
  access to what they wrote there); backups hold no webhook addresses
  (format 7); only an admin's invite creates an account. See "Security
  rules from the 2026-11-10 audit" in `.claude/rules/api.md`. No
  migration. This settles the audit; #281 closes with the release.
- **v3.16.1 shipped: the audit's last fixes that needed no decision**
  (PR #303). By-id routes answer a foreign id like a missing one
  (`permissions::or_missing`); the node list's link count is of visible
  links (`visible_link_counts`); webhook deliveries run in bounded slots.
  No migration.
- **v3.16.0 shipped: the Project Brief's backend and a security audit's
  fixes.**
  - The Brief (#282, part 1; PR #283): `project_briefs` (migration 046),
    `GET/PUT/DELETE /api/nodes/{id}/brief`, History entries, purge and
    backup (format 6). Its UI came in v3.17.0.
  - Security (PR #302; migration 047 `admin_demotions`). The seven
    findings of the 2026-11-09 review could not be recovered, so the code
    was audited again on 2026-11-10 and what that found was fixed: see the
    changelog's Security section and "Security rules from the 2026-11-10
    audit" in `.claude/rules/api.md`. A few lower findings need an owner
    decision first; by the owner's rule they are tracked in the developer
    session, not in this public file.
  - `docs/PERFORMANCE.md` has eight days of production statement
    statistics and a re-ranked list. #262 is closed.
- **v3.15.0 shipped: copy a task's text and the nginx API limit** (#269,
  #258). No migration.
- **v3.14.0 shipped: the full-codebase review's fixes** (#281), in the
  entries marked v3.14.0 below: correctness and conformance, the UI
  section, the docs, the reuse items, plus #257, #259 and the phone-width
  pass of #262. The review's security findings were handled in v3.16.0.
- **The monthly recurrence drift was never fixed, on purpose** (owner
  decision 2026-11-10; #281, 1.9). It went with the feature in S5b
  (v3.24.0): tasks no longer repeat.
- **v3.15.0: copy a task's text** (#269, PR #271): a Copy action on
  each task row.

- **v3.14.0: the delete confirmation counts what goes** (#281, owner
  decision). `GET /nodes/deletion-preview` counts the tasks, notes and
  files of the nodes the caller may delete, and how many are other
  accounts'; `DeleteConfirmModal` takes them as `details`
  (`node_delete_details`) and keeps Delete off until they load. ONTOLOGY
  §3.3 and §6.1 record both review decisions.
- **v3.14.0: review fixes 1.5, 1.12 and 2.1** (#281). Updates
  validate like creates (no blank titles, the body cap on both, a 422 for
  a bad task title); a `wiki_link` can't be deleted by hand
  (`EdgeType::is_machine_owned`); a version restore's snapshot is awaited
  through `snapshot_body`.
- **v3.14.0: review task fixes 1.8, 1.9 (UTC day) and 2.5** (#281).
  One next occurrence per parent, under a row lock; the next occurrence
  counts from the sender's `today`; reorder follows `require_task_editor`.
  The occurrence parts went with recurring tasks in S5b (v3.24.0).
- **v3.14.0: failures are shown** (#281, 1.7 and the dropped errors of
  §5). `LoadError` replaces the empty state after a failed fetch in ten
  views; bulk delete, revoke, link delete and attachment delete report
  failure; attachment delete confirms.
- **v3.14.0: UI robustness** (#281, 1.6, 1.11, the `try_` sweep and
  Suspense to Transition). Post-`.await` and forgotten-timer code uses
  `try_` access in the five flagged components; a late image upload
  settles its placeholder in the saved text; six page boundaries are
  `<Transition>`; draft messages follow `write_edit_draft`'s result.
- **v3.14.0: accessibility basics** (#281, UI section). Row titles are
  buttons, the local graph and calendar days take the keyboard, no
  hover-only controls remain, labels are tied to inputs, inline errors are
  alerts.
- **v3.14.0: one wiki-link scanner** (#281, 3.1 and 1.10).
  `common::wikilink::wikilinks` replaces five hand-written scanners and
  skips code spans and fences.
- **v3.14.0: the icon font and the phone-width pass** (#262).
  `edit_note` is back in the font subset (the scan reads `*icon*`
  helpers; `ui/icon-names.txt` and a test guard it). The node header,
  `PageHeader` and the search toolbar wrap at 375px;
  `mobile_layout.spec.ts` keeps fourteen pages from scrolling sideways.
- **v3.14.0: the node list pages and sorts on the server** (#257), and
  `GET /permissions` filters in SQL (#259). `NodeSort`,
  `node_list_limit` / `node_list_pages` in `common::node`;
  `api::fetch_node_list` in the UI; `PermissionRepo::list_visible`. #258
  (rate limits on reads) had its comment corrected.
- **v3.15.0: nginx's `/api/` limit equals the API's budget** (#258,
  owner decision 2026-11-10): 10 r/s, burst 100. Tests in
  `api/src/routes/mod.rs` read `deploy/nginx.prod.conf` and hold the two
  together, and pin the sign-in zones.
- **v3.14.0: "visible to" and plain text** (#281, 3.2 and 3.4).
  `visible_among_many` for the node list, title list and graph;
  `note::plain_line` for the graph preview. Section 3 of the review is
  closed: 3.6's three parallels were looked at and left (the palette's
  clamping is a behaviour choice; the other two aren't duplicates).
- **v3.14.0: reuse and dead code** (#281, 3.3, 3.5, 3.7).
  `subject_scope` everywhere; `common::task::is_overdue` and
  `Task::in_my_day`; `PRIORITY_RANK` in `repo/task.rs`; `common::quickadd`
  deleted; no file-wide `allow(dead_code)` left in `ui/`.
- **v3.14.0: every top-level view uses `PageHeader` and `EmptyState`**
  (#281, UI section): backup, users, permissions, templates and webhooks
  were the last hand-built headers. The review's UI section is done.
- **v3.13.1 shipped: backup and restore fixes from the full-codebase
  review** (PR #284; #281, findings 1.1 to 1.4). A backup is one `REPEATABLE READ`
  snapshot; attachment files are stored under their attachment's id
  (format 5; formats 3 and 4 still restore); restore replaces the People
  registry; templates, saved searches, editor prefs, webhooks (without
  their signing secrets) and recurrence links are backed up. The rest of
  the review (security items, 1.5 onward) is still to triage. Its two
  owner decisions were made on 2026-11-09 (#281 comments): archived nodes
  stay searchable, and deleting a node keeps the hard delete behind a
  confirmation that counts what is lost (see the entry above).
- **v3.13.0 shipped: room for longer captures** (PR #278). A capture in
  edit spans the whole row, opens fitted to its text (`ResizableEditor`
  `fit_to_text`) and has a drag bar, as does quick capture. Convert to
  Task reuses `PriorityPicker` + `DueDateField` and now sends a priority.
- **v3.12.1 shipped: captures render Markdown** (PR #277). Same
  sanitiser as notes; a single newline stays a line break
  (`markdown::render_capture`); Enter on a focused link in a card follows it.
- **v3.12.0 shipped: capture colours** (#273, PR #275). The notes' palette
  on captures, picked in quick capture and in a card's edit mode; migration
  045 (`captures.color`, CHECK on six keys). Review fixed a WebKit focus bug
  (wall keys acting on a card mid-edit).
- **v3.11.0 shipped: automatic backups** (PRs #274, #276). An app backup
  after every deploy and daily at 07:43 UTC (`backup.yml`), through
  `deploy/app-backup.sh`; the newest 10 automatic backups are kept. The
  never-run `pg_dump` cron (`deploy/backup.sh`) and its one stale dump are
  gone.
- **v3.10.0 shipped: performance P1 #1 and #2, and an admin Performance
  page.**
  - The graph loads in one slim request (`GET /api/graph`, PR #266): 15.7 MB
    → 1.7 MB at 10×.
  - Fewer requests per page load, and HTTP/2 at the proxy (PR #268).
  - Admin → Performance (`/admin/performance`, PR #272): route timings and
    the slowest statements (`GET /api/metrics/db`, comments stripped).
  - CI's macOS build runs on pushes only and isn't required (PR #270).
- **v3.9.0 shipped: the performance phase's measurement (P0, PR #260), two
  layout fixes from Muse (#261, #262), and pulldown-cmark 0.13.6
  (RUSTSEC-2026-0433, PR #265). The proxy moves to nginx 1.30 stable, pulled
  on every deploy (PR #267; 1.29 was end-of-life with CVEs).**
  - Per-route API latency in `/api/metrics`. The request log names routes,
    never raw URIs (it logged search terms). `pg_stat_statements` is on.
  - Baseline and ranked fixes in `docs/PERFORMANCE.md`. P1 #1 (the slim
    graph, #266) and #2 (fewer requests, HTTP/2) follow.
- **v3.8.1 shipped: security fix #230 (PR #231), and the app loads fast on
  phones again (PRs #255, #256).**
  - Task and note feeds join a node's title only when the caller can see
    the node (`repo::visible_to`). A lost share reads "Node unavailable".
  - The WASM was 35.6 MB and served uncompressed. The proxy strips
    `Accept-Encoding` for nonce injection, so the proxy now gzips assets
    itself. The UI builds with the `wasm-release` profile (opt-level s,
    LTO) through pinned Binaryen `wasm-opt -Os`: 6.6 MB, about 2.5 MB on
    the wire. An iPhone had waited about 10 minutes after v3.8.0.
  - Next: a measure-first performance phase (owner, 2026-11-02), then S5a.
- **v3.8.0 shipped: a "+" on the Captures page (#252, PR #253).** It opens
  the quick-capture composer, like `n`. From Muse's v3.7.0 UI test; the
  owner hit it too.
- **v3.7.0 shipped: the Captures view (S4c of #204; #240 parts A and B,
  PRs #244, #248, #249) and #250 (PR #251).** No migration.
  - The Inbox is Captures (`/tasks/captures`; `/tasks/inbox` and `/inbox`
    redirect and keep `?captured=1` for installed service workers). It holds
    captures only, as a sticky-note wall with ages; task triage and the
    Inbox add-task form are gone, so no UI path makes a task without a
    Project. Data health listed those (`OrphanTask`) until S5c made them
  impossible.
  - Wall keys: j/k and arrows (`common::grid_nav`), Enter/c, e, d; ignored
    while any dialog is open (`keyboard::modal_open`).
  - Notes' compose box: "Capture it" (Muse's v3.5.0 friction item).
  - #250: an open task editor keeps its unsaved text through a list
    reload. The list owns the draft (`EditSession`, a child owner; storing
    the route's own owner made a cycle that kept My Day's key handler
    alive on other pages, caught in review).
  - Next: S5a (task status: `in_progress` → open, `waiting`,
    `completed_at`).

- **v3.6.0 shipped: account lifecycle (#239; PRs #241–#243).**
  - Migration 044: `suspended_accounts`, `object_deletions` and the
    `attachments_queue_object` trigger.
  - Admins can suspend an account (its sessions stop at the next request,
    and login and refresh are refused), reactivate it, or delete it with
    its data, after a preview that shows counts only. The user's tasks on
    other people's Projects pass to those owners, and their traces there
    become "Deleted account".
  - Deleted nodes and attachments now delete their stored files through the
    outbox. Backlog: sweep files orphaned before 3.6.0, and purge data
    left by accounts deleted directly in the AWS console.
- **v3.5.0 shipped: captures (S4a + S4b of #204, #234; PRs #236–#238).**
  - Migration 043: a `captures` table; the 3 notes without a node moved
    into it (prod rehearsal ~4 ms), and `node_notes.node_id` is NOT NULL.
  - Quick capture, the share sheet and the calendar (without a Project)
    land captures in the Inbox. They are owner-only, with no admin bypass.
  - `POST /captures/{id}/convert` turns one into a node (optionally with
    a home), a note or a Task in a Project, in one transaction (delete
    first). The Inbox's Convert dialog drives it.
  - Backup format 4; format 3 still restores (nodeless notes become
    captures). Next: S4c, the Inbox redesign.
- **v3.4.1 shipped: pooled connections are never reused inside a
  transaction (PR #235).** sqlx 0.8.6 leaks one when a request is cancelled
  during `BEGIN` (the depth counter isn't incremented yet, so no rollback is
  queued). Later requests then ran in a transaction no one commits: lost
  writes and 30 s lock waits. `repo::pool_options` closes such a connection
  on release (`now() <> statement_timestamp()`, simple protocol). Found by
  the S4a e2e run.
- **v3.4.0 shipped: one home per node (S3c PR 3 of #228, PR #233). S3c done.**
  - Migration 042: oldest home kept, extras to `edges_removed_042`,
    `edges_one_home` unique index. Prod rehearsal: 0 homes, ~2 ms.
  - `GET`/`PUT /nodes/{id}/home`; a Home row heads Connections, with a
    picker limited to `ontology::allowed_homes`. A hidden home is shown
    unnamed to the child's editors only (owner decision).
  - Restore folds homes (`common::edge::fold_homes`); the multiple-homes
    rule is retired, so "Keep this home" was dropped (it had nothing left
    to act on). Service-worker cache v10.
  - Open for the owner: `edges_removed_*` archives keep labels after
    their nodes are deleted (since 033).
  - Next: S4a (captures) per the programme plan.
- **v3.3.0 shipped: Data health fixes link problems (S3c PR 2 of #228, PR #232).**
  - Edge items carry `LinkRef`s; contained References convert (one or
    all, paced), bad homes and Area dependencies link instead or go,
    loops lose one link at a time.
  - `POST /edges/{id}/convert` (`common::edge::convert_ends`: delete
    rights, then the conversion, then create rights).
  - The both-ways rule is retired (index 041). Service-worker cache v9.
  - Next: S3c PR 3 (Home row + picker, `GET`/`PUT /nodes/{id}/home`,
    migration 042 one-home index; snapshot gate).
- **v3.2.1 shipped: security patch, S3c PR 1 of #228 (PR #229).**
  - The project dashboard names only Area homes the reader can see
    (`area_for_nodes` takes the subject).
  - `POST /favorites` needs view rights on a node, and the list shows a
    node's live title only while it's visible.
  - Review finding left for later: task views keep a revoked node's
    title (#230, probably S5c).
  - Next: S3c PR 2 (edge fixes on Data health, `POST /edges/{id}/convert`,
    retiring the both-ways rule), then PR 3 (homes and migration 042).
- **v3.2.0 shipped: `related_to` stored once (S3b of #226; PR #227).**
  - Migration 041 merges pairs stored both ways (the oldest kept, copies
    archived in `edges_removed_041`) and adds a LEAST/GREATEST unique
    index. A reverse insert is a 409.
  - An editor of either end may delete the link. Restore folds pairs by
    the same rule.
  - ↔ in the UI, and neighbours/backlinks are symmetric.
  - Prod rehearsal: 15 related links, 0 pairs, ~20 ms.
  - Next: S3c (edge report fixes, home picker, the one-home index,
    retiring the both-ways rule).
- **v3.1.0 shipped: edge write rules (S3a of #224; PR #225).**
  `POST /edges` refuses, with a 422 that names no node:
  - hand-made wiki links;
  - contained References;
  - pairs outside the containment table;
  - a `depends_on` on an Area;
  - a second home;
  - loops of `contains`, `depends_on` or `derived_from`.

  `contains` needs edit rights on both ends to create and either end to
  remove. The checks run under a per-type advisory lock. The restore
  preview warns with counts.
  - Next: S3b (`related_to` stored once; it has a migration, so the
    snapshot gate applies).
- **v3.0.0 shipped: Resource merges into Reference (S2c of #222; PR #223).**
  Four node kinds (§3.1).
  - Migration 040 converts nodes and templates, keeping `updated_at`.
    CHECKs keep `resource` out, since Postgres can't drop an enum value.
  - `NodeType::parse_compat` exists for client leftovers only; the API
    stays strict.
  - Backups are format 3, and older archives are refused before the
    snapshot (owner decision).
  - The prod rehearsal converted 26 nodes and 0 templates in under 10 ms.
    Deployed behind the owner's Lightsail snapshot.
  - Next: S3a (edge write rules).
- **v2.50.0 shipped: delete tasks from Data health (#220, PR #221).**
  Delete per task and "Delete finished" per card, soft with Undo; long bulk
  deletes are paced under the rate limit. The owner cleared prod's report
  to zero with it.
- **v2.49.0 shipped: capability gates (S2 of #216; PRs #217–#219).**
  Only Projects take tasks, people and a project status (§3.2).
  - The API refuses new writes with 422, and every gate runs after authZ,
    so the 422 can't leak a node's kind.
  - The UI shows those sections on a non-Project only while older items
    remain.
  - The task pickers offer Projects only (`/nodes/lookup?node_type=`).
  - Data health gains Move to a Project / Clear status / Remove fixes.
  - Next: S2c (Resource → Reference, 3.0.0; it has a migration, so it
    goes through the snapshot gate).
- **v2.48.0 shipped: the Data health report and page (S1b + S1c of #208;
  PRs #211–#214). S1 is complete.**
  - `GET /api/data-health` returns the caller's own violations across 12
    rules: what each kind may carry, orphan tasks, homes, containment, Area
    dependencies, `related_to` both ways, and three loop rules. Admins also
    get counts via `GET /api/admin/data-health`.
  - The rules live in `common::ontology` (capabilities, the containment
    table, an iterative Tarjan SCC pass), for reuse by the S2a/S3a write
    gates.
  - The `/data-health` page is read-only.
  - The prod rehearsal found 28 tasks on non-Projects and 13 orphan tasks;
    every structural rule was clean.
  - Next: S2a (capability table plus API write gates).
- **v2.47.0 shipped: project-status changes are recorded in History (S1a-2
  of #208; PR #210).** A `status_changed` entry (from → to) is written in
  the same transaction as the change (`PgNodeRepo::update` with `FOR NO
  KEY UPDATE`), stamped with `clock_timestamp()` after the lock. A chip
  save no longer also logs "Edited". The panel and dashboard recap show
  "A → B".
- **v2.46.1 shipped: activity hardening (S1a-1 of #208; PR #209).**
  History survives a restore: backups carry `activity_log`, rows for
  missing nodes are skipped. An unknown action no longer breaks Activity,
  because reads filter in SQL before the LIMIT. The dead `deleted` write
  is gone. This had to ship before S1a-2 writes `status_changed`.
- **The ontology rewrite has started (#204).** `docs/ONTOLOGY.md` (PR #205)
  is the normative data model, and every question in it is settled. The code
  converges on it in slices, each with its own plan, issue, PR and release:
  - **S0:** the document (PR #205).
  - **S1:** the violations report, plus logging of status changes.
  - **S2a–c:** what each kind may carry, enforced; Resource merged into
    Reference (3.0.0).
  - **S3a–c:** edge integrity: one home, the containment table, cycles,
    `related_to` stored once.
  - **S4a–c:** captures and convert-to-one.
  - **S5a–d:** task states (`waiting`, `completed_at`), recurrence removed,
    tasks need a Project, task dependencies.
  - **S6a–d:** the closed state (*active / parked / complete /
    cancelled*; parked decided 2026-11-12), the cascade, History. Also:
    a closed or parked Project leaves Focus (#282; see "Current state").
  - **S7a–b:** reverse indexes and blockers.
  - **S8–S9:** email identity, the merge tool, @-mentions.
  - **S10:** Companies.
  - **S11:** Events and the Calendar.
  - **S12:** Project Plan.
  - **S13:** the mixed graph.

  Process rules:
  - Each slice issue is claimed by the developer when its work starts, so
    the issue monitor doesn't build it twice.
  - A release that contains a migration waits until the owner has taken a
    Lightsail snapshot.
  - Data that breaks the ontology goes to a per-user report and is never
    fixed silently. Database constraints are added only once their rule's
    report is at zero.

- **v2.46.0 shipped: the editor explains Draft / Published / Archived where
  you pick one (#196; PR #202, from the issue monitor).** A radio group with
  the chosen state's meaning shown under it. Owner decision on #196: Draft
  stays a label (not private) while the instance has one user; revisit
  Draft-as-private if it gains users.
- **v2.45.0 shipped: body contents list (#185; PR #195), session renewal
  before downloads and at startup (#190; PR #198), and Done/Revert in the
  autosaving editor (#197; PR #201).** #201 also fixed a WASM panic from
  the editor's forgotten debounce timers. Plus pulldown-cmark 0.13.5
  (RUSTSEC-2026-0414, PR #199) and a release job that closes the issues a
  release ships (`Fixes #n`; PR #200, first live run on this tag).
- **Issue monitor redesign live (2026-10-29):** each run drains up to 3
  issues, and a 👀 reaction claims each one. A race probe (5 rounds of 3
  concurrent claims) gave exactly one 201 per round. This fixes the #190
  double-take. The daily `7 13 * * *` fallback, cleared by a UI save, is
  restored. How to re-queue an issue: `COLLABORATION.md`.
- **v2.44.1 shipped: every identity field in the person form gets its own
  autofill token (#184; PR #194).** The v2.44.0 re-test found Chrome
  offering the owner's name on the Name field, which still used `off`.
  Name, company and the email/phone/address values now carry tokens from
  `common::person::autofill_token`; position and notes keep `off`.
  Muse's Chrome re-test passed on 2026-10-29, and #184 is closed.
- **v2.44.0 shipped: contact label suggestions (#183; PR #192) and the
  email-row autofill fix (#184; PR #193).** Contact labels use the shared
  `FreeTextCombo` (extracted from the #171 Role field) with starter sets
  in `common::person::label_suggestions`. Chrome ignored `off` on the
  email value in the v2.43.1 check, so that field now carries the
  unrecognised token `ember-contact-email`. A Chrome re-test is requested
  on #184 (Muse).
- **v2.43.1 shipped: person forms keep browser autofill out (#184; PR
  #191).** Every person-dialog field and the node page's person picker are
  `autocomplete="off"`; email/phone values are text inputs with
  `inputmode`. Real Chrome autofill still needs the owner's manual check.
- **Owner policy (2026-10-28):** merge PRs to develop when green and cut
  releases when ready without asking; ask only real product/security
  decisions.

- **v2.43.0 shipped: person-dialog drafts (#170; PR #178), picker
  accessibility press (#174; PR #187), rendered node-list excerpts (#175;
  PR #188), Position vs Role hints (#182; PR #189).**
  - **Person dialogs keep their input across a reload or navigation**
    (`common::form_draft`). Owner-approved tradeoff: third parties'
    contacts sit in `localStorage` while a dialog is dirty, under the
    editor-draft rules (per user, wiped on logout, 14-day TTL).
  - **Card excerpts are rendered Markdown** behind their own strict ammonia
    allow-list (`markdown::render_excerpt`); no links or images, cut at a
    block or list item past 400 characters.
  - **Duplicate routine PRs again** (#186 vs #187, 12 s apart, for #174):
    #186 closed as superseded.

- **v2.42.0 shipped: session renewal in place (#161 gap; PR #176), member
  card contacts (#172; PR #177), Role combobox (#171; PR #179), sidebar vs
  section labels (#173; PR #181), deploy image cleanup (PR #169).**
  - **A 401 renews the session and re-sends the call, no reload.** Every
    call goes through `api::send_authed`; concurrent 401s share one refresh
    (`common::session_retry::RefreshGate`), and an unanswered refresh (10 s)
    is an ordinary error, not a logout.
  - **Release deploys prune unused images and build cache** before the pull
    and after a healthy deploy (the v2.41.0 full-disk failure). Never volumes.

- **v2.41.0 shipped: draft staleness and expiry (#161 gaps; PR #168).**
  - **Restore says when the node changed since.** Edit drafts carry
    `base_fps` (the editor's `own_fps`); the offer warns that restoring
    replaces a change made elsewhere (it stays in History; History keeps
    bodies only). v2.40.0 drafts say the node *may* have changed.
  - **Drafts expire 14 days after their last write** (`DRAFT_TTL_MS`). An
    expired draft is never offered, and a startup sweep removes every
    account's expired drafts; unstamped v2.40.0 drafts get dated, not lost.

- **v2.40.0 shipped: honest saves (#161; PRs #164, #167), Role and Note at
  attach (#162; PRs #163, #165), and migration 039 (#160).**
  - **Node saves can't stall silently.** "Still saving…" at 5 s; at 15 s
    the save is given up on, with Retry, even when the request never
    settles (the 401 refresh path). Unsaved edits are kept as a local draft
    until a save lands, with Restore / Discard on return.
  - **No late overwrite.** Edit-mode saves send `expected_updated_at`;
    `PUT /api/nodes/{id}` answers 412 for a stale version and writes
    nothing (checked after authorization). The editor re-sends on top of
    its own text and otherwise says "changed elsewhere"; it overwrites only
    on an explicit Retry or Save.
  - **Drafts are per user and wiped at logout**, edit and new-node drafts
    alike; the old shared new-node key is deleted unread (it used to leak
    a draft to the next account in the browser).
  - **People:** picking or creating someone from a node's People section
    can set the membership's Role and Note in the same step.
  - **Process lesson:** issue-monitor PRs (#163, #164) and manually proposed
    sessions duplicated each other on #161/#162. A `claude:handled` /
    `state: in-progress` label means the routine already owns the issue —
    check for its PR before starting a session.

- **v2.39.0 shipped: People follow-ups (#154, #155, #156; PRs #157–#159).**
  - **Addresses are a list**, like emails and phones: zero or more, each
    with a label, a multi-line value and a preferred marker. Migration 038
    moves each old address into a one-entry list and drops the
    `address_label` / `address` columns in the same transaction. Old
    backups and pre-upgrade tabs still work (the API keeps the stored list).
  - **People surfaces follow the button language**: icon-only add, remove
    and close in the person editor and the node's People section; the
    `/people` registry uses the full width.
  - **Creating a person from `/people` returns to the list**, with the new
    row highlighted and a toast, so adding several people costs no Backs.

- **v2.38.0 shipped: the person editor and one button language (#152, #153).**
  - **One person editor** for New, Edit and a node's "Create “…”": a
    centred dialog on desktop, a full-screen sheet on phones
    (`ModalPlacement::Sheet`). Cancel discards; Escape discards with Undo.
  - **The three-tier button rule**, recorded in `.claude/rules/leptos.md`:
    icon-only for header, toolbar, row and inline actions; icon + word for
    dialog commits and calls to action; word-only for Cancel, tabs, pills,
    menus and inline links. 12 buttons became icon-only and 17 gained an
    icon.
  - **`refresh-icon-font.sh` now reads a span's content**, so it no longer
    misses glyphs. It used to take `aria-hidden="true"` for the name.

- **v2.37.0 shipped: People (#147; PRs #148–#151) and no more public links.**
  - **Public share links are removed** (owner decision). Migration 036 drops
    `share_tokens`, so the only unauthenticated content route is gone.
  - **People are an entity, not a node type.** There's a registry of persons
    (a vCard subset) and memberships that place a person on a node with a
    role and a note (migration 037, `node_people`).
  - **Privacy:**
    - A person is visible to its owner only, with **no admin bypass**.
    - A node sharee sees a membership's name and role only.
    - Only the node's canonical owner can change its people.
  - **UI:** a `/people` registry, the `/people/:id` card ("Used in", mailto/tel
    actions, a duplicate-email warning on create and save), and a People node
    section (picker-first add, inline create, role and note).
  - Backups carry people. People appear in global search as their own group
    (the search page, the header dropdown and the palette, with ranking node
    titles → people → commands); `SearchResult` is unchanged.
  - **Fixes found along the way:**
    - the icon font's URL is content-hashed (new glyphs used to show as text
      for up to 7 days);
    - an unmount-after-await panic on the search page.
  - **Architecture decision:** documents vs entities. People are the first
    owned entity that isn't anchored to a node, so their authorization is
    owner-based rather than following node permissions. A later ontology
    session can build on that without unpicking it (deferred, owner decision
    2026-10-26; see Backlog).

- **v2.36.0 shipped: a project's status is a field (#143, PR #144).**
  - **The field:** `nodes.project_status`, an open-valued token of at most
    40 characters. It's named that way because `status` is the lifecycle.
  - **Where it shows:** a header chip with a picker that suggests your own
    values and folds case variants together, a Projects-list badge and
    filter, and dashboard badges.
  - **Moving old data:** migration 035 adds the column and a
    `data_backfills` marker. A one-time Rust backfill (`api/src/backfill.rs`)
    moves `## Status` tokens out of project bodies. It snapshots the old body
    as a version first and doesn't bump `updated_at`.
  - **Architecture decision:** this is section promotion again, not a
    property framework. Generalize only once a second real field appears.

- **v2.35.0 shipped: the v2.34.0 code-survey issues (#129–#135; PRs
  #136–#142).**
  - **Deploys reach open tabs.** The service worker serves navigations
    network-first and hashed assets cache-first, and a floating banner
    offers Reload when the bundle is stale. Cached personal data is purged
    on logout and on a 401.
  - **No duplicate connections.** Migration 034 archives existing
    duplicates and adds a unique index; a repeated link now gets a 409 and
    an "already linked" hint.
  - **One component per job.** Every node-choosing field is `NodePicker`.
    Every node-page section is a `SectionShell`, reachable from a
    "Sections" outline. Every task list uses `TaskEditor` and
    `PriorityPicker`, a labelled radio group (not colour-only dots).
  - **Named buttons.** Icon-only buttons now have real accessible names,
    there is one connection-type list, and an e2e test scans for unnamed
    buttons.
  - **Wiki links resolve on demand** through the caller-scoped
    `GET /api/nodes/resolve-titles`; the client no longer downloads every
    title.
  - **More realistic e2e.** A second test identity and a `seedTrove`
    fixture; clippy now runs with `--all-targets`; the coverage floor is
    41%.

- **v2.34.0 shipped: node pickers fixed (#127, #128; issue #126).** Every
  picker that commits a node is one APG combobox (`NodePicker`): text
  filters, only Enter on the active option or a press commits, a chip,
  arrows, scoped Escape, blur, ARIA. Same-titled results need an explicit
  choice, and Enter before results arrive resolves only a unique exact
  title. Connections uses it (no more "Invalid target node UUID"). Pickers
  search **titles** via `GET /api/nodes/lookup` (exact > prefix > other);
  full-text search had matched bodies and whole words only, so "Physna"
  showed body mentions and "Phy" nothing. The palette keeps full-text.

- **v2.33.0 shipped: strict CSP + #120 + #123 (#121, #122, #124).** The
  prod CSP has no `'unsafe-eval'` (only `'wasm-unsafe-eval'`), and e2e fails
  on any CSP violation. The loading screen shows its build-stamped bundle
  version, plus the server's when they differ (a stale-cache signal). On the
  node page: Jump to tasks/notes; the page boundary is a `<Transition>`, so
  adds no longer reset scroll; editor Escape stops propagating (it used to
  navigate to /nodes) and offers Undo for unsaved edits. Issue reviews are
  now posted on the issue ("Review before implementing"). **Next
  candidates:** #101 tower-http (waiting on reqwest).

- **v2.32.1 shipped: the code-review backlog is closed (#115–#119).**
  Review bugfixes (metrics, invite links, refresh renewing the access
  cookie, month-end recurrence, trashed rows in search, no `js_sys::eval`).
  Search highlights only the returned page (1,367 → 61 ms). `wire_enum!`
  gives one wire table per enum. The UI has one task PATCH helper and
  editor draft (`task_actions`), one node-search hook, `ModalShell` for
  every modal and one editor-height store. The e2e fixtures guard every
  spec against page errors. CI runs `cargo test -p ui`, and handler-level
  authZ tests cover the v2.31.1 fixes.

- **v2.32.0 shipped: #111 + AWS SDK update (#114, #113).** Every create
  path resolves a new node's body by one rule
  (`common::template::resolve_create_body`: prefill > draft > type default >
  scaffold). Body swaps happen only while it's untouched (`may_replace_body`).
  Sidebar "+" per type and palette "New <Type>" → `/nodes/new?type=…`.
  "Use as default" in the picker; the picker is grouped by type. AWS SDK
  bumped coherently (one aws-smithy-schema) now that `sigv4a` is gone.

- **v2.31.1 shipped: security hotfix (#112).** Wiki links and
  neighbors/backlinks/edges are scoped to what the owner or caller can see
  (migration 033 archives the removed links); permission revoke is
  node-scoped; there's a canonical-owner guard on all grant/update/revoke
  paths; task re-parenting needs editor on the destination; SSRF judges
  IPv4-in-IPv6 as IPv4; the graph single upsert is owner-scoped; webhook URLs
  aren't logged; `sigv4a` dropped (RUSTSEC-2026-0387). The review
  follow-ups it listed shipped in v2.32.1.

- **v2.31.0 shipped: #98 complete + search results (#105, #106, #109,
  #110).** Due dates read back in words with a past-date warning (one
  `DueDateField` for all five inputs). Export names `{slug}-{updated_at}`.
  The header search clears off /search. "Saved · <time>" (formatted without
  `eval`). Built-in templates carry no prose. Deletes and the row ☀ go
  through `task_actions` (`delete_with_undo`, `toggle_my_day`,
  `MyDayButton`). Search (#107, #108 from jchultarsky101): full titles via
  `HighlightAll` + the `title_highlight_is_full` guard, `<mark>` highlights
  finally render (the sanitizer used to allow only `<b>`), no slug, a
  type/updated/"matched in" meta line, client-side marks for fuzzy and
  note/task results, match-less snippets hidden, a "Recently updated"
  browse label. **Follow-ups:** `format_timestamp` still formats via
  `js_sys::eval` (fine under prod CSP, ISO fallback locally); Dependabot
  #100 (AWS schema skew) and #101 (tower-http dup) are still deferred.

- **v2.30.0 shipped: #98 UI feedback, items 2 + 7 (PRs #103, #104).**
  Completing a task offers Undo everywhere. Carried-over tasks stay in My
  Day as done (the browser re-stamps their My Day date to today). Reopening
  a recurring task retracts its scheduled occurrence (migration 032
  `recurrence_parent_id`). Security: occurrences keep the series owner
  (they used to go to whoever completed the task). All done-toggles go
  through `task_actions::toggle_done`. New-task form has an Add to My Day
  toggle. ctutils RUSTSEC-2026-0385 fixed (0.4.5). utoipa 6 (#102).
  Deferred: the AWS SDK group bump (#100, upstream schema skew + days-old
  crypto) and tower-http 0.7 (#101). **#98:** item 1 (`DueDateField`) and items 3/4/5/6
  (export name, header search clear, saved-at time, template prose) are in
  PRs #105 and the ui-polish PR. **Follow-up refactor:** move
  delete-with-undo (4 copies) and the My Day toggle (2 copies) into
  `task_actions`.

- **v2.29.0 shipped: collapsible notes + audit review (PRs #96, #97).** Each
  note on a node page collapses to its first line (Markdown stripped via
  `common::note::note_title`, so it works as a title), with Collapse all /
  Expand all. State is per account in `editor_prefs` (migration 031:
  `collapsed`, nullable `height`). PUT /editor-prefs changes only the fields
  sent; bulk PUT /editor-prefs/collapsed takes up to 500 ids. cargo-audit
  ignores reviewed: 4 → 2 (stale lru/rand dropped; newer lru fixed by
  aws-sdk-s3 1.152; rsa rationale corrected: sqlx-mysql is lockfile-only),
  and no warnings remain. chultarsky.online fully decommissioned (registration,
  Route 53 zone and the leftover Lightsail DNS zone).

- **v2.28.3 shipped — TLS advisories, Leptos 0.8.22, note delete (PRs #87,
  #89, #92–#95):** rustls-webpki 0.103.16 / webpki-root-certs 1.0.10
  (RUSTSEC-2026-0382/0383, distrusted intermediates on outbound TLS). Leptos
  0.8.22 unblocked by moving the transitive server_fn_macro_default to 0.8.6
  (ERRORS.md documents the syn-3 lockfile trap). Drops the unmaintained
  proc-macro-error2. Notes can now be deleted from a node's page (shared
  delete + undo with the Notes feed). Dependabot cargo + Actions bumps.
  PHP2Shell (CVE-2026-109618/109619) checked: no PHP anywhere in repo, images
  or the prod host. Open item: chultarsky.online A records still dangle at a
  released Lightsail IP — delete in AWS (needs console/creds).

- **v2.28.2 shipped — security deps + build/e2e hardening (PRs #88, #90, #91):**
  ammonia 4.2.4 (RUSTSEC-2026-0373, CSS `url(` sanitizer bypass); direct `zip`
  8 → 9 and the unused `utoipa-swagger-ui` removed (it pulled vulnerable zip
  3.0.0 at build time and was never mounted) — `cargo audit` clean, no new
  ignores. `Dockerfile.ui` installs a pinned, SHA-256-verified trunk 0.21.14
  binary (no more unpinned `curl | bash` binstall + unlocked source fallback).
  e2e flakes fixed: write rate limit relaxed only in armed e2e-bypass builds
  (resolves the v2.28.1 backlog note), and the palette now closes on Escape
  regardless of focus timing.

- **v2.28.1 shipped — Cognito forward-compat + CI unblock (PRs #85, #86):**
  Cognito's additive `acr`/`amr` claims and new discovery members (rollout from
  2026-11-04) need no change — regression tests pin the tolerance. JWKS now
  refetches on an unknown `kid` (key rotation; rate-limited 60 s, shared
  attempt, falls back to cache on failure) and all IdP HTTP calls have a 10 s
  timeout. Lockfile cleared 12 RUSTSEC advisories (ammonia 4.2.3, rustls
  0.23.46, h2, quinn-proto). MinIO's community images were withdrawn, so
  local/e2e/k8s S3 is now SeaweedFS 4.48 (private bucket). Repo now allows
  auto-merge and requires all 11 CI checks on develop+main.
  Backlog: e2e trips the API write rate limiter (429) when run fast locally —
  CI passes; consider an e2e-bypass-gated limiter budget if it reaches CI.

- **v2.28.0 shipped — earth-tone graph palette (PR #73):** approved comp
  (brick-red variant) implemented; ember (Article) is the sole warm anchor,
  Project/Area/Resource/Reference muted to slate-indigo #5c6f96 / moss
  #78864f / plum #8a5a7e / brick #a1493c with darkened strokes; legend and
  minimap follow. Saturated red #dc2626 (heat-max) is now reserved for
  urgency. Edge colors deliberately unchanged — revisit only if the node
  change lands well. As-approved record:
  https://claude.ai/code/artifact/11bff6cb-2a3d-4c29-b084-89d52e89a57c

- **v2.27.2 shipped — backlog sweep (PR #72):** all primary CTA backgrounds
  moved onto the phase-3 heat tokens (`bg-ember`/`hover:bg-ember-strong`,
  new `--color-ember-strong` token, identical hexes — zero visual change);
  the last 25 bare-`rounded` form controls normalized to `rounded-lg`;
  change-password modal joined `rounded-2xl`; POLICY §13 corrected (coverage
  is a hard 24% gate since v2.23.0, not report-only). Remaining amber →
  token migration (dark-variant/text ambers) deferred: needs per-theme
  token values. Graph node-type categorical palette reconciliation awaits
  a design decision (mock first).

- **v2.27.0 shipped — visibly resizable note/task editors (PR #71):**
  `ResizableEditor` gained an always-visible bottom drag bar (pointer
  events, capture, 64px floor; native corner grip kept); the node page's
  note edit field converged on the shared component (its hand-rolled
  textarea duplicated the resize/persist logic); save/cancel dedup'd.
  Per-note heights persist via editor-prefs as before.


- **v2.26.0 shipped — design refresh (three-phase arc, PRs #63/#66/#65):**
  full UI audit → approved interactive comp → three stacked slices.
  Phase 1: fonts self-hosted (Material Symbols subsetted to the ~96 used
  glyphs, 91 KB vs 4 MB, `font-display: block` kills the icon-name FOUT;
  offline PWA icons work for the first time; `scripts/refresh-icon-font.sh`
  regenerates after adding a NEW icon name); one primary `amber-600`; one
  modal backdrop recipe; CSP dropped the Google Fonts origins in all three
  nginx configs; `index.html` ships `Cache-Control: no-cache` via
  `expires -1` (preserves add_header inheritance — the trap is documented
  in-file). Phase 2: `PageHeader` + `EmptyState` primitives (7 views + 5
  settings pages aligned; `.claude/patterns/page-scaffold.rs`); radius
  tiers cards-lg/popovers-xl/modals-2xl. Phase 3: Fraunces display face
  (`.font-display`, titles/wordmark/zone names/empty states only),
  Tailwind v4 `@theme` heat tokens (ember/glow/heat-high/heat-max — warm =
  urgency, `amber-*` migrates incrementally), spark-on-complete
  (`ui/src/spark.rs`, →done only, reduced-motion safe), hearth meter in the
  My Day header. Also: ammonia 4.1.4 (RUSTSEC-2026-0213, published and
  fixed same day). Process lesson: stacked-PR merge closed #64 when the
  base branch was deleted → recreated as #66 (see memory:
  stacked-pr-merge-order).

- **v2.25.0 shipped — unified task rows (three-phase arc, PRs #60–#62):** all
  task lists (My Day, Inbox, node task panel) render through one display-mode
  scaffold (`ui/src/components/task_row_scaffold.rs`): checkbox | title line
  over a wrapping meta line | compact right action cluster in one order
  (context · edit · delete). Title leads everywhere; meta (parent chip, due
  badge, recurrence, status, carryover) sits below and wraps on phones;
  titles wrap below `sm`, truncate at sm+. Carryover became a "carried
  ‹date›" badge with one ✓ (aria "Keep on today") — the "No" button
  duplicated the ✕ remove action and was deleted. Inbox de-carded (flat rows
  in one bordered divide-y list); priority is the colour dot with accessible
  name everywhere (label/icon variants and their helpers deleted); overdue
  colours the due badge, not the title. Design was mockup-approved before
  implementation; each phase verified at 375px + desktop. Also in this
  release window: v2.24.4 (My Day titles wrap on phones — superseded by the
  full arc same-day).


- **v2.24.1–v2.24.3 shipped (2026-07-18/19)** — the post-clustering polish arc,
  each prod-verified:
  - **v2.24.1**: Fit actually fits-to-content (`fit_transform` moved to
    `common::graph_layout`, host-tested), and ALL graph viewport math (Fit,
    auto-arrange framing, minimap click-to-centre + indicator rect) measures
    the `#graph-svg` canvas instead of the window — the sidebar biased fits
    ~230px right. Plus the retry-safe search-preset e2e (shared DB persists
    across Playwright retries; wipe before AND after — `.claude/rules/e2e.md`).
  - **v2.24.2**: daily TLS cert-expiry monitor (`cert-check.yml`, alerts <21
    days or bad chain; first scheduled run green 2026-07-19) and Rust
    toolchain 1.96 → 1.97.1 (zero new lints; watch transitive
    `proc-macro-error2` future-incompat via Leptos macros at the next Leptos
    bump). Release forced by a real constraint: **scheduled workflows only run
    from the default branch** — inert on develop.
  - **v2.24.3**: graph touch support. Root cause was deeper than missing drag
    wiring: canvas `touchstart` preventDefault suppressed ALL synthesized
    clicks, so nodes were fully inert on touch. Now: finger-drag persists
    (incl. iOS touchcancel), tap opens (replaces dblclick — double-tap is an
    OS zoom gesture), tap-pairs drive edge-create; one shared drag path for
    mouse + touch. Verified on prod at iPhone viewport with constructed
    TouchEvents; Julian confirms on-device.
  - Remaining graph non-goals: tag-dot taps fall through to node-open (5px
    dots aren't a touch target); hover cards stay mouse-only.
- **v2.24.0 shipped — graph auto-arrange re-architected:**
  the BFS-row `smart_layout` + load-time `force_layout_expanded` (both WASM-only,
  untested) are replaced by one pure engine, `common::graph_layout::cluster_layout`
  (force-directed; 10 host tests). Contract worth keeping: **gentle mode** (mostly
  seeded) uses Hooke springs with *seeded distances* as rest lengths and a local
  repulsion cutoff — it untangles without contracting the user's deliberate
  cluster separations; **pinned** seeds (initial page load pins all saved
  positions) never move, so loading the graph can't shift a hand-made layout;
  fresh layouts get a full FR anneal. Deterministic via UUID-hash jitter (WASM
  `Math.random` is gone from layout). The algorithm was tuned against Julian's
  real hand-made layout (backup: `~/projects/ember-trove-layout-backups/`).
  Both follow-ups from this pass are closed: the Fit button now
  fit-to-contents (PR #52, which also fixed the sidebar-width bias in all
  viewport math incl. the minimap indicator), and the "14 stale
  `node_positions` rows" were a diagnostic artifact — they are archived
  nodes, invisible to `/api/nodes` without `include_archived=true`
  (`list_positions` JOINs `nodes`, so true orphans cannot appear; the FK
  cascade is fine). Verified against prod 2026-07-18: 84 positions = 70
  active + 14 archived, zero orphans.
- **v2.23.0 shipped** — the "trust the suite" release (2026-07-17 review plan,
  below). Coverage inverted-vs-risk is corrected: registration + behavior
  tests for the six previously-untested privileged route groups (admin,
  backup, metrics, export, attachments, editor-prefs — 91→110 api tests);
  e2e specs for the graph view (`graph.spec.ts` — the largest UI surface, was
  untested); repo-layer tests against real Postgres (`pg-tests` feature +
  `#[sqlx::test]`, new CI job `repo tests (postgres)`); coverage floor raised
  17→24 (measured baseline 25.96%). Both product decisions resolved:
  **webhooks** shipped a UI (`/webhooks`) — and building it surfaced/fixed a
  secret-wiping `PUT` bug (unconditional secret write vs. masked-secret reads;
  now `deser_double_opt` PATCH semantics). **`/search`** kept (sidebar box
  already navigates there); closed the real gap with `Go to Search`/`Go to
  Webhooks` palette commands. Also folded in the earlier unreleased work:
  three security fixes (rate-limit `/share/{token}`, node-scoped token revoke,
  webhook-dispatch DNS re-vet + pinning — `api/src/ssrf.rs`) and the
  community-health set (SECURITY.md, CoC, issue/PR templates, `license = MIT`).
- **Zero-AWS local login (PR #43, merged 2026-07-17):** a bundled Keycloak issuer (`./scripts/dev-local.sh`) whose
  `cognito:groups` protocol mapper leaves the token path unchanged; only API
  change is a Cognito-only guard on `/auth/change-password`. Verified
  end-to-end (login → `/api/auth/me` roles:["admin"]). The README quickstart
  documents it; the unstyled login page was fixed later (theme assets served).
- **v2.22.3 shipped** — first release under the personal `jchultarsky` account
  (repo transferred from `jchultarsky101`, 2026-07). Patched RUSTSEC-2026-0193
  (ammonia mXSS — the user-markdown sanitizer, a stored-XSS vector here) and
  RUSTSEC-2026-0185 (quinn-proto; verified an unreachable orphan lock subtree).
  Owner-pinned references repointed (GHCR image paths in deploy/, badges,
  docs); GHCR packages pre-seeded, made public, and repo-linked with Actions
  Write under the new owner; prod deploy SSH key rotated (dedicated GHA key
  lives only in `LIGHTSAIL_SSH_KEY`; personal key `~/.ssh/lightsail-julian`,
  `ssh trove`) and proven end-to-end by the release deploy.
- **Repo is public BY INTENT** — declared an open-source project (sole
  contributor today). Community set added: SECURITY.md (private vulnerability
  reporting enabled on the repo), Contributor Covenant 2.1, issue/PR
  templates, `license = "MIT"` in all crate manifests.
- **2026-07-17 full-codebase review** (backend + frontend + test-infra survey)
  produced the plan of record below. Its three security findings shipped in
  v2.23.0 (the planned v2.22.4 patch was folded into it).

## Plan of record (2026-07-17 review) — closed

Every item of that plan has shipped or been re-filed; details are in the
release entries above and in git history.

- **v2.22.4 security patch:** folded into v2.23.0 (rate-limited
  `/share/{token}`, node-scoped token revoke, webhook DNS re-vet + pinning).
  The share-token surface itself was removed in v2.37.0.
- **v2.23.0 "trust the suite":** shipped (route-group tests, graph e2e,
  Postgres repo tests, coverage gate). Webhooks UI kept; `/search` kept.
- **v2.24.0 keyboard & a11y:** phases 0–3 shipped (PRs #47–#50: one
  editable-guard, the `common::keyboard` registry driving dispatch and help,
  overlay suppression, a focusable graph). `KeyboardScope` was dropped as
  unnecessary. Phase 4 (a11y sweep) continued piecemeal: named icon
  buttons and the unnamed-button e2e scan (v2.35.0), APG comboboxes
  (v2.34.0).
- **v3 / OSS launch:** zero-AWS local login shipped in PR #43 (Keycloak,
  `./scripts/dev-local.sh`). Anything beyond it is deferred; see Backlog.
- **Opportunistic refactors** (do while touching the area, never big-bang).
  Done: one task-row scaffold (v2.25.0), the duplicate `nodes(owner_id)`
  index dropped (migration 039). Still open (counted 2026-10-26):
  - merge the three `repo/search.rs` query builders (3
    `too_many_arguments` allows);
  - adopt `#[from] sqlx::Error` in repos (203 `Internal(format!)` sites,
    up from ~146);
  - split `graph_view.rs` (2,171 lines; move pure layout out) and
    `routes/nodes.rs` (1,309 lines);
  - route node export through the UI API client (three raw `<a href>`
    links in `node_list.rs` / `node_view.rs`);
  - a shared debounce helper (the pattern is still re-derived per view).

## Prior state (2026-06-10)

- **Released & prod-verified:** v2.22.0 — the ROADMAP backlog cleared. All
  new surfaces hand-tested live after deploy: calendar day-click captured a
  due-today task; the carryover prompt's Yes re-stamped and cleared the
  badge; the Overdue section rendered, counted, and folded. One operational
  observation, diagnosed and **fixed in v2.22.1**: deploys forced open tabs
  to re-login because `AuthGate` treated any `/api/auth/me` failure as
  Unauthenticated — including the seconds of API downtime during the
  container restart. The probe now retries transient failures (network/5xx)
  with ~23 s of backoff; only an authoritative 401/403 ends the session.
  **Live-verified on the v2.22.2 deploy** (2026-06-10): the tab was reloaded
  inside the restart window (health watcher caught API down) and came back
  authenticated on the new bundle — no login bounce. The pre-fix behavior at
  that exact moment was a forced Cognito re-login. My Day carryovers now
  prompt "still today?" (Yes re-stamps, No drops to backlog) and overdue
  tasks group into a foldable red-accented section (binary `focus_date` ADR
  unchanged); the Calendar adds click-a-day quick capture (`data-date` cells,
  inline composer → standalone task due that day); focus traps completed on
  the last two modals (create-node, add-favorite); the saved-search presets
  UI turned out to already exist (stale backlog claim) and is now pinned by
  e2e. Suite: 19 Playwright specs + host unit tests for every new pure
  function. Prior same-day releases: v2.21.4 (palette ranking: commands beat
  body-text node matches), v2.21.3 (triage/palette e2e), v2.21.2 (e2e
  foundation), v2.21.1 (WASM hotfixes), v2.21.0 (usability review).
- **Prior (v2.21.3):** — e2e suite grown to 13 specs: triage flows (`t`/`s`/`a`
  decisions with API-verified server state, skip-wrap, no-changes exit) and the
  command palette (synonym matching, navigation dispatch, dark-mode round-trip,
  node search, context commands). Only app change: a `data-testid` on the
  triage card. The first cloud run caught a real spec bug (Cmd+K fired before
  the WASM listener registered on cold runners — invisible on warm local
  stacks); fixed with a render gate and recorded in `.claude/rules/e2e.md`,
  which now carries five selector/timing lessons. Verified on prod
  (`/api/health` → 2.21.3).
- **Prior (v2.21.2):** — Playwright e2e smoke suite (`e2e/`, `scripts/e2e.sh`,
  CI job `e2e`), the direct answer to the v2.21.1 lesson that host-side gates
  cannot see WASM runtime bugs. Five specs (shell, NL quick capture,
  delete→undo→restore, zombie-listener regression, editor autosave) run
  against a dedicated Docker stack: api built with the new `e2e-bypass` cargo
  feature (synthetic non-admin user; release images build featureless so the
  code path never ships, and runtime arming needs `E2E_AUTH_BYPASS=1`),
  tmpfs Postgres, separate compose project. Playwright runs in its official
  Docker image — no local Node. Every push now gets browser-level coverage;
  release verified on prod (`/api/health` → 2.21.2). Grow specs alongside new
  UI surfaces.
- **Prior (v2.21.1):** — hotfix for two UI bugs found by live prod testing of
  v2.21.0 minutes after release: (1) `MyDayView` leaked its window keydown
  listener on unmount (the handle's Drop does not detach; a zombie listener
  panicked on disposed signals and poisoned all WASM event dispatch);
  (2) toasts pushed after an `.await` in `wasm_bindgen_futures::spawn_local`
  were silently dropped (`use_context` has no owner there) — undo toasts never
  rendered, nor had several older continuation toasts. Both lessons recorded
  in `.claude/ERRORS.md` and `.claude/rules/leptos.md`. Fixes verified live in
  prod post-deploy: the v2.21.0 crash repro (My Day → tab switch → keypress) is
  clean, and the delete → Undo → restore cycle works end-to-end. **Process lesson:**
  post-release live testing in prod caught in 10 minutes what unit tests and
  clippy structurally cannot — WASM runtime behavior needs the browser; the
  e2e-harness backlog item just got its strongest argument yet.
- **Prior (v2.21.0):** — the full 2026-06-09 UI usability review, shipped across ten
  feature branches and verified on prod (`/api/health` → 2.21.0, DB ok).
  **Trust tier:** editor autosave + create-mode localStorage drafts + save-state
  indicator (with server-side version-snapshot dedupe and 15-min "Edited" activity
  coalescing); optimistic-rollback sweep (all 18 fire-and-forget mutations now revert
  + toast on failure); undo-toast deletion via soft delete (migration 030 `deleted_at`
  tombstones on tasks/notes, `POST /{tasks,notes}/:id/restore`, 30-day purge at startup
  + daily). **Feature tier:** unlinked mentions with one-click wikilink conversion
  (`common::markdown::link_first_mention`); NL quick-add tokens (`common::quickadd`,
  "buy milk friday p1"); keyboard inbox triage ("Process" mode, t/s/a/d/j/k); command
  palette app commands with shortcut hints + node-context actions; a11y pass (modal
  focus traps + focus return, route-change `document.title` + focus, live-region
  toasts, ARIA tabs, labeled priority dots); local graph panel on node pages +
  orphans-only lens on the global graph; skeletons for Search/Templates;
  `prefers-color-scheme` default. Also fixed: a failed node load can no longer be
  saved back as an empty body. Local Docker stack verified pre-release (migration 030
  applied cleanly on `postgres:16`).
- **Prior (v2.20.x):** login restoration patches (CSP 303 redirect, `jsonwebtoken`
  `aws_lc_rs` backend), auth rate-limit tuning, pre-commit secret scan, fixed local
  Docker stack (`COOKIE_KEY` from `.env.local`).
- **Prior (v2.19.x):** closed the deep security review/audit (sprints 7–9): CSP nonce +
  `strict-dynamic` (removed `script-src 'unsafe-inline'`), Cognito admin hardening,
  activity-log scoping, backup/restore authz, rate-limiting coverage, full
  sqlx-parameterization sweep.
- **Toolchain:** Rust pinned to `1.100` (1.100.1, current stable on 2026-12-09) in `rust-toolchain.toml`;
  workspace edition 2024, resolver 2.
- **Pipeline:** `CI` (check/clippy/fmt/audit/migrations/coverage/docker-build) +
  `Release` (GHCR images, GitHub Release, EC2 deploy) on tag push.

## Backlog / candidate work

- 2026-06-09 usability review: **fully shipped** across v2.21.0–v2.22.0
  (see Current state), including every follow-on nice-to-have and the palette
  ranking fix it surfaced. Only deliberate deferral kept: block references —
  heading links (`[[Note#Heading]]`) cover most of the value; revisit only if
  transclusion demand materializes.
- ~~UI test strategy~~ **Decided 2026-06-10: Playwright** (`e2e/`, CI job
  `e2e`) after v2.21.1 proved host-side gates can't see WASM runtime bugs.
  19 specs today; grow them alongside new UI surfaces, and keep pushing pure
  logic into `common/` for unit coverage.
- **Known gaps after #161 (not yet scheduled):**
  - ~~On a 401 the API client reloads the page instead of retrying~~:
    fixed in v2.42.0 (`api::send_authed`, one shared refresh, retry in
    place).
  - ~~Restore offer silent about a node changed since the draft; drafts
    never expire~~: fixed in v2.41.0.
- Optional: `lldb-dap` for editor step-debugging (not installed; editor-local tooling,
  not a repo deliverable).
- **Deferred by owner decision (2026-10-26), not critical:**
  - **Further local-auth work.** Zero-AWS login already ships (Keycloak via
    `./scripts/dev-local.sh`, PR #43). Anything more, such as running e2e
    against Keycloak instead of the bypass, waits.
  - ~~The ontology session~~: it became the rewrite (#204, S0 to S13),
    shipped by v3.42.0.
- **Blocked upstream:** tower-http 0.7 (#101) waits for reqwest to move off
  0.6, or the bump duplicates the crate.
- **Kept deferred:** block references / transclusion; arrow-key spatial
  graph navigation (keyboard "3b").

## Architecture decisions (ADR-lite)

- **Edition 2024 + resolver 2.** Latest stable edition; matches toolchain currency policy.
- **Modern AWS TLS stack.** `default-features = false` + `default-https-client`
  (rustls 0.23 + aws-lc-rs) on AWS SDK crates — eliminated the legacy rustls 0.21 advisory
  chain. Do not reintroduce the `rustls` feature. (2026-05-29)
- **`audit.toml` as single source of truth** for ignored RUSTSEC advisories; transitive-only,
  dated, reviewed per release.
- **Git Flow** (feature/release/hotfix). Heavyweight for a solo maintainer — even its author
  concedes trunk-based fits continuously-deployed web apps better — but the release/CD tooling
  (`next-version.sh`, tag-triggered `Release`) is built around it, so it stays. Reassess if/when
  contributor count or release cadence changes.
- **Default rustfmt, no `rustfmt.toml`.** Adopted 2026-06-05 with a one-time workspace
  reformat; enforced by hook + CI. Editors format with `--edition 2024`.
- **SHA-pinned GitHub Actions + Dependabot.** Supply-chain hardening consistent with the
  project's security posture; Dependabot keeps pins current.
- **Coverage is now a floor gate, not report-only.** `cargo llvm-cov … --fail-under-lines 24`
  (baseline 25.96% on 2026-07-17, post-"trust the suite"; previously 17 under an 18.7%
  baseline, 2026-06-05). The floor sits ~2 points under the baseline so it never blocks the
  existing suite but catches a regression; raise deliberately as the suite grows. (2026-06-05,
  raised 2026-07-17; the floor is 69% since 2026-12-09, see POLICY §13)
- **`cargo-deny` added for licenses + bans + sources only** (2026-06-05). Advisories stay with
  `cargo audit` (`.cargo/audit.toml` is the single source of truth) so the two never diverge —
  cargo-deny runs only the non-overlapping checks, resolving the earlier "avoid overlap"
  deferral. Workspace crates are `publish = false` and skipped via `[licenses].private`; three
  permissive transitive licenses (BSL-1.0, CDLA-Permissive-2.0, bzip2-1.0.6) are allow-listed
  with provenance comments in `deny.toml`.
- **`focus_date` is a binary UI model (`today | None`).** The wire type stays
  `Option<NaiveDate>` and the API accepts any date, but the My Day Kanban only ever writes
  `Some(today)` or clears it — there is **no future-date picker on the daily surface**, by
  deliberate user choice ("today or not today", v2.6.0). `due_date` is the editable deadline
  and lives in the task-editor modal. `is_in_my_day`/`list_my_day` still handle carryovers
  (past `focus_date`, not done). A genuine "schedule for a future day" need should land next
  to `due_date`, never as a Kanban quick action — keep the daily surface lean. (2026-04-28)
- **Quick-capture target is a capture** (revised 2026-10-31, #234; it was a Task with
  `node_id IS NULL` from 2026-04-27). `/api/inbox/quick` (+ the iOS Web Share Target) creates
  a row in `captures` (migration 043), listed in the Inbox. ONTOLOGY §9.1: a capture is
  unclassified input, processed into exactly one destination or deliberately deleted.
  - The wire format `{title?, body?}` is kept for installed clients. The text is coalesced
    and capped at 10,000 characters, not the old 500. An old client's `due_date` is written
    into the text, and its `priority` is ignored.
  - Captures are owner-only with no admin bypass.
  - A `NodeType::Inbox` was rejected, as before.
  - Future capture paths (Apple Shortcut, clippers) MUST hit `/api/inbox/quick` or
    `/api/captures`; do not invent a parallel path.
