# API / Backend Rules (auto-relevant for `api/`)

Axum 0.8 + Tokio + sqlx 0.9 (PostgreSQL 16) + utoipa (OpenAPI). Post-edit gate:

```
cargo check && cargo clippy -- -D warnings
```

## PostgreSQL / Axum patterns

- **`Query<T>` with `Vec<Uuid>`:** Axum/serde won't deserialize repeated query params
  into a `Vec` cleanly. Take `Option<String>` and `.split(',')`-parse server-side.
- **`node_type` serde:** lowercase variants — `"article"`, `"project"`, `"area"`, etc.
- **`Option<Option<T>>` PATCH semantics:** distinguish *absent* (leave unchanged),
  *null* (clear), and *value* (set) with the `deser_double_opt` deserializer.
  Real code: `common/src/task.rs` (`deser_double_opt`, used on `UpdateTaskRequest`).
  See `.claude/patterns/double-opt-patch.rs`.
- **Static AND/OR tag SQL:** bypass empty filters with
  `array_length($n::uuid[], 1) IS NULL` and use a `HAVING` clause for the AND case.
- **All SQL is parameterized** (sqlx bind params) — never string-format user input into queries.
- **SECURITY: `AssertSqlSafe` is a claim you have checked** (sqlx 0.9,
  2026-12-17). sqlx takes a `&'static str`; a built string compiles only
  inside `AssertSqlSafe(…)`. Wrap one only when every value written into it
  is a constant, a table alias, a placeholder's number, an enum's own wire
  word, or a name picked by a `match` or from a fixed list. Anything from a
  request, a row or an archive is bound. All uses in the app were read against that on
  2026-12-17. A helper that takes SQL takes `impl SqlSafeStr`, not `&str`
  with the assertion inside, so each caller answers for its own string
  (the fixture helpers in `pg_tests` excepted).
- **TLS to the database is rustls with aws-lc-rs and the host's CA store**
  (`tls-rustls-aws-lc-rs-native-roots`). Don't add another sqlx `tls-*`
  feature: with a ring one enabled too, sqlx picks ring.
- **Migrations** live in `migrations/` (sequential `NNN_name.sql`), auto-applied at API
  startup via `sqlx::migrate!()`. Add a new numbered file; never edit an applied migration.
- CI validates migrations against `postgres:16` with `sqlx-cli` **pinned to 0.9.1** to
  match the `sqlx` dependency: bump both together.
- **A migration's test stands on the schema before it** (2026-11-15):
  `#[sqlx::test(migrations = false)]`, then
  `apply_migrations(&pool, |v| v < N)`, seed, run N, compare, then
  `|v| v > N` before any repo call. Rebuilding the old shape by hand on a
  fully migrated database hides everything the migration does that a
  second run leaves alone (a changed default, a dropped index): the
  053 test missed both until it was rewritten this way.
- **Data backfills that need Rust logic** (#143): put them in `api/src/backfill.rs`,
  not SQL regex. Each one claims a `data_backfills` row in its own transaction
  (`INSERT … ON CONFLICT DO NOTHING`; claimed = `rows_affected() == 1`), so it runs
  once even with two instances starting. It reuses the tested `common` parser, and
  failures roll back and retry on the next start.
  - A rewrite of user content snapshots the old body into `node_versions` first.
  - It sets `SET LOCAL ember.keep_updated_at = 'on'`, so the
    `touch_updated_at` trigger leaves `updated_at` alone.
  - Test it in `pg_tests` with nodes inserted by raw SQL.
  - `status_into_brief` (2026-11-11) is the second one: a project's
    Status section becomes its Brief. It dates the Brief by the node's
    `updated_at`, not by now: a backfill must not make old words look
    fresh. Give a backfill's snapshots their own `created_by`
    (`system:backfill-…`).

- **Dates and times are `common::when`** (2026-12-04; chrono is gone,
  RUSTSEC-2026-0543): `Timestamp` (UTC; sqlx `timestamptz`), `TimeOfDay`
  (`time`), and `time::Date` (`date`). Their text is chrono's, which every
  tab, archive and webhook already reads: `Timestamp::rfc3339()`
  (fraction of 0/3/6/9 digits, `Z`), `HH:MM:SS`. Never serialize a
  `time::OffsetDateTime` or `time::Time` directly: their serde form is
  another one. Parse a typed day with `when::parse_date`, format with
  `Strf::strf`. Don't add chrono back.

## Errors are JSON (#412)

- Every error body is `{"error": "…"}`. `ApiError` writes its own; the
  layer `error::json_refusals` (routes/mod.rs, outside the routes) turns
  a client error in plain text (axum's extractor rejections, the rate
  limiter) into the same shape, keeping status and headers. The message
  is the extractor's ("missing field `from`"): it goes back to the
  caller only and is never logged.
- An unknown path stays a bare 404 (no body): a token learns nothing.
- Don't answer an error with a `String` or `&str`: it would be text, and
  the layer would wrap it; return `ApiError`.

## Optimistic concurrency (#161 follow-up)

- `PUT /nodes/:id` takes an optional `expected_updated_at`. When it is set, the
  `UPDATE` adds `AND ($8::timestamptz IS NULL OR updated_at = $8)`. No row
  means a missing node or a stale version: the repo checks `EXISTS` and
  returns `EmberTroveError::PreconditionFailed`, which the API sends as
  **412**. 409 stays reserved for duplicate titles.
- The version check runs **after** `require_editor`, so a viewer or a
  stranger can't use 412 vs 403/404 to probe a node. The stub repo in
  `tests.rs` 412s on any precondition; it proves authZ comes first.
- `updated_at` is the version (the `touch_updated_at` trigger). Only node
  writes bump it (`update`, `set_pinned`). Anything new that writes `nodes`
  moves the version too: the editor then sees its own text at a new version
  and re-sends, at one extra round trip.

## Edge write rules (#224)

- `POST /edges` checks access first: editor on the source, and on the
  target **editor for `contains`** (it claims the child's one home) and
  viewer otherwise. Only then come the kind rules
  (`common::ontology::edge_kind_violation`) and the repo's structural rules
  (`structural_refusal`: a second home, a loop). All refusals are 422 with
  `EdgeRefusal::message()`, which names no node.
- The structural checks and the insert share one transaction holding
  `pg_advisory_xact_lock(hashtext('ember.edges.' || type))` for acyclic
  types (`EdgeType::is_acyclic`). Without it, two concurrent inserts close
  a loop: `concurrent_inserts_cannot_close_a_loop_together` fails every
  run with the lock removed.
- The loop check is a recursive CTE with `UNION`, so a legacy loop
  terminates. The home check skips the same parent, so a repeat stays a
  409 duplicate.
- `DELETE /edges/:id` refuses a `wiki_link` with 422 (#281, §6.6): it
  mirrors `[[Title]]` in the text, and sync would put it back. The check
  comes **after** the rights check, so a stranger still gets 403 and
  learns nothing about the type. `EdgeType::is_machine_owned` is the one
  rule; create, convert, `LinkRef::removable` and the UI's remove
  controls all read it.
- `DELETE /edges/:id` for `contains` and `related_to` accepts an editor of
  **either** end (one home must never trap a child; `related_to` has no
  direction). Other types stay source-editor only. The rule is
  `EdgeType::deletable_from_target`, shared with convert and Data health.
- `POST /edges/:id/convert` (#228) is decided by `common::edge::convert_ends`:
  rights to delete the old link come first, then the conversion is checked
  (only to `references` / `related_to`, never from a wiki link), then the
  rights to create the new one. The route reads each end's rights with
  `end_rights`: only a 403 means "no", and any other error propagates. The
  repo deletes by id **and** type, so a link changed since the checks is a
  404, and inserts with a bare `ON CONFLICT DO NOTHING`, so an existing
  link absorbs it.
- Data health edge items carry `links: Vec<LinkRef>`, judged by ownership
  like #216's memberships. `LinkRef::removable` and `convertible_to` reuse
  the API's rules, so a button is only offered when the call would pass.
- `related_to` is stored once per unordered pair (#226): the partial
  unique index `edges_related_to_once` on `LEAST/GREATEST(source, target)`
  answers a reverse insert with the same 409 as a duplicate. Restore folds
  pairs with `common::edge::fold_related_pairs`, migration 041's rule; the
  041 pg test asserts the two agree. Tests that need a legacy both-ways
  pair call `allow_legacy_related_pairs` (drops the index).
- One home per node (#228): the partial unique index `edges_one_home`
  (migration 042) on `target_id WHERE edge_type = 'contains'`. A second
  home is still refused first by the locked check (422 `SecondHome`), and
  `create` maps the index to the same 422. Restore folds homes with
  `common::edge::fold_homes` (oldest kept, others into
  `edges_removed_042`), migration 042's rule. Tests that need two homes
  call `allow_legacy_homes`.
- `GET /nodes/:id/home` names the parent only to someone who can view it.
  A hidden home goes to the child's **editors** as `node: null` (owner
  decision, #228), and to viewers not at all. `PUT` checks editor on the
  child, then editor on the new parent, then the kinds; the repo checks for
  a loop under the `contains` lock and deletes every other home, hidden
  ones included (§6.1).
- The restore preview counts rule breaks with
  `common::data_health::graph_rule_counts` and warns; it never refuses
  (owner decision).

## Email is identity (S8a, #353; ONTOLOGY §7.1)

- **The rule is the database's** (migration 056): the trigger
  `people_email_identity` refuses a write that gives a person an address
  another person of the same account lists. It is a trigger and not a
  unique index because people who shared an address before it stay as
  they are (owner decision, 2026-11-18): only an address **new to that
  person** is checked (`person_email_collisions(owner, self, old, new)`).
  A unique key can't replace it as the data is (`emails` is a JSONB
  list, and a key can't span list elements across rows): that takes a
  `person_emails` table, once the **admin** count of `shared_email` is
  zero and no person lists an address twice (Data health does not list
  those).
- **The key is `person_email_key`**: `lower(btrim(v) COLLATE "C")`, with
  the twin `common::person::email_key`
  (`the_database_and_the_app_agree_on_what_the_same_address_is`). ASCII
  only, so every installation's collation gives one answer. Never
  compare addresses any other way (`lower()`, `to_lowercase()`).
  `valid_email` keeps out wrappers and the usual invisible characters
  (`not_in_an_address`), because the key compares text exactly. It does
  not make look-alikes impossible: a letter of another script, or an
  accent typed on its own, is a different address.
- **Key what is stored, or trim first.** `normalize` trims a value with
  `str::trim` (every kind of white space) before it is stored;
  `email_key` takes off spaces only, like the database. So anything that
  keys text a person has just typed trims it first (the editor's
  `typed_key`). A 409's `matches[].email` is the other person's stored
  spelling, not what was typed.
- **"One address, once" is the API's rule**, in `normalize`
  (`PersonError::DuplicateEmail`), not the trigger's. A restore brings
  back a person who has one twice, and anything that joins two people's
  lists (the merge tool) removes repeats by key itself.
- **A person save carries its version** (S8c): `PUT /people/{id}`
  takes `expected_updated_at`, checked in the statement that writes
  (412, `PERSON_CHANGED`). A save that sends none still goes through,
  **except** over a person someone was merged into (they have an
  alias): that is a tab from before the merge. S8b's carry-over is an
  ordinary edit made in the browser (`common::person_carry`); it added
  no route.
- **Routes**: `save_unless_it_collides` reads who has the address
  (`PersonRepo::email_collisions`), writes nothing if anyone does, and
  answers the database's own refusal (`AlreadyExists`, a raced save) by
  reading again. Always a 409 with `DuplicateWarning`, even with no
  match left: the app reads every 409 on a person save as that body.
  `?confirm=true` is read by no route.
- **SECURITY: per account, no admin bypass.** The collision function,
  its lock, the 409, the Data health rule, the admin count (`PARTITION
  BY owner_id, k`) and the restore preview all keep to one account. An
  id that isn't the caller's finds nothing, so the save answers 404.
  The trigger's error has a fixed message and no detail; never format a
  person write's error with `{e:?}`.
- **Anything new that writes `people`** is covered by the trigger, and
  must follow its order: the row first, then the account's advisory
  lock (`ember.person_emails.<owner>`). A transaction that writes
  **several** people (the merge tool) locks every row it will write
  first (`FOR UPDATE`, in id order) and sets a `lock_timeout`: any other
  order can deadlock with an ordinary save, which answers a 500.
- **A new address is written under READ COMMITTED only**: the check
  needs a fresh look after the lock. Under any other isolation the
  trigger refuses (`0A000`). Never write people on a snapshot
  transaction.
- **Restore**: `restore_into` locks `people` against writers
  (`SHARE ROW EXCLUSIVE`) and sets `SET LOCAL ember.restoring_people =
  'on'` around its people inserts only, so an archive's pairs come back.
  `SET LOCAL`, never `SET`: a plain one leaves the rule off on a pooled
  connection (`people_who_share_an_address_come_back_from_a_restore_and_are_listed`
  reads the setting back). A `COPY`, or a data-only `pg_restore` into a
  schema that already has the trigger, fails on old pairs without it
  (`PGOPTIONS='-c ember.restoring_people=on'`); a full `pg_restore`
  loads the rows before it creates the trigger.
- **Old data**: a person with one address twice from before 056 gets a
  422 on every edit until one is taken off, and Data health does not
  list them (production had none). A 409's `matches` can name one
  person twice when they list the address twice.
- **An older image does not start on a database that has 056**: sqlx
  refuses an applied migration the binary doesn't know
  (`VersionMissing`). Rolling back is the VM snapshot, which takes the
  trigger with it.
- Tests that need a pair call `people_who_share` (it uses the restore's
  setting); the migration test follows the 053 pattern.

## Notifications (#433)

- **Worked out on read, never by a sweep.** `GET /notifications?today=`
  takes the browser's day (`plausible_today`: within a day of UTC, else
  422) and builds the list from reads that exist already
  (`routes/notifications.rs::current`): the Calendar's tasks
  (`list_by_due_range`, reader-bound) and events (`EventRepo::list`), the
  owner's birthdays, tokens and Data health, and, for an admin, the newest
  automatic backup. Trove stores no time zone: a job on the server can't
  know anyone's "today". Don't add one without an owner decision.
- **The rules are `common::notification`**: which items exist
  (`task_due`, `event`, …), their key, tier, words and link, the order
  and the unread count (`assemble`). `task_due` leaves out a task of a
  parked or closed Project (`MyDayTask::set_aside`, #485), not a Waiting
  one: any new daily list of tasks asks the same. A new kind adds a constructor there
  and a line in `current`; its key holds ids and a day, never words.
- **SECURITY: the caller's own, no admin bypass.** Every read passes
  `&claims.sub` (tasks also `subject_scope` for the node title's
  visibility only). A new source must already hold its reader's rule of
  sight: the bell must never show what the source's own page would not.
- **Only marks are stored** (`notification_marks`, migration 074): read
  and dismissed per `(subject, key)`. A write recomputes the list and
  marks only keys on it (`markable`), so no row holds a key the caller
  made up; a dismiss of anything else is the same 204. Marks are pruned
  after `MARK_KEPT_DAYS` by the daily loop, purged with the account
  (SETTINGS), and never backed up (screen state, like Recent).
- No token reaches `/notifications` (not in `api_token::ROUTES`).
- Nothing about a notification goes to a log with its words.

## Vault references (#417; ONTOLOGY §5.1)

- `[name](vault:slug)` in any Markdown text. `common::vault` is the one
  reader (`references`, `malformed`, `legacy`, `convert`,
  `as_plain_text`); never scan for `](vault:` anywhere else. Nothing is
  stored apart from the text: no table, no sync, no backup field.
- **SECURITY: a reference holds no address.** The URL a click opens is
  `Provider::open_url`, from the reader's registry by slug, `{name}`
  URL-encoded and held to `is_web_url`. Don't add a per-reference URL (a
  planted chip would open a look-alike sign-in page; the owner's
  "optional item URL" was left out for that, #417 review).
- **No value, ever.** No route takes, stores or sends a secret's value,
  and no vault is contacted. The name is plain text in the body, like any
  other words.
- The export writes a reference as `Display: "name"` (decision 6), which
  `legacy` reads back; `convert(as_plain_text(x)) == x` is tested.
- **Data health** (`repo/data_health.rs`, `vault_reports`): the owner's
  own bodies only (`owner_id = $1`, never a shared node: the Convert fix
  rewrites the body), narrowed in SQL by `vault_patterns()` (the
  scanners' own words, bound as an array), read in Rust **after** the
  snapshot commits. The admin gets counts. Notes are not scanned yet.
- Convert is the page's ordinary `PUT /nodes/{id}` with
  `expected_updated_at` (412 on a change meanwhile; the old body stays in
  Versions). There is no conversion route.
- **The registry is the reader's** (part B): `common::vault::Registry`,
  the presets and the reader's own vaults. Every function that reads a
  provider takes one (`malformed`, `legacy`, `convert`, `as_plain_text`):
  Data health reads each body against **its owner's** vaults
  (`vault_reports(bodies, registry_of)`; the admin's counts group by
  `owner_id`), the export against the exporter's. Never the writer's: a
  slug in a shared text resolves per reader, or is copy-only.
- **An account's own vaults** (`vault_providers`, migration 073;
  `repo/vault.rs`, `routes/vaults.rs`):
  - **SECURITY: owner only, no admin bypass, no token route.** `VaultRepo`
    takes the owner as `&str`; the routes pass `&claims.sub`. Another
    account's id is the same 404 as a missing one.
  - The rules are `common::vault::checked_vault`, run **in the repo**
    after `pg_advisory_xact_lock(hashtext('ember.vaults.' || owner))`,
    against the account's vaults read under it: two saves at once can't
    give two vaults one word
    (`a_vault_is_its_owners_and_two_saves_cannot_share_a_word`).
  - A vault's words are its name (ASCII lower case) and its slug; none may
    be a preset's slug or alias or another vault's word, so `words()`
    never gives one word two providers.
  - The slug is `slug_for(name)` at creation and never changes (texts
    hold it). `PUT` changes the name and the address, and requires
    `expected_updated_at` (412).
  - The address is `https` only, no user info, `{name}` never in the host;
    `VaultInput`'s `Debug` shows nothing and the repo drops the driver's
    message: never log an address.
  - `ILIKE` patterns of a vault's words go through `escape_like` (a name
    may hold `_` or `%`).
  - Backup format 23: `vault_providers: Option<Vec<VaultRecord>>`, read
    by `repo::vault::list_all_on` in the snapshot. `Some` replaces them
    with what `vault::restorable` lets through; `None` leaves the live
    ones. Purge: `SETTINGS`.

## Mentions of people in text (S9, #360; ONTOLOGY §7.3, §14)

- The syntax is `@[label](person:<id>)` and `common::mention::mentions`
  is its only reader (code and wiki links are skipped; one spelling of
  an id). The label is never used to find anyone.
- **A token is real only if it has a row** (`node_mentions`,
  `note_mentions`; migration 057). Without a row nobody is named for
  it. A person's id is not a secret (a sharee sees it in a shared
  Project's People list and in the raw text), so the rows, not the
  tokens, are what counts.
- **SECURITY, rule 1: who may make a row.** A save makes a row only
  for a mention **it adds**, of the saver's own person:
  `repo::mention::sync_body_on(conn, node, mentioned, make, saver)`,
  where `make` is `common::mention::added_mentions(old body, new
  body)` (a person the new text mentions more often than the old), and
  the insert is one `INSERT … SELECT … WHERE p.owner_id = $saver`.
  - Never "every token of the saver's people in the body". A co-editor
    can plant a token with the id of the owner's person, hidden in a
    comment; the owner's next save of that body must not make it real
    (found by the review of #361;
    `a_planted_token_is_never_made_real_by_its_owner`).
  - Never the node's owner's people, never "any person that exists".
  - A row whose token is still in the text is kept, whoever made it; a
    row whose token left is deleted.
  - **A version put back makes none** (`NodeRepo::restore_body`, not
    `update`): its text is not something the restorer typed. **A copy
    carries only the copier's own mentions that were real on the
    source** (`NodeRepo::duplicate`, not `create`). Anything else that
    writes a body with text its caller did not type goes the same way.
  - So a mention can go unresolved and stay so until its person's owner
    mentions them again (takes the token out and puts it in, in saves
    of their own). It understates; it never reveals.
  - A note has one writer, its author, so `sync_note_on` makes a row
    for every person of the author's the note mentions.
- **SECURITY, rule 2: to whom a person is named.** `named_to` in
  `repo/mention.rs`: to their owner, and to another reader only while
  the person's owner can still open the node
  (`owned_or_granted("n", "p.owner_id")`, a column, never a bind).
  Otherwise a co-editor could mention their own contact in someone's
  node, lose access, and the owner would keep reading that contact's
  name.
- **The reader is a `&str`, never an `Option`**, in `for_node` and
  `for_notes`: an admin reads names as themself. (An admin may open
  every node and is told the names in it, as for memberships: owner
  decision of 2026-11-18, "a sharee, the admin". Still no way into the
  registry.) Rule 2 reads `permissions`, as every rights check does, so
  a suspended account's people stay named where it still holds a
  grant. Only `mentioned_in`
  takes `subject_scope` (which nodes to list; the person is the
  caller's own, checked first with `PersonRepo::get`).
- **There is no lookup of a name by id, and none may be added.** Names
  ride on the text's own answer (`ViewedNode.mentions`,
  `ReaderNote.mentions`, `SavedNote`), after that route's access check,
  and for the **caller**, never for a note's author (a node's owner may
  restore someone else's note).
- **The sync runs in the transaction that writes the text**, inside the
  four statements that write it: `insert_node`, `PgNodeRepo::save`
  (behind `update` and `restore_body`), `insert_note`,
  `PgNoteRepo::update` (and `correct`, a token's edit, #520). A new statement that writes a body or a note's
  text calls the sync on the same connection. (The wiki-link sync runs
  after the commit; that is fine for edges, which the text can rebuild.
  A mention row can't be rebuilt: it records who saved.) A save syncs
  only when the request carries a body.
  - The exceptions are the two old backfills (`backfill.rs`), which
    write `nodes.body` with raw SQL and sync nothing. They have run on
    every installation, and their texts are from before mentions
    existed. A new backfill that writes a body must drop the rows of
    tokens it removes (it can make none: nobody is saving).
  - **The scan happens before the transaction opens** where the text
    is at hand (`mentioned_ids` of the new body), and the scanners are
    linear (`wikilink::covered`; `a_megabyte_of_the_worst_input_is_
    scanned_at_once`). They were quadratic on hostile input, and inside
    the transaction that held a pooled connection and the row for the
    whole scan. Keep any new scanner linear, and keep CPU out of a
    transaction.
  - The insert comes before the delete: it locks people, the delete
    locks rows here. The other order could deadlock with an account
    purge.
- The insert locks the people it reads (`FOR KEY SHARE`): a person
  deleted mid-save then costs the save nothing
  (`a_person_deleted_during_a_save_loses_no_save`).
- A note in the trash keeps its rows; every read joins
  `nn.deleted_at IS NULL`.
- Nothing about mentions goes to History or a webhook, and the node
  deletion preview doesn't count them (derived, and per reader).
- Backup format 14 carries the rows; a restore takes back only those
  `BackupData::restorable_mentions` lets through (the text has the
  token, the person is in the archive, a note's row is its author's
  person).
- **Aliases (S8c, #363; migration 058).** A merge deletes one person
  and leaves their id in `person_aliases`, standing for the one kept.
  **No text is rewritten** (owner decision, 2026-11-19), so a token can
  hold either id, in bodies, notes and old versions, on nodes of any
  account. Rows are always of the living person. So:
  - every statement that compares a row with the ids a text holds goes
    through `stands_for` / `still_mentioned` (`repo/mention.rs`). A new
    one that compares `person_id = ANY($ids)` directly drops the row of
    a person mentioned by an old id;
  - **a read answers a person only under the ids the text holds**
    (`for_node(.., in_text)`, per note for `for_notes`;
    `HELD_IS_THEIRS`): their own, an alias, or both. With none, not at
    all, so a caller that forgets the ids gets nobody. Told of every id
    of a person named on one node, a reader learns two ids are one
    person and reads the name behind a token on another node, where
    rule 2 withholds it;
  - a text that holds only the old id never tells anyone but the
    person's owner what their id is now: `MentionName.links_to` (the
    real id) is set for the owner only, and no row is answered under an
    id the text does not hold;
  - only reads of a **text** resolve an alias. `/people/{old id}` is a
    404 on every route: a tab still open on the one who went must not
    write to the one kept;
  - the table is one step deep, always: a merge re-points the aliases
    of the one who goes, and a trigger refuses an alias that is a
    living person's id;
  - `make_shared_rows` runs twice at most: a save that waited on a merge
    finds the person gone, and sees the alias only when asked again.
- No report of tokens with no row ("leftovers") is built: an alias
  leaves none, and a deleted person's show as unresolved on the page
  (owner decision, 2026-11-19).

## Mentions in task titles (#426, slice 1)

- A task's title is a text with several writers, as a body is: the body's
  rule 1, unchanged. `insert_task` and `PgTaskRepo::update` call
  `repo::mention::sync_task_on` in the transaction that writes the title,
  with `make = added_mentions(old title, new title)` and the **saver**
  (`TaskRepo::update` takes it; the route passes `&claims.sub`). A save
  that sends no title syncs nothing. The rows are `task_mentions`
  (migration 075), never `node_mentions`: one text's rows are never read
  for another's. Body and title share `make_shared_rows` /
  `drop_shared_rows` through `Shared`.
- `update` reads the old title `FOR UPDATE` first, then writes, then
  syncs: the title's row, then people, then mention rows (the body's
  order).
- Rule 2 reads through the task's **current** node (`for_tasks` joins
  `node_tasks` and `nodes`): a moved task keeps its rows and is named to
  whoever its new node allows. A task in the trash names nobody and keeps
  its rows.
- Names ride on `ListedTask`, `MyDayTask` and `TaskSummary` (never on
  `Task`), filled by `routes::tasks::title_mentions` for `claims.sub`,
  after the route's own checks: the node's list, the three feeds, the
  dashboard's top tasks (and so Focus), and the bell (`name_feed`). A new
  route that answers a task list fills them the same way.
- The merge holds `task_mentions` rows after the body's and moves them
  like them. A backup carries them as `BackupMention.task_id` (format
  24); `restorable_mentions` keeps one only where the title holds the
  token and the task comes back as a task.
- Plain text built on the server from a title uses
  `common::mention::with_names` (names as told, else `@label`).

## Mentions in a Brief (#426, slice 2)

- A Brief has several writers (every editor of the Project): the body's
  rule 1. `PgBriefRepo::save_via` calls `repo::mention::sync_brief_on`
  in the transaction that writes the Brief, after its row is locked
  (node, then Brief, then people, then rows). The Brief's three fields
  are one text, `BriefFields::text` (a blank line apart; a token can't
  span two fields). A save that changes nothing syncs nothing. Rows are
  `brief_mentions` (migration 076), keyed by the node and cascading from
  `project_briefs`: a removed Brief takes its rows.
- **`make` is `common::brief::mentions_to_make`**: what the save added,
  **less any person the node's body holds as a token with no row**
  (`repo::mention::unreal_in_body`, read before the transaction opens).
  "Move Status section into Brief" is two ordinary writes from the
  page, so the server can't tell a move from typing; without this, a
  token a co-editor planted in the Status section would be made real by
  the owner's press. It understates (a person typed in the Brief whom
  the body holds an unreal token of), never reveals. Anything else that
  writes a Brief from text its caller did not type goes the same way.
- Names ride on `ProjectBrief::mentions`, per reader, filled by
  `routes::briefs::name_briefs` for `claims.sub` after the route's
  check: `GET` and `PUT /nodes/{id}/brief`, and the dashboard's cards
  (`dashboard_entries`, so Focus too). The backup reads none
  (`list_all_on`), and History's metadata never holds them
  (`superseded_metadata`). A new route that answers a Brief calls
  `name_briefs`.
- History's "replaced Brief" summary is `common::mention::plain`
  (`@label`): it is read by every viewer, so it names nobody.
- The merge holds `brief_mentions` rows after the task titles' and moves
  them like them. A backup carries them as `BackupMention.brief_node_id`
  (format 25); `restorable_mentions` keeps one only where the Brief comes
  back (its node is restored) and its text holds the token; the restore
  inserts them after the Briefs.
- "Mentioned in" counts it as `PersonMention.in_brief`.

## Mentions in captures and templates (#426, slice 3)

- **Owner-only texts keep no rows.** A capture and a template have one
  writer and one reader, their owner, so every token in them is one the
  owner typed. Their names are read on each answer with
  `MentionRepo::own_names(reader, held)`: the reader's **own** people
  only (`p.owner_id = $1`), through aliases (`HELD_IS_THEIRS`).
  `routes::own_mentions::name_own` fills `Capture::mentions` and
  `NodeTemplate::mentions` in every route that answers one. Never read
  them with `named_to` or for anyone but `claims.sub`.
- **Template writes are owner only, no admin bypass** (owner decision
  taken under the standing go-ahead, 2026-12-08): `write_check` in
  `routes/templates.rs` (403 for an admin, the 404 of `or_missing` for
  anyone else). An admin still reads them. Without it an admin could
  plant a token of another account's person in that account's template,
  and the owner's next node made from it is the owner's own save, which
  makes the row. `an_admin_reads_another_accounts_template_and_cannot_write_it`
  holds it; the stub panics on a write.
- Converting a capture, or making a node from a template, runs that
  save's own rule: the new text's mentions are added by its saver.
- A capture is never in "Mentioned in" (owner decision under the same
  go-ahead): it is not a node.

## Merging two people (S8c, #363)

- `GET /people/{kept}/merge?from={gone}` answers the plan
  (`common::person_merge::MergePlan`, with a token); `POST` carries it
  out if `confirm` is the token of the plan **as it is under the
  locks**. The rule for the result is pure, in `common::person_merge`
  (fields by `person_carry::carry_into`; what differs kept as one line
  in the notes; memberships joined). The route never works it out.
- **SECURITY: owner only, no admin bypass.** `&claims.sub`, never
  `subject_scope`. The people are read and locked by id **and owner**
  in one statement; fewer than two rows is "person not found", naming
  neither, whichever is missing and whoever it belongs to. Another
  account's id is never locked or waited on.
- **Lock order** (`repo/person_merge.rs`): the purge's advisory key and
  the restore's (`ember.restore`), both **shared**, before any row;
  then both `people` rows in id order, their `node_people` rows and
  their `node_mentions` rows.
  A purge and a restore delete what hangs on nodes before they reach
  `people`, the other way round from a merge: without the keys each
  can hold what the other waits for, and the one ended may be the
  restore. Anything new that deletes nodes and people in one
  transaction takes one of those keys alone, first.
- **No node is locked.** Memberships and mention rows move with
  `UPDATE … SET person_id`; only the changed foreign key is checked. An
  insert and a delete instead would lock node rows after people, and
  meet a body's save (node first, then people) head on.
- **Where a merge meets another transaction head on, the merge gives
  way** (three reviews of #364, 2026-11-20). No order of the merge's
  rows fits everyone: a node's delete reaches memberships and mention
  rows through its cascades, in an order that depends on the names of
  the database's triggers (it differs after a dump and load); a save, a
  copy and a note take a node or a note first and people after.
  - Once it holds a row, the merge gives each statement two fifths of
    `deadlock_timeout` (`person_merge::YIELDS`: `lock_timeout` **and**
    `statement_timeout`, since the first is per wait and three short
    waits in one statement outlasted a save), so it stops waiting
    before the database looks for a deadlock and ends someone. It is
    tried once more, and then answers 409 "try again". The save or the
    delete it met goes on untouched. (A wait for a restore or the
    account's purge is not such a meeting: it is answered at once.)
  - Tests that stop a merge on a row and then let it meet something
    run on `slow_to_look_for_deadlocks` (pg_tests; four seconds): at
    the usual one second the merge has 0.4 s, twice, and a busy machine
    uses that up before the meeting. Not longer than the five seconds
    the merge gives its keys: at ten, the tests passed with the giving
    way taken out. **Run "the merge does not give way" as a deliberate
    break after any change to them.**
  - **Do not fix a deadlock with the merge by adding a lock somewhere
    else.** Each of three tries did: a hold on the people a body
    already mentions made a co-editor's save meet the account purge; a
    lock on the purge's people to answer that put the purge out of step
    with a restore and with a note's save; a guessed reordering of the
    merge's own statements was the reverse of a node delete's. A lock
    added to fix one race is a new edge in everyone else's order.
  - Not a promise: a merge that has already made the other wait for
    most of a second, through several short waits of its own, can be
    late. The database then ends one of the two, as it would have.
- **A save that meets a merge decides after it, not during it.** A
  statement reads its tables before it waits on a row, so one statement
  that both waits and decides sees the world from before the merge.
  What must not happen is a wrong result; these are for that, not for
  lock order:
  - the merge holds the body rows (`node_mentions`) of its two people
    before it moves any, and a body's save holds **the rows it is
    about to delete** in a statement of its own before it deletes them
    (`drop_shared_rows`). Without both, a save that takes the kept
    person's token out and leaves the other's left a real mention with
    no row;
  - **a save holds nothing it would not hold anyway, only sooner, and
    in the same order.** A hold on every person the node mentioned,
    then on every row of the node, then on the right rows in id order,
    each met the account purge head on (a purge deletes its
    people's rows one person at a time, in the order it meets them).
    A save never holds a person it does not add a mention of, never
    one of another account, and never a row it leaves alone;
  - a copy holds the copier's own people on the source, in a statement
    of its own, before it copies rows;
  - `PersonRepo::update` takes the table lock its write needs, then the
    person's row (by id **and owner**), each in a statement of its own,
    before the `UPDATE`. Without the row, a save with no version that
    waited on a merge wrote the old card over it. Without the table
    lock first, a restore's lock on `people` fits between the two;
  - **a save's statements have no `ORDER BY`**: they take people and
    rows in the order `main` takes them (the scan's: as the rows lie,
    or by name in a small table never analyzed, as in the tests).
    Putting them in id order, to match the merge, changed the
    order one save's rows lie in the table, and so the order a later
    save deletes them in, and that met the account purge where `main`
    does not. Only the merge sorts what it locks, and the merge is the
    one that gives way;
  - a note's save makes all its rows again each time, and asks twice
    as a body's does (`sync_note_on`, `make_shared_rows`): a statement
    that waited for a merge finds the person gone and sees the alias
    only when asked again. Asked once, a note written during a merge
    had no row for its mention until its next edit.
- The one who goes is deleted **before** the kept person is written:
  the email rule must find their addresses free. An address a third
  person lists is left out (`report.someone_elses`), not taken.
- Refusals (a list over 10, notes over 10,000, a joined membership note
  over 2,000) are 422 in words; a changed plan is 412; a restore or the
  account's purge still running after 5 s (one wait, not tried again),
  or a row still held at the second try, is 409 "try again".
- The plan's `mentioned_in` is counted in the route with
  `subject_scope`, as the person's "Mentioned in" list is: a raw row
  count would tell of nodes the caller can no longer open. It is not
  in the token.
- Nothing about a merge goes to History or a webhook.

## The mixed graph (S13, #390; ONTOLOGY §6, §12)

- `GET /graph` answers, beside the nodes, the caller's People and
  Companies (names), the tasks still to do on the nodes drawn, the links
  and the caller's kept places. The links are the rows that exist
  (`node_people`, `person_companies`, `node_tasks.node_id`): **nothing is
  stored as a relation for the graph**. A new kind of link reads a row
  that already exists, or is a decision.
- **SECURITY: two scopes in one answer.** People, Companies, the
  memberships' people, the links to companies and the kept places are
  read for `&claims.sub` (`owner: &str`), never `subject_scope`: no admin
  reads another account's registry. Tasks and the nodes of memberships
  keep the nodes' scope (`subject_scope`, `visible_among_many`), so a
  task is drawn exactly where its node is. The route test
  (`the_graph_draws_the_callers_own_people_and_the_tasks_of_its_nodes`)
  checks every read's scope for an account and an admin.
- A link is answered only when both its ends are (`common::graph::drawn_links`),
  and a kept place only for a drawn vertex (`drawn_positions`).
- **Kept places** are `graph_vertex_positions` (migration 065): one
  foreign key per kind, each cascading. A person's and a company's key
  names the row by `(id, owner_id)`, so no writer can keep a place in one
  account's graph for another's. A task's place is per reader and has no
  such key: the write joins `visible_to` itself. A write that meets a
  vertex deleted meanwhile (23503) is asked once more. Each kind is
  written in id order.
- The purge deletes them with the account's settings (`SETTINGS`); a
  place for a task on someone else's Project would outlive it otherwise.
- **Backup format 22**: `graph_vertex_positions: Option<Vec<BackupVertexPosition>>`.
  `None` puts the live ones back (read before anything is deleted). Each
  comes back only where its vertex is there and, for a person or a
  company, is the place's own account's (`insert_restored_vertex_position_on`).
- Mentions are not drawn (owner decision, #390): who is named to whom is
  per reader (S9).

## Companies (S10a, #368; ONTOLOGY §8)

- A company is a registry entity like a person: `companies` (migration
  059), `common::company`, `repo/company.rs`, `routes/companies.rs`.
  This is the core record (owner decision, 2026-11-28). Relationship
  labels, a parent company, a logo and account numbers are later
  slices. Links to people, and what the free-text `people.company` line
  became, are S10b: "People linked to Companies" below.
- **SECURITY: owner only, no admin bypass** (§14). `CompanyRepo` takes
  the owner as `&str`, never an `Option`; every statement of the trait
  but `list_all` has `owner_id = $n`; the routes pass `&claims.sub`,
  never `subject_scope`. Only the backup and the restore cross accounts
  (`list_all_on`, `insert_restored_on`, `restore_companies`' delete). A foreign id is the
  same 404, in the same words, as a missing one (`not_found()` names no
  id), and a 412 is told apart from a 404 only for the owner.
  `someone_elses_company_reads_exactly_like_a_missing_one_to_an_admin_too`
  and `a_company_round_trips_and_is_its_owners_alone` hold it.
- **Never shared.** The body is Markdown that only its owner reads, so
  it may be rendered with `render_markdown_plain` and nothing of another
  reader's rides on it. Sharing a company would need the whole of the
  mentions review (S9) again.
- **The domain is a warning, never a refusal** (§8.1; owner decision:
  keyed on the website only, never an email address). No company save is
  answered 409, and there is no `?confirm`. `common::company::domain_key`
  is the only reader of a website's host; the repo stores its answer in
  `companies.domain_key` with every write (create, update, restore), and
  `same_domain` compares that column. Don't parse an address in SQL, and
  don't add a unique index on it.
- **No typed text in a query string.** The list answers all of the
  owner's companies as `CompanySummary` (the names, industry, website
  and description; no contact detail, key link or body) and the page
  filters them with `CompanySummary::matches`; the domain check is a POST with the
  website in its body. So an account holds at most `MAX_COMPANIES`
  (checked in the insert; a bound on the list's answer, not a quota:
  creates made at once can each pass at the last place, and a restore
  brings back what its archive holds).
- **`PUT` requires `expected_updated_at`**, checked in the statement
  that writes. There are no old tabs to excuse a save without one. It
  is compared exactly, at the database's microseconds: a client sends
  back the `updated_at` it read, digit for digit.
- **Text that spans lines refuses a NUL** (`person::storable`: a
  company's body, an address, a person's notes). Postgres stores none,
  and the save was a 500 (review of #368). A new multi-line field calls
  it.
- **A restore lands a company as the archive has it**, apart from the
  addresses `Company::restorable` leaves out. One that breaks a CHECK
  (only a hand-edited archive holds one) fails the restore, as a person
  does; the error names the constraint, never the row. The domain
  warning names at most 20 others (`SAME_DOMAIN_SHOWN`).
- **Lock order**: the purge deletes an account's companies before its
  nodes, and a restore replaces them last, as both already do with
  captures and people. Nothing waits on a company but another write of
  the same row, so the restore takes no table lock on `companies`.
- **A website and every key link pass `is_web_url`**, with a host and no
  white space or character that takes no space on screen
  (`valid_web_address`). The page links them. A restore applies the
  same through `Company::restorable`: an archive is a file someone can
  edit.
- **A company's emails are not under the People identity rule** (§7.1
  sends shared mailboxes here). They keep a person's list rules
  (`person::contact_points`: shape, one preferred, no address twice in
  one list), and two records may list one address. Migration 056's
  trigger is on `people` only.
- A validation message names a field and a limit, never a value
  (`CompanyError`'s `Display`): it reaches a log.
- Nothing about a company goes to History, a webhook, the activity log,
  search or the export.
- **Purge and backup**: `AccountRepo::purge` deletes them and
  `deletion_preview` counts them (`PurgeCounts.companies`). The backup
  reads them in its snapshot (`repo::company::list_all_on`);
  `BackupData.companies` is an `Option`: `None` (before format 16)
  leaves the live ones alone, `Some` replaces them
  (`backup::restore_companies`). Anything later that hangs on a company
  (a link to a person) must decide what `None` means for it.

## People linked to Companies (S10b, #373; ONTOLOGY §8.1)

- A link is a row of `person_companies(person_id, company_id, owner_id,
  title, created_at)` (migration 060), one per pair. The rules are
  `common::company_link`; the SQL is `repo/company_link.rs`.
- **SECURITY: both ends are the caller's own, no admin bypass.**
  `CompanyLinkRepo` takes the owner as `&str` and every statement binds
  it; the routes pass `&claims.sub`. A foreign person or company is the
  same 404, in the same words, as a missing one, and the message names
  no id. **The database enforces "one account"**: each foreign key
  names its row by `(id, owner_id)`, so no writer (a route, a restore,
  a backfill) can tie one account's person to another's company. Don't
  replace them with single-column keys.
- **A link never rides on `Person`, a membership or a mention.** `Person`
  is what a membership carries to a sharee after redaction; links have
  their own answers (`/people/{id}/companies`, `/people/company-links`,
  `ViewedCompany.people`).
- **The link replaces the line** (owner decision, 2026-11-29):
  `replaces_line` says whether a link stands for the person's own
  company line (the line names that company by `names_company`). Then
  `put` clears `people.company` and `people.position`, and the position
  becomes the title unless one was given. A line that names something
  else stays. `PUT` replaces the title (absent or blank clears it).
- **Nothing in SQL compares lines.** `name_key` (white space, ASCII
  case) is the only reader of "the same line"; the repo reads the
  account's lines and decides in Rust, under the row locks. Don't add a
  `lower(btrim(company))` to a query or a key column: the Rust and SQL
  notions of white space differ.
- **No company is ever made from a line without its owner's request.**
  `suggestions` is a read (one `REPEATABLE READ` snapshot for its two
  reads). `link_line` is the one write: it refuses when nobody carries
  the line (422), and only then creates a company, so a stale click
  leaves no empty company. A person at `MAX_LINKS_PER_PERSON` is
  skipped and keeps the line; one who has the link keeps its title.
- **No typed text in a query string**: the line travels in the POST's
  body, and a refusal names a field and a limit, never the line or a
  title.
- **Lock order** for `put`, `link_line` and the company delete:
  1. `begin_write`: `lock_timeout`, then the account's purge key and the
     restore key, both **shared** (a purge deletes people before
     companies, a restore replaces people first and companies last: the
     other way round);
  2. the company's row (`hold_company`, `FOR KEY SHARE`; the delete
     takes `FOR UPDATE`);
  3. `lock_people_table`, then the people rows in id order;
  4. the link rows.
  A lock not had in time is 409 "try again" (`write_failed`). The merge
  holds its people and then their link rows, never a company's row.
  `a_link_to_a_company_being_deleted_finds_none` fails without the hold
  in step 2 (checked 2026-11-29).
- **`CompanyRepo::delete` writes people**: each linked person with no
  line gets the company's name, and their title as the position where
  they have none; then the company goes and the cascade takes the
  links. It follows the people write order (rows first, in id order,
  under READ COMMITTED). `remove` (one link) writes no person.
- **The merge** (`repo/person_merge.rs`): links are read and held after
  the memberships; `merge_links` decides; the token holds
  `links_fingerprint`; a shared company keeps the kept link (a blank
  title filled); the rest move by `UPDATE … SET person_id`. Over the
  limit together is `MergeRefusal::TooManyCompanies`. The kept person's
  blank line is still filled from the other's, even when it names a
  company the kept person is linked to: it then shows as a suggestion.
- **Backup format 17**: `person_companies: Option<Vec<LinkRecord>>`,
  read by `repo::company_link::list_all_on` in the snapshot. Every
  restore deletes the people, and the cascade empties the links. `Some`
  replaces them; `None` (before 17) puts the **live** ones back, read
  before the people are deleted (the Focus rule). Either way only what
  `company_link::restorable` lets through, against the people and
  companies **as the database holds them after the restore**: both ends
  there, both of the link's own account, a pair once.
- **Purge**: the links go with the account's people (cascade); the
  sweep test covers `person_companies.owner_id`.
- Nothing about a link goes to History, a webhook, the activity log,
  search or the export.

## Company account numbers (S10c, #376; ONTOLOGY §8.1, §14)

- A row of `company_accounts(id, company_id, owner_id, label, number,
  key_fingerprint, …)` (migration 061). `number` is ciphertext. The
  rules are `common::company_account`; the SQL is
  `repo/company_account.rs`; the key is `api/src/data_key.rs`.
- **The data key** is `DATA_KEY` (64 hex), its own key, never
  `COOKIE_KEY` (owner decisions, 2026-11-29). AES-256-GCM from
  `aws-lc-rs`, a random nonce per value, stored as
  `nonce || ciphertext || tag`.
  - Unset or blank: the feature is **off** (`state.data_key` is `None`).
    Add, change-the-number and reveal answer 422
    (`company_account::UNAVAILABLE`), decided before any lookup. Never
    fall back to plain text.
  - Set and malformed: startup stops. The error names the variable and
    the rule, never the value.
  - It protects a backup archive, a dump, an SQL read and the
    database's log. Not someone who holds the running machine. Don't
    describe it as more.
- **A value is sealed for its place** (`data_key::Place`): kind, owner,
  company id, row id, as associated data. Bytes copied to another row
  or account do not open. `ACCOUNT_KIND` and `FINGERPRINT_OF` are part
  of every stored value: changing either orphans them all.
- **The route seals; the repo never holds a number.** The row's id is
  chosen in the route (it is part of the place). `Sealed`'s `Debug`
  shows a length; the request types' `Debug` shows nothing. The route
  tests' stub panics on a number in the clear.
- **A number is answered by one route**, `POST
  /companies/{id}/accounts/{account_id}/reveal`, with `Cache-Control:
  no-store`. A POST on purpose: no URL holds it and nothing caches it.
  `CompanyAccount` (the list, and every write's answer) has no field
  for it. Don't add the number to `ViewedCompany`, a summary, search,
  History, a webhook, the activity log or the export.
- **SECURITY: owner only, no admin bypass.** `CompanyAccountRepo` takes
  the owner as `&str`; a row is found by id, company **and** owner. A
  foreign company or row is the same 404, in the same words, as a
  missing one. The foreign key names the company by `(id, owner_id)`,
  so no writer can hang one account's number on another's company.
- **`key_fingerprint`** says which key made a row (`DataKey::fingerprint`,
  an HMAC of a fixed label: not a secret). `readable` in the list is
  "this installation's key made it". A row of another key is kept and
  shown as unreadable (422 `UNREADABLE` on reveal), never deleted: the
  right key brings it back. A matching fingerprint that still fails to
  open is logged with the row's id only.
- A label alone can be changed, and a row removed, with no key.
- **No lock order of its own.** A write holds a key share on its
  company through the foreign key; a company gone meanwhile reads as
  "company not found". The limit (20) is a bound, not a quota.
- **Backup format 18**: `company_accounts: Option<Vec<AccountRecord>>`,
  the ciphertext in hex, read by `repo::company_account::list_all_on`
  in the snapshot. The backup has no key and opens nothing. `Some`
  replaces the live rows; `None` (before 18) puts the live ones back
  where their company is there after the restore. Either way only what
  `company_account::restorable` lets through, against the companies
  **as the database holds them after the restore**. The preview counts
  the rows this installation can't read.
- **Purge**: with the account's companies (cascade); the sweep test
  covers `company_accounts.owner_id`.
- **Rotation** (2026-12-05; README, "Rotating the data key"):
  `DATA_KEY_PREVIOUS` holds the key being replaced. `state.data_key` is
  a `Keyring`: it **writes with the current key only** (`seal` in the
  routes takes `keys.current()`) and reads with whichever key's
  fingerprint the row carries (`for_fingerprint`, `reads`). A previous
  key set alone, or equal to the current one, stops startup.
  - `ember-trove-api data-key rotate` (`key_rotation::rotate`), a
    server command, never a route: each row of the previous key is
    opened and sealed again **for the same place**
    (`routes::companies::account_place`, shared so the two can't
    differ), the plain number in a `Zeroizing` buffer. `reseal` writes
    only where the row is still as read: the bytes, the key **and the
    place** (company and owner, the associated data the new bytes were
    sealed for; review of 2026-12-05). An edit or a restore meanwhile
    wins. It leaves `updated_at`. `DataKey::open` decrypts into a
    `Zeroizing` buffer and checks UTF-8 in place: no unwiped copy. Bytes that don't open are kept,
    counted, and fail the run. `data-key status` counts rows by key.
  - Its three repo reads cross accounts (`count_by_key`,
    `sealed_under`, `reseal`): keep them out of every route.
  - A backup from before a rotation holds the old key's ciphertext. Its
    restore reads as another key's until the old key is put back as
    the previous one and `rotate` is run again. The restore preview
    counts with every key the installation holds (`Keyring::fingerprints`).
- A key changed by hand, not rotated, makes every stored number
  unreadable until it is put back.
- An older image does not start on a database that has 061
  (`VersionMissing`), as for every migration.

## Birthdays (S11b, #383; ONTOLOGY §11)

- A birthday is a field of a Person: `birth_month`, `birth_day`,
  `birth_year` (migration 064; owner decision, 2026-11-30: a month and a
  day, the year when known). Never a DATE and never a timestamp: a DATE
  needs a year, and a made-up one reads as a fact. The rules are
  `common::birthday`; `birthday_from` / `birthday_cols` (repo/person.rs)
  are the only way in and out of the three columns.
- **Never stored as an event** (§11). The days a birthday falls on are
  worked out in Rust (`Birthday::falls_in`, `in_window`), not in SQL:
  29 February falls on the 28th in a year without one, nobody has a
  birthday before their year, and an age is said only with a year.
- **SECURITY: owner only, no admin bypass.** `PersonRepo::birthdays`
  takes the owner as `&str` and the route passes `&claims.sub`. A
  birthday is a field of `Person`, which only its owner receives: a
  sharee gets `MembershipView::redacted` (name and role), and
  `anyone_else_sees_only_name_and_role` in `common::person` checks its JSON for the key and the
  year. Anything new that shows a person to someone else is built from
  the redacted view, never by taking fields off `Person`.
- A refusal names the field, never the value (`BirthdayError`'s
  `Display`): it reaches a log. Nothing about a birthday goes to
  History, a webhook, the activity log, search or the export.
- **An older tab's save keeps the stored birthday.** `PersonBody.birthday`
  is a double option: absent (a body from before S11b) keeps what is
  stored, `null` clears, a value sets (`PersonBody::resolve(Stored)`).
  So `PersonInput` always writes the key, as `null` when there is none
  (`the_editors_input_always_writes_the_birthday_key`): don't add
  `skip_serializing_if` to it, or a birthday could never be cleared.
- **Every statement that fills a person names its columns through
  `PERSON_COLS`** (repo/person.rs; the merge uses the same one). The
  merge and the restore write the three columns too: a new writer of
  `people` does as well, or it clears birthdays.
- The carry-over and the merge treat it as a scalar field
  (`carry_birthday`): theirs is kept, none is filled, a year theirs
  lacks is filled, and one that can't be the same day
  (`Birthday::agrees_with`) is reported. The merge keeps that one as
  words in its notes line.
- **Backup format 21.** A restore writes `Person::restorable_birthday`:
  one that is no day (an edited archive) is left out and does not fail
  the restore on a CHECK. An older archive's people come back with none.
- The window of `GET /people/birthdays` is the events one
  (`MAX_WINDOW_DAYS`): the calendar asks for both over the same days.

## Events (S11a, #379; ONTOLOGY §10, §11)

- An event is a row of `events` (migration 062): a title, `on_day`
  (DATE), `at_time` (TIME, optional), an open `label`, optional text,
  and at most one node. The rules are `common::event`; the SQL is
  `repo/event.rs`; the routes are `routes/events.rs`.
- **SECURITY: two rules of sight on one table, by `node_id`** (owner
  decision, 2026-11-30).
  - **On a node** the event follows the node: read by whoever can view
    it, written by its editors (the task rule; an admin as for a task).
    `owner_id` is who made it and grants nothing there: an author whose
    share ended can't read their own event.
  - **On no node** it is its `owner_id`'s alone. `claims.sub` is
    compared; **no admin bypass**.
  - To anyone else an event is the same 404 as a missing id, on every
    route (`reach` in the routes; the body is compared in
    `a_private_event_reads_as_missing_…`).
- **`EventRepo::get` applies no rights.** A route calls `reach` and
  nothing else to fetch one. A new route that takes an event's id goes
  through `reach`.
- **The move rule is `common::event::move_needs`.** An editor of a
  shared node must not keep one of its events after the share ends
  (the lesson of the 2026-11-10 audit and #351 for tasks). So beyond
  edit rights on both nodes:
  - to a node of **another account**: only the owner of the node it
    leaves (`nodes.owner_id`, or an admin: `require_resource_owner`);
  - **off its node** (it becomes private to its author): only when the
    caller is that author **and** the node is theirs (`may_detach`). No
    admin bypass: nobody makes an event private to someone else.
  - A private event is put on a node by its author, who edits the node.
  Anything new that changes an event's node calls the same rule.
- **A write carries what its rights check saw** (`Seen`: the node the
  event was on, and its owner for one on no node). The `UPDATE` and the
  `DELETE` match it (`still_as_seen`), so an event moved between the
  check and the write is not written: 412 for a save, 404 for a delete.
  `a_save_lands_only_on_the_event_as_it_was_read_and_checked` holds it.
- **`PUT` replaces the whole event**, its node included, and requires
  `expected_updated_at`, compared exactly.
- Order of a write's checks: the fields (`normalize`, from the request
  alone); the event and the caller's rights on it; the destination
  (`destination`: editor first, then "a Project or an Area", 422); the
  move rule; the repo. A node that stays where it is is not asked its
  kind again (the tasks' exemption).
- **"A Project or an Area" is the API's rule** (`kind_holds_events`),
  not the database's: a node's kind can change.
- **The day and the time are as written.** A DATE and a TIME, no time
  zone. Never make a timestamp of them in SQL, and never decide
  "occurred" on the server: it is `common::event::occurred(on_day,
  today)` with the **reader's** today, in the page.
- **The lists.** `GET /events?from=&to=` is a person's calendar: their
  private events and those on nodes they own or were given
  (`owned_or_granted`, no admin branch: an admin's calendar is not
  everyone's). `GET /nodes/{id}/events` is after `require_viewer`.
  Both answer `EventList { events, more }`, cut at `LIST_LIMIT` and
  saying so; a node's list keeps the newest days. A day is not typed
  text, so the window is in the query string.
- `may_edit` on a `ListedEvent` is the write rule read for the reader
  (`editable_by`, or the admin's `edits_all`), never on `Event`.
  `EventList.may_add` is `POST /events`' rule read the same way: for a
  node's list, an editor of a Project or an Area; for a calendar, true.
  The page offers "add" by it.
- **Occurred events reach History in the page**
  (`common::history::merge_with_events`), as a third read beside notes
  and changes. There is no server-side "occurred": the page gives the
  merge each past event with its instant in the reader's own time.
- **Lock order for an update: the node, then the event**
  (`FOR KEY SHARE` on the destination first). The account purge takes
  its nodes and then its events; left to the foreign key, a move would
  hold the event and wait for the node.
- **Purge**: an event on someone else's node passes to that node's
  owner, as a task does; the rest (on no node, on their own nodes) are
  deleted and counted (`PurgeCounts.events`).
- **Backup format 19**: `events: Option<Vec<Event>>`, read by
  `repo::event::list_all_on` in the snapshot. `Some` replaces them all;
  `None` (before 19) puts the **live** ones back, read before the nodes
  are deleted (the Focus rule). Either way only what
  `event::restorable` lets through: on a restored node or on none, each
  id once, within the stored limits. `restore_events` deletes them all
  first: one on no node hangs on nothing.
- The node deletion preview counts a node's events as a loss.
- `POST /captures/{id}/convert` has an `event` destination: the fields
  go through `normalize` (in `checked`) and the node through
  `routes::events::destination`, then `insert_event` in the capture's
  transaction.
- Nothing about an event goes to the activity log, a webhook, search
  or the export.
- **The People an event names** (`event_people`, migration 063).
  - **SECURITY: a row belongs to an account, not to the event.**
    `owner_id` is the account whose person it is, and every statement
    binds it to a person (`&str`, never an `Option`): `people_of`,
    `add_person`, `remove_person`, and the `people_json` subquery of
    both lists. So two readers of one shared event each name their own
    people and are answered their own; an admin is answered nobody's.
    The owner decided "shown only to the owner" (2026-11-30); the
    developer's reading is that every reader is the owner of their own
    rows, which shows nobody anything of anyone else's.
  - The names ride on the event's own answer (`ListedEvent.people`),
    **for the caller**, as mention names ride on a text's. A new route
    that answers a `ListedEvent` fills it with `people_of(id,
    &claims.sub)`, never for the event's author.
  - `PUT`/`DELETE /events/{id}/people/{person_id}`: `reach` first (a
    hidden event is a missing event, whoever the person is), then the
    repo. Seeing the event is enough; `may_edit` is not asked. The
    person is read by id **and owner**: another account's is the same
    404 as a missing one, and is never locked or waited on.
  - **The database enforces "one account"**: the key names the person
    by `(id, owner_id)`. Don't replace it with a single column.
  - `MAX_PEOPLE_PER_EVENT` (20) is per account per event, checked in
    the insert's transaction; a repeat is not a refusal.
  - **Lock order: the person, then the row.** `add_person` takes
    `FOR KEY SHARE` on the person's row (what the foreign key would
    take) before it inserts. The merge holds its two people and then
    their `event_people` rows (`FOR UPDATE`, in order), and moves them
    by `UPDATE … SET person_id` where the kept person is not already
    named: no event's row is read or locked. The rows are no part of
    the merge's plan or token: nothing about them is shown or chosen.
  - Purge: they go with the account's people (cascade); the sweep
    covers `event_people.owner_id`.
  - **Backup format 20**: `event_people: Option<Vec<EventPersonRecord>>`.
    Every restore replaces the people, and the cascade empties the
    rows. `Some` replaces them; `None` puts the live ones back, read
    before anything is deleted. Either way only what
    `event::restorable_people` lets through, against the events and
    people **as the database holds them after the restore**.
- **A card's next milestone** (S12b, #388): `EventRepo::next_milestones(nodes,
  from)`, read in `dashboard_entries` for the dashboard and Focus.
  - **It applies no rights**: its caller has checked that the reader
    may view every node passed in (an event on a node follows the
    node). It reads only events on those nodes, so never one on no
    node. Don't call it with ids from a request.
  - **The day is the reader's**: `ReadersDay` (`?today=`) on
    `GET /dashboard/projects` and `GET /focus`. With none, nothing is
    read and every `next_milestone` is null. Never fall back to the
    server's date.
  - "Is a milestone" in SQL is `is_milestone_sql(column)`, the twin of
    `common::plan::is_milestone` (`the_sql_for_a_milestone_is_the_shared_rule`).
    Don't write `label = 'milestone'` in a query.
  - The earliest by day, then time (none first), then `created_at`,
    then id: the Plan's order for one day's milestones is by time too.
- **A person's events** (2026-12-05): `GET /people/{id}/events`
  (`EventRepo::list_for_person`). The person is read by id **and
  owner** first (`PersonRepo::get`, `&claims.sub`): another account's,
  an admin's included, is the same 404 as a missing one, and no event is
  read. Then the calendar's rule of sight (`list`'s: their own on no
  node, `owned_or_granted` on a node, no admin branch) and a row of the
  caller's own (`ep.owner_id = $subject`). An event whose share ended
  leaves the list; its row stays. Newest `LIST_LIMIT` days, answered
  in calendar order, `may_add` false.
- The calendar view (S11b) and milestones (S12) are built. Recurrence
  is not planned (§11).

## The debrief (#457)

- `POST /nodes/{id}/debrief` (`routes/debrief.rs`, `repo/debrief.rs`,
  rules in `common::debrief`). Order: `plan(&req, None)` from the
  request alone (422); `require_editor`; `Capability::Tasks` (and
  `Brief` when one is sent); the call through `events::reach`, and on
  this node, else `missing(EVENT)`; `plan(&req, Some(call))`; the repo.
- **One transaction, through the shared helpers**: `brief::save_on`,
  `note::insert_note`, `task::insert_task`, `task_waiting::set_on`.
  Anything later that writes one of those as part of a bigger act calls
  the `_on` form on its connection, never the repo method (which opens
  its own transaction). The Brief's mention scan runs before the
  transaction opens.
- A party not the caller's own fails `set_on` (404) and the whole
  debrief rolls back (`a_debrief_that_fails_anywhere_writes_nothing`).
- **With a token** (#487, owner decision 2026-12-15): `events:write`, held
  to `common::api_token::debrief_refusal`, decided from the scopes and
  the request before any lookup: the call is named (else it is a plain
  note, `notes:write`'s), no Brief (422: it has its own route and
  version), tasks only with `tasks:write` (403). The note carries the
  token's mark. `debriefed` is never settable: it means a note links the
  call.
- Each task made is told with `dispatch_task_event(EVENT_TASK_CREATED)`.

## Debriefed and "No debrief needed" (#460; migration 079)

- `node_notes.debrief_of` is set only by the debrief route, for the call
  it was reached with (on the note's own node). Every event answer
  carries `debriefed` (a live note links it) through `review_cols` in
  `repo/event.rs`: a new list or single answer reads it there
  (`review_of` for one event), never by hand.
- `review_marks` is **each reader's own**: bound to `claims.sub`, never
  `subject_scope`, no admin bypass. `PUT`/`DELETE
  /events/{id}/no-debrief-needed` call `reach` first, so a hidden event
  is the missing one. Screen state like `notification_marks`: in the
  purge's `SETTINGS`, not in a backup.
- Backup format 27: `BackupData.debrief_links`. `None` keeps the live
  links (read before the deletes); either way only what
  `debrief::restorable_links` lets through (the event on the note's own
  node, each note once), set with `ember.keep_updated_at` on so a note's
  dates stay the archive's.

## The review day (#460, slice 3; migration 080)

- `review_settings(subject_id, weekday)`: **each account's own**,
  `&claims.sub`, no admin bypass; no row is Friday
  (`common::review::DEFAULT_WEEKDAY`). In the purge's `SETTINGS`, not
  in a backup. A number that is no day is a 422 from the request alone;
  the CHECK holds the same.
- The bell item is `notification::weekly_review(today, weekday)`: from
  `review::review_day` to the end of the week, keyed by the week's
  **Monday**, so a dismiss ("Reviewed") lasts the week even if the day
  is moved after it. "Reviewed" is the ordinary dismiss: no route of
  its own. A test of the other bell items takes it out
  (`without_review` in tests.rs), or it fails from Friday on.

## Captures (#234)

- A capture is unclassified Inbox input (`captures`, migration 043). Notes
  always have a node now (`node_notes.node_id NOT NULL`).
- **Owner-only, no admin bypass**, like People: `CaptureRepo` takes the
  owner as `&str` and every query matches `owner_id`. Another account,
  admins included, gets 404. Only `list_all` (the admin backup) crosses
  owners.
- `/inbox/quick` keeps its path and wire format for installed service
  workers; `common::inbox::capture_text` builds the text.
- Restore accepts formats 3 to the current one (`OLDEST_RESTORABLE`). A format-3 note
  without a node becomes a capture (`capture::from_nodeless_note`, 043's
  rule), and so does a task without one, from an archive of any format
  (`capture::from_nodeless_task`, 054's rule; S5c). Restore also clears
  the live captures and people, which the `nodes` cascade never reached.
- `POST /captures/{id}/convert` (S4b): the route checks the destination
  first, as its create route would (editor on the node or home, the
  containment table, `Capability::Tasks`). Then `CaptureRepo::convert`
  runs one transaction: it **deletes the capture first** (no row: 404,
  nothing made), then inserts through the shared executor-generic helpers
  (`insert_node`, `insert_grant`, `insert_home`, `insert_note`,
  `insert_task`). A failed insert rolls the delete back. Reuse those
  helpers for any other write that must share a transaction; don't copy
  the SQL.

## Account lifecycle (#239)

- Cognito sits behind `admin::UserDirectory`; route tests use the
  recording `FakeDirectory` in `tests.rs` (one step log shared with the
  stub `AccountRepo`, so tests assert order across both).
- **Suspension fails closed.** Suspend writes `suspended_accounts`, then
  the in-memory `SuspendedSet`, and only then asks Cognito (disable +
  global sign-out). Reactivate asks Cognito first and drops the row last.
  A Cognito failure after the row is a 502 `ApiError::Upstream` that says
  the account is suspended here.
- `reject_suspended` is the layer just inside `require_auth`: a suspended
  `sub` gets the same 401 as a bad token. The set is loaded at startup (a
  failed load stops startup) and re-read every 60 s through
  `SuspendedSet::refresh`, whose generation check drops a read that raced
  a route's change. Always write the row before touching the set.
- An admin can't suspend, delete or demote their own account (422).
- `{id}` must be the canonical lower-case UUID (`account_id`): Cognito
  also accepts an email alias or another casing, which would miss the
  self-guard and the set.
- Delete suspends first and ends with `mark_deleted`; the row stays a day
  (the longest ID-token life), then the daily sweep drops it.
- **Purge** (`AccountRepo::purge`, one transaction, advisory-locked per
  subject): delete order is suspend → email → purge → drain → Cognito
  delete → `mark_deleted`. Settings are deleted *before* the nodes so the
  counts match `deletion_preview`. Anything new keyed by an account must
  join the purge (`SETTINGS` or its own step); the pg test
  `purging_an_account_removes_only_its_data` sweeps every
  `owner_id/subject_id/created_by/granted_by/suspended_by` column and
  fails on a leftover. Traces on others' nodes become `DELETED_ACCOUNT`.
- **Stored files go through the `object_deletions` outbox.** The
  `attachments_queue_object` trigger (migration 044) queues a file
  whenever its attachment row is deleted, by any path (cascade, purge,
  single delete, restore), so code never queues by hand. The one
  exception is an upload whose row insert fails: it calls `enqueue`.
  `state.drain_object_deletions()` runs one background drain at a time,
  batching until the queue is empty; the daily loop retries. `due()`
  first drops keys that a row names again, so a restored file is never
  deleted. Never log an `s3_key`: it contains the file name.
- The purge takes `FOR UPDATE` on the account's nodes after its advisory
  lock, and the daily sweep re-purges deleted accounts before dropping
  their rows (to catch in-flight writes).
- `/auth/callback` and `/auth/refresh` sit outside the layer, so they
  check `suspended_session` themselves (callback → Cognito logout URL,
  refresh → revoke + 401). Any new public route that mints a session must
  do the same.

## What a backup holds (#281, format 5; Briefs made it 6, Focus 8, task states 9, project states 10, a note's edited date 11, no repeat rule 12, task dependencies 13, mentions 14, aliases of merged people 15, companies 16; the later ones are described with their tables)

- **One snapshot.** `create_backup` reads everything through
  `backup::read_snapshot` on `begin_snapshot`'s transaction
  (`REPEATABLE READ, READ ONLY`). A table read outside it can disagree with
  the rest, and that archive then fails to restore on a foreign key. So a
  new backed-up table gets a free `list_all_on(executor)` function in its
  repo module (the trait method delegates to it) and one line in
  `read_snapshot`. Don't read it through `state.<repo>`.
- **A new table that holds account data must join the backup**, as it must
  join the purge. In `BackupData` it is an `Option<Vec<_>>` with
  `#[serde(default)]`: `None` means an older archive that never carried
  it, and `restore_into` then leaves the live rows alone; `Some` replaces
  them (`restore_account_settings`). A table no node cascades to also
  needs its own `DELETE` in `restore_into` (people were missed until #281).
- **Attachment files are stored under `attachments/<attachment id>`**
  (`common::backup::attachment_entry_path`). Formats 3 and 4 used
  `attachments/<node id>/<file name>`, which two attachments can share.
  Restore maps entries to rows only through
  `common::backup::match_attachment_entries`; never match by file name.
- **No credential goes into an archive** (owner decision, 2026-11-09): an
  admin can download one. `repo::webhook::list_all_for_backup` never
  selects `secret`, and `BackupWebhook` has no field for it.
  - Nor a webhook's **address** (format 7, owner decision 2026-11-10):
    many are credentials in themselves. `BackupWebhook.url` is
    `skip_serializing`; it is only read from a format-5 or -6 archive.
  - On restore, a webhook whose id **and owner** match a live one keeps
    the live address and secret
    (`restored_active_over_live`). Any other comes back switched off
    with `WEBHOOK_URL_NOT_IN_BACKUP` (`restored_active`).
  - The restore's webhook errors never carry the driver's message: a
    failed statement can quote an address.
- **Project Briefs (#282, format 6)** are `briefs: Vec<ProjectBrief>`,
  read by `repo::brief::list_all_on` inside the snapshot. A plain `Vec`,
  not an `Option`: a Brief hangs on its node, the nodes are replaced by
  any restore, so an older archive can't leave live Briefs behind.
- **Focus (#282, format 8)** is `focus: Option<Vec<BackupFocus>>`, read by
  `repo::project_focus::list_all_on` inside the snapshot. It is keyed by
  an account *and* hangs on a node, so the cascade empties it on any
  restore. `restore_into` therefore reads the live entries **before**
  `DELETE FROM nodes` when the archive has none (`None`), and puts back
  those whose project the archive restores. `Some` replaces them. An
  entry whose node isn't restored is skipped.
- **Task states (S5a, format 9)**: a task carries `completed_at` and may
  be `waiting`. Older archives still restore: `TaskStatus::Open` reads
  `"in_progress"` (a serde alias), and a missing `completed_at` stays
  empty. Restore writes `Task::restorable_completed_at`, so a date on a
  task that isn't done can't fail the CHECK.
- **Project states (S6a, format 10)**: a node carries `project_state`
  and `project_state_at`. Restore writes
  `common::project_state::restored`: the archive's state for a Project,
  the one its **restored** label says when the archive has none (formats
  3 to 9), and never a state on another kind (a hand-edited archive
  can't fail the CHECK). It derives when the field is absent, not by
  format number. The insert's `ON CONFLICT` branch (an id named twice,
  only in a damaged archive) keeps the stored kind, so it sets the state
  against that kind.
- **Tasks don't repeat (S5b, format 12)**: a task carries no
  `recurrence` and the archive no `recurrence_links`. Formats 3 to 11
  may hold both. Neither has a field any more, so serde reads past them
  and a task that repeated restores as a one-time task (migration 053's
  rule). Don't give either a field again "to be safe": an unknown rule
  word then fails the whole restore
  (`an_older_archive_restores_its_repeating_tasks_as_one_time_tasks`).
- **A restore writes what the API would** (security review, 2026-12-03):
  an attachment only with the key the upload route makes
  (`common::backup::attachment_key_fits`: `<its node>/<uuid>/<name>`;
  backups share the store), a member only where the person is the node
  owner's, a node link only when `is_web_url`, an older archive's webhook
  address only past `routes::webhooks::restorable_address`. A new table
  that a restore fills applies its create route's rules too.
- **Never log a serde_json error's message from an archive**: it quotes
  the value it could not read (`backup::parse_error`: class, line,
  column).
- The trash (soft-deleted notes, tasks, captures) is not backed up, on
  purpose.
- Changing what an archive holds, or where, bumps
  `common::backup::SCHEMA_VERSION`, so older releases refuse it.
- **Task dependencies (S5d, format 13)** are
  `task_dependencies: Vec<TaskDependency>`, read by
  `repo::task_dependency::list_all_on` inside the snapshot: links between
  live tasks only, since the archive holds no trashed task. A plain
  `Vec`, like Briefs: a link hangs on its tasks, and every restore
  replaces the tasks. `restore_into` inserts them after the tasks, from
  `backup::restorable_dependencies` (`task_dependency::restorable`): a
  link needs both its tasks restored (a task with no node becomes a
  capture, so it is not one), a pair comes back once, and no loop comes
  back. The preview calls the same function, so its count is what the
  restore does.
- **S5c did not bump it** (it stayed 12): an archive holds the same things in
  the same places, only never a task without a node, so the release
  before can restore one made after. A rule that turns old content into
  something else on restore (a task with no node into a capture) reads the
  content itself, never the format number: a format-12 archive made by
  3.24 can still hold such a task
  (`a_restore_turns_a_task_with_no_node_into_a_capture`).

## Project states (S6a, #320)

- A Project is active, parked, complete or cancelled:
  `nodes.project_state` (TEXT with a CHECK, not an enum type: an enum
  value can't be dropped) and `project_state_at` (migration 051). The
  rules are `common::project_state`.
- **A Project always has a state and nothing else has one**
  (`nodes_project_state_only_on_projects`). Every `INSERT INTO nodes`
  supplies it: `insert_node` (active for a project), the restore, the
  `insert_raw_node` fixture in `pg_tests`, `scripts/perf/seed.sql`. A new
  one that forgets fails on the CHECK for every project, which is the
  point: it can't quietly re-open closed projects.
- **Every statement that fills a `NodeRow` names its columns through
  `node_cols(alias)`** (repo/node.rs). `FromRow` finds a missing column
  only when that route runs, so don't write the list out.
- **The state is declared, never derived.** Only migration 051 and the
  restore of an older archive read the label, once
  (`state_from_label`; a pg test holds the migration's SQL to it). No
  label gives "parked". Don't add a path that sets the state from the
  label, the tasks or the sub-projects (§4.1).
- **The only writer is `PUT /nodes/{id}/project-state`**
  (`NodeRepo::set_project_state`). Order: rights (`require_editor`),
  then the kind (`Capability::ProjectStatus`, 422), then the repo. In one
  transaction it locks the row, sets the state, stamps
  `project_state_at` when the state changes or was never declared,
  writes `project_state_changed` to History when it changed, and on a
  terminal state calls `project_focus::remove_on` for the **caller's
  own** entry. A repeat of a declared state writes nothing: `updated_at`
  is the version an open editor saves against. It returns whether it
  wrote the node, and the route fires `node.updated` only then. The date
  is `clock_timestamp()`, as History's is: `now()` is the transaction's
  start, before the wait for the lock.
  `two_declarations_at_once_apply_in_order` fails without the lock.
  `no_other_node_write_touches_the_project_state` holds `update` and
  `set_pinned` to that.
- `project_state_at` is "when a person last declared it". NULL means
  nobody has (the migration's reading, or a new project's active).
  Never fill it in. Don't add a "declared by" column: who declared is in
  History, which the purge already rewrites.
- **Who asks for attention is one rule**:
  `ProjectState::asks_for_attention` (active only). Focus reads it:
  `focus_refusal` / `holds_focus` in Rust, and `shows()` builds its SQL
  from the same method. So does a task: see "Task rules".
- **A reader that wants a whole node list reads every page**
  (`repo::node::every_page`, 2026-12-05): `list` holds at most
  `MAX_PER_PAGE` (200) a page, whatever is asked, and the dashboard's
  500 lost everything past 200 without a word. Pages are separate
  statements, so it keeps each id once, and the dashboard pages by
  title, which an edit doesn't move (newest-first could skip a project
  edited mid-read; review of 2026-12-05).
- **The dashboard shows what is not closed**: active and parked. It asks
  the node list with `exclude_closed`, whose SQL (`not_closed`) is built
  from `ProjectState::is_terminal`, and runs in SQL so closed projects
  don't use up its page. `NodeListParams.project_state` is the public
  filter. Don't write a state's name into a query: build it from the
  enum, as those two do.
- A duplicate is a new, active project: `copied_status` drops a label
  that reads as another state.
- Data health's `LabelReadsAsAnotherState`: the reader's **own**
  projects with `project_state_at IS NULL` whose label
  `label_disagrees` with their state. The reading is done in Rust, on
  one account's rows; the admin count groups labels in SQL and
  classifies them in Rust. A label is free text: never log one, and
  never read another account's into a report.
- Closing a project also closes what is under it: see "The cascade".

## The cascade (S6b, S6c, #326)

- **One rule, one function**: `common::cascade::plan`. The preview
  (`GET /nodes/{id}/project-state/cascade`) and the write both call it on
  rows read by `read_subtree` (repo/node.rs). Don't decide what closes
  anywhere else, in SQL or in the UI.
- **Rights are the actor's own grants**: `repo::editable_by(node, param)`,
  an owner or editor row in `permissions`. It has no admin branch, on
  purpose (§4.1, §14): never pass the cascade a "sees all". `viewable`
  binds the actor's subject to `visible_to`; never a NULL.
  A child the actor can't edit is skipped and **not walked into**; it is
  in the plan (`skipped`: "stays open") only when they can view it and
  it is not already closed.
- **The token is a hash of what the plan shows**
  (`CascadePlan::fingerprint`: the master, the state it has, the target,
  the ids that close and the ids that are skipped). The master's state is
  in it so that a catch-up confirmed from a stale page can't close a
  project that was re-opened meanwhile; `CascadePlan::is_catch_up` is the
  one reading of "already in this state". It is not a secret and grants nothing:
  the write decides from the rows under its own locks. A hidden child is
  in neither the plan nor the token. A rename changes neither.
- **When the PUT needs it**: a *change* to complete or cancelled whose
  plan closes something. Without a token, or with another plan's: 412
  (`PreconditionFailed`), nothing written. A plan that closes nothing
  needs none. The same terminal state again: without a token a no-op,
  as before (Data health's "Keep" sends it); with the plan's token it is
  the catch-up. Rights and the kind are checked before any 412.
- **Lock order, for anything that locks many node or task rows**:
  `SET LOCAL lock_timeout`, then `edge::lock_type_raw(Contains)`, then
  node rows `ORDER BY id` (`FOR NO KEY UPDATE`), then task rows
  `ORDER BY id`. The purge (nodes, then tasks) and `TaskRepo::reorder`
  (`a_reorder_takes_its_rows_in_id_order`) take theirs in id order for
  the same reason; a new bulk writer does too. A deadlock (40P01) is
  retried once (`a_cascade_that_loses_a_deadlock_goes_again`); a lock
  timeout (55P03), on a row or on the tree lock, is a 409 "try again"
  (`a_state_write_gives_up_on_a_row_held_too_long`). The timeout is per
  wait, not for the whole write. Keep the driver's error
  (`StateError::Db`) on any statement in `declare_once` that can wait
  for a lock: mapped to `Internal` first, it answers 500.
  A change to active or parked reads and locks the master's row only
  (`read_subtree`'s `walk`).
  The pg tests `two_confirmed_closes_at_once_cascade_once`,
  `a_close_and_a_childs_change_never_interleave`,
  `a_focus_add_never_lands_beside_a_cascade` and
  `a_cascade_runs_beside_a_reorder_and_a_purge` run it beside the other
  writers. They pass without the row locks too (checked 2026-11-14): the
  `contains` lock orders state writes, and the Focus add waits on the
  cascade's own `UPDATE`. The row locks are there so that a task or
  project changed meanwhile makes the cascade wait and then see it,
  rather than record something it did not do; `written_all` drops the
  transaction (412) if a statement still changes fewer rows than planned.
- **In the cascade, the state `UPDATE` comes before `remove_on`.** A
  Focus add holds `FOR SHARE` on the node; the update waits for it, and
  the delete that follows then sees the new entry. The other way round,
  an entry could land on a closed project.
- Tasks are cancelled by `task::cancel_open_on`, through
  `COMPLETED_AT_AFTER`: **no completion date** (owner decision,
  2026-10-30). "Still to do" is `task::still_to_do()`, from the enum.
- **History**: `cascade_closed` on every node where something closed
  (`common::cascade::recorded`), and each closed sub-project's own
  `project_state_changed`. The entry stores other nodes **by id only**
  (`sub_projects`, `root`). Anything that returns History entries runs
  them through `routes::nodes::present_for`, which resolves ids to titles
  for nodes this reader can view (`NodeRepo::visible_titles`) and drops
  the rest, uncounted: no empty list, and an entry left with no master,
  no sub-project and no task is not shown to that reader at all (alone
  it would say that something hidden was closed). A new place that shows
  History must call it; a
  title stored in the entry would be read by everyone who can view the
  node. Task titles are stored: a task is read by whoever can view its
  node.
- **Focus**: the cascade removes the actor's own entries on what it
  closes (`project_focus::remove_on`), nobody else's, and records none.
- **Webhooks** after commit, each by its event's existing rule:
  `node.updated` per project whose state changed, to that project's
  owner's hooks; `task.updated` per project whose tasks were cancelled,
  to the hooks of those tasks' owners (once per owner), and only to an
  owner who can still see the project (`dispatch_task_event`).
- **Re-opening (S6c)** is `common::cascade::reopen_refused`: under a
  closed home that is a Project the actor can view, no change to active,
  and none from a closed state to parked (422, `MASTER_IS_CLOSED`, names
  no node). Active to parked is allowed. A hidden master refuses
  nothing. `sees_all` (pass `is_admin(&claims)`) is for this check only:
  an admin reads every node, so is held to the rule; it never widens
  what the cascade closes. Re-opening a master changes the master alone.
- Data health's `OpenUnderClosedProject`: the reader's **own** closed
  projects with tasks still to do, or with direct sub-projects that are
  not closed and that the reader can view. `can_close` is `editable_by`,
  the cascade's rule, applied **one level down**: the plan goes all the
  way, so a project whose only closable leftover is deeper says
  `can_close: false` here; the deeper project is its own owner's item.
  The admin view gets the count.

## History and notes (S6d, #329)

- **History is notes plus the log's `is_history` actions**
  (`ActivityAction::is_history`: status label, state, cascade, replaced
  Brief, lifecycle, a note deleted or restored). Everything else in
  `activity_log` is the audit
  trail. The match is exhaustive: a new action does not compile until it
  is put on one side. `ActivityScope` is the two sides; its `db_strs()`
  is the SQL filter.
- `GET /nodes/{id}/activity?scope=history|audit`: rights first
  (`require_viewer`), then the scope is parsed (422 for anything else),
  so a stranger gets 403 whatever they send. The filter runs in SQL
  before the `LIMIT` (#208's lesson: a node's few History rows must not
  be crowded out). `present_for` and `redact_emails` apply in every
  scope. No scope means everything: older tabs ask that way.
- The route reads one row more than asked and sets
  `common::activity::MORE_HEADER` (`x-ember-more: 1`) when the node has
  more. The page must not infer that from the count: `present_for` drops
  an entry its reader may not see **after** the limit, so a cut read can
  come back short.
- **The chronology is merged in `common::history::merge`**, by the page,
  from the two reads. There is no `/history` route on purpose: rights and
  redaction stay in the one route that has them, and the notes still load
  when the changes don't. A server route that needs the merged list calls
  the same function.
- **A note's place is `Note::at()`**: `dated_at`, the date its author
  gave it, else `created_at` (§9.2; owner decision, 2026-12-23; migration
  083). In SQL it is `place(alias)` in repo/note.rs, which the index
  `idx_node_notes_owner_place` is built on: a query that orders notes or
  cuts them by date uses it, never `created_at`.
  - **`created_at` is never written after insert.** A dated note shows it
    ("added …") to every reader, so a line filed into the past of a shared
    node is seen to be one. Don't drop it from an answer.
  - `dated_at` is a double option on `PATCH` (`deser_double_opt`): absent
    keeps it (an older tab), null clears it, a value sets it. On a create
    it is plain. It is written by the statement that writes the words,
    under `author_may_write`: no route of its own.
  - The routes check `common::note::date_refusal` (`check_date`, 422):
    not in the future (five minutes' slack for a browser's clock), not
    before 1900. The message names the rule, never the date.
  - **Backup format 29**: `BackupNote.dated_at`, restored through
    `restorable_dated_at` (none where the API would refuse it). An older
    archive's notes stand where they were written.
- `edited_at` is stamped by `NoteRepo::update`
  when `body IS DISTINCT FROM` the new text, and by nothing else: not a
  colour, not a date, not a delete or restore. Nothing a person reads may use a
  note's `updated_at`, which every row write moves (the trigger). The
  feed's `sort=updated` orders by `COALESCE(edited_at, created_at)`.
- **Notes read for a person are `ReaderNote`**: the note plus `may_edit`
  and `may_remove`, computed by `reader_flags` from the same SQL text
  the writes check (`author_may_write`, `may_remove`). Bind the reader's
  own subject, never a list scope: an admin's scope is NULL, and NULL
  wrote nothing. `the_note_flags_are_the_write_rules` holds each flag to
  whether the write succeeds. `Note` (no flags) is what the backup reads
  and the write routes return.
- Every statement that fills a `NoteRow` names its columns through
  `note_cols(alias)`.
- **Lifecycle** (draft, published, archived): `PgNodeRepo::update` is the
  only writer of `nodes.status` and logs `lifecycle_changed` (from, to)
  in its transaction when it changed. A new writer of that column must
  log it too. A save that **sends** only the status label or the
  lifecycle logs no `edited` line (`is_history_only`): the status chip,
  or an API client's bare publish. The app's editor sends the title and
  the body with the lifecycle, so a publish from it is an `edited` line
  (coalesced as any edit) and a `lifecycle_changed` one.
- **Legacy "edited" marks**: `common::note::legacy_edited_at` is the one
  rule (the row was last written three whole seconds or more after it was
  created), applied by migration 052 to live notes and by a restore of an
  archive from before format 11. `BackupNote.edited_at` is a double
  option: absent (older archive, the rule decides), null (never edited),
  or the date. Read it through `restored_edited_at()`.
- Writing or editing a note is not logged in `activity_log`: the note is
  the record, and its text stays in one table. No note write fires a
  webhook.
- **Deleting and restoring a note are logged** (owner decision,
  2026-12-23): `note_deleted` / `note_restored`, both History, by
  `record_trash` in the transaction that writes the note, so neither
  happens without its line
  (`a_notes_delete_and_restore_are_in_history_or_not_made`). Never move
  them to `log_activity`, which runs after the commit and drops its error.
  - **SECURITY: the metadata never holds the note's words**: `note_id`,
    `note_at` (`Note::at()`), who did it, and `via_token: true` for a
    token (never its name). Every viewer of the node reads it.
  - **Lock order: the node, then the note.** The log line's foreign key
    needs the node, and a node's delete takes the node and then its notes.
    `hold_node_of` takes `FOR KEY SHARE` on the node first, and only for a
    note the actor may remove
    (`a_notes_delete_gives_way_to_its_nodes` fails without it).
- **`GET /notes/trash`** (`NoteRepo::trash`): the caller's **own** notes in
  the trash, only those they could restore (`author_may_write`), last
  deleted first, at most `common::note::TRASH_SHOWN`. `&claims.sub`, no
  admin bypass, no token. It names nobody a note mentions. A note its
  node's owner deleted is in its author's trash.
  `TRASH_KEPT_DAYS` is the one number for the daily purge and the page.

## Recent (#422; owner decision of 2026-12-06)

- `recent_nodes(subject_id, node_id, viewed_at)` (migration 072): the
  nodes a person last opened or created. `common::recent` (`SHOWN` 10,
  `KEPT` 30, `MAX_SEED` 10); `repo/recent.rs`; `routes/recent.rs`.
- **SECURITY: the caller's own list.** Every statement binds the subject
  as `&str` and the routes pass `&claims.sub`: an admin reads only their
  own. What it answers is cut by `visible_to` with `subject_scope`, so a
  node whose share ended drops off (the row stays, inert, until pruned).
  `PUT /recent/{id}` calls `require_viewer` first: a stranger's id is a
  403 and nothing is written. The seed inserts only ids that pass
  `visible_to` in the statement itself.
- **No token** reaches it: `common::api_token::ROUTES` lists none.
- A node made through `node_created` (create and capture convert) is
  recorded for its maker there; a failure is logged, never answered.
- `viewed_at` is `clock_timestamp()`. A seed's rows go one second apart
  **behind** the oldest entry and `ON CONFLICT DO NOTHING`: an old
  browser list never moves what the account already has.
- Pruned to `KEPT` per person after each write, more than are shown, so
  a node that can no longer be opened leaves a gap the next one fills.
- **Not in a backup** (it is a trail of where a person went, not their
  content; a restore replaces the nodes and the cascade empties it).
  It is in `SETTINGS`, so the purge deletes it and the preview counts it.
- Nothing about it goes to History, a webhook or the activity log.

## Focus (#282, proposal B)

- A person's Focus is `project_focus(subject_id, node_id, position,
  why_now, added_at)` (migration 048). The rules are
  `common::project_focus`; the module is named `project_focus` because
  `focus_date` is My Day.
- **Private, no admin bypass**, like captures and people. `FocusRepo`
  takes the person as `&str` and every statement has `subject_id = $1`.
  No route takes an account. Only `list_all` (the backup) crosses
  accounts. Route tests use `focus_admin()`: the stub panics when another
  account's Focus is asked for.
- `sees_all` (an admin) widens which of the reader's **own** entries show,
  because an admin may read every node. It never widens whose entries are
  read. Pass `is_admin(&claims)`, nothing else.
- **The read is a filter and deletes nothing.** `shows()` in
  `repo/project_focus.rs` leaves out a node that is not a Project, is
  archived, is not active (S6a: parked, complete or cancelled), or that
  the reader can't see (`visible_to`), in the same statement that reads
  the title. Its kind-and-state half is
  `common::project_focus::holds_focus` (`focus_refusal` gives the
  reason); `the_focus_filter_is_the_shared_rule` holds the two together.
  Anything new that leaves Focus changes both.
- A row is deleted only by its person (`remove`), its node (cascade), its
  account (the purge: `project_focus` is in `SETTINGS`), or by its person
  closing the project (`remove_on`, called from
  `NodeRepo::set_project_state`; "Project states" above).
- `PUT /focus/{node_id}` checks, in order: viewer rights
  (`or_missing(check, false, ..)`: hidden reads as missing, 404), then
  `focus_refusal` (422 with its reason: the kind, archived, parked,
  closed), then the why-line (422).
- **`FocusRepo::put` checks `focus_refusal` again under `FOR SHARE` on
  the node's row**, in the transaction that inserts. A state change
  holds `FOR NO KEY UPDATE`, so an add and a close never interleave:
  the add lands first and the close removes it, or the close lands first
  and the add is refused. Without it an add could slip in after a close
  and bring the project back to Focus on re-opening
  (`an_add_to_focus_never_lands_beside_a_close`).
  `why_now` is a double option (`FocusInput::change`): absent keeps the
  stored why-line, so an "add" from a stale page never wipes one.
- `GET`, `DELETE`, the order route and the why-line route never look at
  the node: their answers are the same for a foreign id, a missing one
  and an absent entry.
- **`PUT /focus/{node_id}/why` changes a why-line and never adds an
  entry** (`FocusRepo::set_why`; no row is a 404). The UI's why-line
  editor uses it, so a why-line saved from a page that is out of date
  can't put a removed project back in Focus. Anything else that edits an
  existing entry goes the same way, not through the upserting put.
- **`reorder` renumbers all of the person's entries**, 0 upwards. The
  ids it is sent swap among the slots they already hold; an entry it is
  not sent (one the list hides) keeps its slot. Don't number only the
  named ids: they land on top of the hidden ones
  (`a_reorder_keeps_the_place_of_an_entry_the_list_hides`).
- The why-line is one line with no control characters
  (`normalize_why`): a NUL can't be stored and would answer as a 500.
- **Never write Focus into History, a webhook or the node deletion
  preview.** All three are shared with the node, and each would tell its
  owner who has it in Focus.
- The cards of `GET /focus` come from `routes::tasks::dashboard_entries`,
  shared with the dashboard. Its caller must already have checked that
  the reader may view every node passed in.

## Quiet projects (#443, readiness slice 1)

- **The rule is `common::quiet` and has no SQL twin.** The repo
  (`repo/quiet.rs`) reads all of the owner's active, non-archived
  Projects with the dates of their last touches; Rust decides
  (`is_quiet`, `review`). A touch is the node's `updated_at`, a note
  (`COALESCE(edited_at, created_at)`, not trashed), a task's
  `updated_at` (not trashed), the Brief, an event, by **anyone**: a
  co-editor's note keeps the owner's project awake. Don't add a
  "quiet" filter in SQL.
- **SECURITY: owner only, no admin bypass.** `QuietRepo` takes the owner
  as `&str`; the routes pass `&claims.sub`. `nodes.owner_id`, not a
  grant: a project shared with you is its owner's to review.
  `PUT /dashboard/quiet/{id}/keep` inserts only for a Project the caller
  owns (one `INSERT … SELECT … WHERE owner_id = $1`); anything else is
  the same 404. Not on `api_token::ROUTES`.
- **`project_review_kept` is screen state** (owner decision 3,
  2026-12-08): in `SETTINGS` (purged), cascades with its node, **not
  backed up**, like `recent_nodes` and `notification_marks`. A restore
  that loses it only shows a kept project in the review again.
- Parking itself is the ordinary `PUT …/project-state`; the handover is
  the Brief route, called first by the page. Nothing new writes History.

## Server commands and automatic backups (2026-11-02)

- `api/src/cli.rs`: `ember-trove-api backup create [--comment TEXT]` runs
  instead of serving (parsed before anything connects; anything unknown is
  refused). It needs a shell on the server, never a sign-in: don't add an
  HTTP route or token for it.
- It records `common::backup::AUTOMATIC_ACTOR` as `created_by`, and then
  `backup::prune_automatic` keeps the newest N automatic backups: the
  number an admin chose (`backup_settings`, migration 066; 1 to 100), or
  `AUTOMATIC_KEPT` (10). An admin's backups are never pruned.
  - **The number is read by the command, and only there.** Saving it
    (`PUT /admin/backups/settings`, admin only) deletes nothing: a typo
    must not cost backups on the spot. A failed read of it prunes
    nothing and fails the run: a guess could delete backups an admin
    chose to keep. A stored value out of range reads as no choice
    (`BackupSettings::from_stored`).
  - It is the installation's setting, not account data: not in an
    archive, not changed by a restore, not in the purge.
- Deleting a backup
  goes through `backup::delete_backup` (archive, then row), shared with the
  Delete route.
- It runs through `deploy/app-backup.sh` (public-log-safe output, full
  output in `~/ember-trove-backups.log` on the host): after each deploy
  (`release.yml`) and daily (`backup.yml`, sharing the deploy's
  concurrency group). Schedules live in Actions, never the host's
  crontab, so a failure is a red run and an email (the old `backup.sh`
  cron failed silently for seven months).

## Full-text search reads the last word as a prefix (#420)

- `common::search::typeahead` is the one reading of a query: `head`
  (everything but the last word, to `websearch_to_tsquery`) and `prefix`
  (the last word, only when it is letters and digits and not inside a
  phrase, negated, `or` or after `or`). `repo/search.rs` builds the SQL
  from placeholders with `ts_query` and `with_title_words`; the prefix is
  bound, and `to_tsquery` sees nothing but letters, digits and `:*`.
- The prefix is matched stemmed **and** as typed (`simple`), and the node
  and task branches add the title's own words (`to_tsvector('simple',
  title)`) while a prefix is set: a prefix past a word's stem ("analyti"
  against "analyt") finds a title. Bodies and notes are not given their
  words as typed (no index; measured 2026-12-06: 36 ms against 5 ms on
  20,000 nodes for titles alone).
- Never build an empty tsquery (`''::tsquery`, `websearch_to_tsquery` of
  ''): it is a Postgres notice that quotes its input. `ts_query` leaves an
  empty head out.

## "Visible to" in SQL (#281, 3.2)

- Two spellings only, both in `repo/mod.rs`:
  - `visible_to(alias, n)`: a per-row `EXISTS`. For a query that touches
    few nodes (a join from tasks or notes, a title lookup).
  - `visible_among_many(alias, n)`: `id IN (grants UNION own)`, hashed
    once. For a query that returns many of the caller's nodes (node list,
    title list, graph). Measured 2026-11-10 on 20,000 nodes: about twice
    as fast as `visible_to` there.
- A query scoped to `owner_id` alone is owned-only on purpose (graph edges
  and positions, search, the notes feed). Don't "fix" it to visible.
- `the_node_list_the_title_list_and_the_graph_agree_on_who_sees_what`
  holds the three big lists to one answer.
- One line of Markdown as plain text is `common::note::plain_line`
  (3.4); `markdown::plain_preview` and `note_title` both use it.

## Wiki links (#281, 3.1)

- `common::wikilink::wikilinks(text)` is the only scanner for `[[…]]`.
  It gives each link's byte range, target and display, and skips code
  (`code_ranges`). Edge sync, title resolution, the renderer, excerpts,
  note previews and "link this mention" all go through it or
  `replace_wikilinks`. Never write another `find("[[")` loop: the five
  that existed disagreed on `[[]]`, `[[x|]]`, trimming and unclosed
  openers.
- A rule change there changes which `wiki_link` edges exist: sync runs on
  the next save of each node.

## Deleting saved versions (2026-12-25)

- `DELETE /nodes/{id}/versions/{version_id}` (one) and `DELETE
  /nodes/{id}/versions?through={version_id}` (it and every older one).
  `NodeVersionRepo::delete(node, Which, actor)` is the only statement that
  deletes a version by hand. It is a real `DELETE`: no trash, no tombstone.
  Don't add an undo: the text going away is the point.
- **SECURITY: `require_owner`, not `require_editor`** (a restore is an
  editor's): versions are the owner's way back from an editor or a token.
- **Never the current text**: `IS_CURRENT_SQL` (the newest version, with the
  node's body) is read by the list (`NodeVersion::is_current`) and by the
  delete, so the page offers what the API does. Don't decide "current" by a
  row's place in a list.
- `through` is required (422 from the request alone): a version saved since
  the caller's read is never deleted unread. No "delete all" without it.
- **Activity**: `versions_deleted` (audit), in the delete's transaction,
  with `count` and `newest_at`. **Never a word of the text, in the metadata
  or a log.**
- **`versions:delete`** opens those two routes to a token, implied by no
  scope: with `nodes:write` it can destroy a text for good. Restore stays
  closed to every token.
- The list reaches every version (`offset`): a version that can't be listed
  can't be cleaned. The service worker keeps none of them (`isVersions`).
- Not reached by it: a copy of the node, templates, notes, a replaced Brief
  (`brief_superseded` holds its words), backups, VM snapshots.
- `versions_are_deleted_for_good_but_never_the_current_text`,
  `only_a_nodes_owner_deletes_versions_and_a_token_only_with_its_own_scope`.

## Request validation (#281, 1.5)

- An update request validates like its create: `UpdateNodeRequest` and
  `UpdateTaskRequest` derive `garde::Validate`, and the route calls
  `validate()` before anything else. A rule a create has (title length,
  `not_blank`, the 1 MiB body cap) belongs on the update too, or the
  database's CHECK answers it as a 500.
- A node's body snapshot goes through `snapshot_body` (routes/nodes.rs),
  awaited. Never `tokio::spawn` a version write: it can land after the
  next save's.

## Task rules (#281)

- **States (S5a, #314; ONTOLOGY §9.3): open, waiting, done, cancelled.**
  `in_progress` is gone: migration 050 turned it into open, and
  `node_tasks_no_in_progress` keeps it out (Postgres can't drop an enum
  value). `TaskStatus::parse` (the database's words) rejects it; serde
  reads it as open, for old archives and clients.
- **`completed_at` is set only by the statement that sets the status**
  (`COMPLETED_AT_AFTER` in repo/task.rs): now when a task becomes done,
  cleared when it leaves done, untouched otherwise. Any new write to
  `status` uses it. A task completed before migration 050 has none: never
  back-fill one.
- The database checks only "a date means done"
  (`node_tasks_completed_only_when_done`). Don't add "done means a date",
  even `NOT VALID`: Postgres applies a NOT VALID check to every update of
  an old row, so no task completed before 050 could be renamed, reordered
  or deleted again (`migration_050_…` holds this).
- **Only an Open task is actionable** (`TaskStatus::is_actionable`; owner
  decision, 2026-11-13). My Day carries over, and lists as overdue, only
  actionable tasks: `Task::in_my_day` and `Task::in_overdue_zone` are the
  rules, and `list_my_day`'s SQL is the first one
  (`my_day_carries_over_only_what_can_be_acted_on` holds them together).
  `is_overdue` stays the plain fact (past due and not finished), for the
  red date on a row.
- A query that buckets tasks by state names all four, or says "not
  terminal". The dashboard's counts and its list (`counts_for_nodes`,
  `list_open_for_nodes`: open before waiting) are the two that name them.

- **A task has exactly one Project** (S5c, #335; ONTOLOGY §9.3).
  - `node_tasks.node_id` is `NOT NULL` (migration 054, which turned the
    tasks with no node into captures; `capture::nodeless_task_text` is
    the same rule in Rust and `migration_054_…` holds the two together).
  - `POST /tasks` refuses a body that names no node, in the handler
    (`CreateTaskRequest` is shared with `POST /nodes/{id}/tasks`, whose
    body names none). `PATCH /tasks/{id}` refuses `node_id: null` in
    `UpdateTaskRequest::validate`. Both are 422s decided from the request
    alone, before any lookup, so they say nothing about a task: don't
    move either check after the fetch
    (`a_task_cannot_be_taken_off_its_project_and_the_refusal_names_no_task`).
  - `TaskRepo::create` and `insert_task` take a `NodeId`; `update` writes
    `COALESCE($9, node_id)`, so nothing asks the database for a NULL.
  - "The node is a Project" is still the API's rule only
    (`Capability::Tasks`, with the exemption for a task that stays where
    it is). There is no database rule for the kind: a restore of an older
    archive may still land a task on an Area or a Reference, and Data
    health lists it (`task_on_non_project`). A test may still put a task
    on a non-Project through the repo or raw SQL; it can't make one with
    no node.
  - Moving a task needs editor rights on both Projects, and **to a
    Project of another account, the owner of the Project it leaves**
    (#351, owner decision 2026-11-18): `require_owner_to_move_out` in
    routes/tasks.rs, after the rights on both nodes and the kind gate.
    "The owner" is `nodes.owner_id` (`require_resource_owner`: that
    account, or an admin), not anyone with an Owner grant. Until then
    an editor of a shared Project could take its tasks to a Project of
    their own: they kept the task after the share ended, and as its new
    node's owner were told how many of its prerequisites they can't see.
    `update_task` is the only write that changes a task's node; anything
    new that does (a bulk move, an import) calls the same check.
    `only_its_projects_owner_moves_a_task_to_another_accounts_project`
    holds it: the stub panics if such a write reaches the repo.
- Who may change a task is `require_task_editor` (routes/tasks.rs): an
  editor of its node; an admin always. `TaskRepo::reorder` applies the
  same rule in SQL and skips the rest. There is no other case: until S5c
  a task on no node was its owner's to change.
- **`Task::node_id` is a `NodeId`, not an `Option`** (S5c). An archive's
  tasks are `common::backup::BackupTask`, the one type that still allows
  none; it writes word for word what `Task` writes
  (`an_archived_task_is_written_exactly_as_the_task_itself`), which is
  why the format stays 12. A new field on `Task` goes on `BackupTask`
  too, in the same place, or that test fails. A feed's `LEFT JOIN nodes`
  with `ON_A_NODE_THEY_SEE` now means "its node is one the reader sees",
  nothing else.
- A list's admin scope is `subject_scope(&claims)`, never an inline
  `if is_admin`. A task list's priority order is `PRIORITY_RANK` /
  `T_PRIORITY_RANK` (repo/task.rs). "Overdue" and "in My Day" are
  `common::task::is_overdue` and `Task::in_my_day`.
- **A task happens once** (S5b, #332; ONTOLOGY §9). Migration 053
  dropped `recurrence` and `recurrence_parent_id`. Completing a task
  writes that task and nothing else; reopening one deletes nothing.
  `update_task` is: validate, the rights checks, the update, the webhook.
  Recurrence comes back only as a new owner decision.
  - A tab from before S5b still sends `recurrence`, and `today` with a
    completion. No request type refuses unknown keys, so both are read
    past (`a_repeat_rule_from_an_older_tab_is_ignored_not_refused`).
    Don't add `deny_unknown_fields` to a task request.
- **A task asks for attention only when it is open and its project is
  active** (S5a, S6a): `Task::asks_for_attention(project)`. My Day's
  carry-over (`Task::in_my_day`) and its Overdue zone
  (`Task::in_overdue_zone`) take the project's state as a **required**
  argument, so no caller can decide without it; a task one place counted
  out of Today and another out of the Backlog would be in neither.
  `list_my_day` builds its SQL from the same two rules
  (`repo::task::asks_for_attention`), and
  `my_day_carries_over_only_what_asks_for_attention` compares the list
  with the rule for every task state, focus day and project state.
- **"Accomplished today" on My Day** is `GET /tasks/done-count?from=&to=`
  (`TaskRepo::count_done_between`): the caller's own tasks (`&claims.sub`)
  by `completed_at`, on nodes they see, focused or not. The browser sends
  its own midnights; the server never works out the day. No token reaches it.
- `done_toggle` takes the project's state as well: completing re-stamps
  an earlier `focus_date` to today only for a task that was carried into
  Today (`asks_for_attention`). A waiting task, or one of a parked
  project, ticked in the Backlog stays where it was.
- **The Calendar's tasks follow their node** (2026-12-05, #383's
  follow-up): `list_by_due_range` lists every task due on a node its
  reader owns or was given (`owned_or_granted("n", "$1::text")`, the
  events' rule), whoever wrote it. My Day and the Backlog stay the
  caller's own tasks. The reader is bound as is, with no admin branch:
  an admin's calendar holds their own nodes, as for events.
- The three feeds (My Day, Backlog, Calendar) read one column list,
  `feed_cols(n)`, and carry `project_state` from the **same** join as
  `node_title`: the one that checks the reader may see the node. Never
  add a second join to `nodes` in a feed.
- Never use the server's UTC date for a user-facing day when the client
  can say. `done_toggle` stamps `focus_date` with the viewer's own
  `today`, and the My Day and calendar reads take their day from the
  request.

## Who a Waiting task waits on (#455)

- A row of `task_waiting(task_id, since, owner_id, person_id,
  company_id)` (migration 078), one per task, its own table so that
  `Task` and `BackupTask` carry no person. The rules are
  `common::task_waiting`; the SQL is `repo/task_waiting.rs`.
- **The day follows the status**, in `TaskRepo::update`'s transaction
  (`follow_status_on`): becoming Waiting inserts the caller's `today`
  (the PATCH's, else the server's) with no party; leaving deletes the
  row; a repeat of Waiting changes nothing. A task created as Waiting,
  or Waiting before 078, has no row: no day is made up (the
  `completed_at` rule). `cancel_open_on` leaves a row behind, so every
  read joins `t.status = 'waiting'`.
- **SECURITY, who may set a party**: the setter's own person or
  company, found by id **and** setter in the `INSERT … SELECT` that
  writes; another account's writes nothing and is the same 404 as a
  missing one. The foreign keys name the party by `(id, owner_id)`:
  no writer (a restore) can put one account's person under another's
  name. Deleting the party sets both columns NULL and keeps the day.
- **SECURITY, to whom it is named**: the mentions rule. To its owner,
  with the id; to another reader only while the party's owner can open
  the node (`owned_or_granted("n", "w.owner_id")`, a column), name only;
  otherwise `WaitingParty::Someone`. The reader is `&claims.sub`, never
  an `Option`. It rides on `ListedTask` and `MyDayTask`, never on
  `Task`.
- Routes: `GET` after a view check (hidden = missing); `PUT` checks the
  request (`refusal`), the task, `require_task_editor`, Waiting (422),
  then the repo. Not in `api_token::ROUTES`. Both are in
  `a_foreign_thing_reads_exactly_like_a_missing_one`.
- `UpdateTaskRequest.today` is read leniently: a tab from before S5b
  sent a `today` of its own, and whatever it holds must not refuse the
  save.
- The merge holds the rows after `event_people` and moves them by
  `UPDATE … SET person_id`. Backup format 26: `task_waiting:
  Option<Vec<WaitingRecord>>`; `None` puts the live rows back; either
  way only what `restorable` lets through (task back and Waiting, party
  of the row's own account, else the day alone). Purge: the
  `owner_id` column is swept; the rows go with the tasks and the
  people.

## Decisions and the undated sweep (#467)

- **"Decision needed" is a column, not a state** (owner decision,
  2026-12-13): `node_tasks.decision_since` (DATE, migration 081), the
  day it was marked. `node_tasks_decision_only_open` holds it to Open
  tasks. Tasks only: a capture never carries it.
- **Every write of `status` writes it** through `DECISION_AFTER`
  (repo/task.rs), beside `COMPLETED_AT_AFTER`: leaving Open clears it,
  `decision: true` stamps the caller's `today` (or keeps the stored
  day), `false` clears it. `cancel_open_on` (the cascade) clears it too.
  A new writer of `status` uses both fragments, or the CHECK answers it
  as a 500.
- `PATCH /tasks/{id}` refuses `decision: true` beside a status that is
  not Open from the request alone (422, `A_DECISION_IS_FOR_OPEN_TASKS`),
  and on a stored status that is not Open only **after**
  `require_task_editor`: a viewer learns nothing of the task's state.
- **Pinned is `Task::asks_for_decision(project)`**: flagged and
  `asks_for_attention`. A flagged task on a parked or closed Project is
  not pinned; the flag stays (owner decision).
- Backup format 28: `BackupTask.decision_since`, restored through
  `restorable_decision_since` (none unless Open).
- **"Keep undated"** is `review_task_kept(subject_id, task_id, kept_at)`
  (migration 082): screen state like `project_review_kept`. In the
  purge's `SETTINGS`, never in a backup. `ReviewKeptRepo::keep` writes
  a row only for the caller's own live task on a node they see
  (`owner_id = $1` and `visible_to`); anything else is the same 404.
  `&claims.sub`, no admin bypass. Which tasks the sweep lists is
  `common::review::undated`, decided in the page.

## Task dependencies (S5d, #338)

- "Task A waits for task B" is a row of `task_dependencies(task_id,
  depends_on_id, created_at)` (migration 055). The rules are
  `common::task_dependency`; the SQL is `repo::task_dependency`. The
  table has **no account column**: a link follows its two tasks
  (`ON DELETE CASCADE` both ways), so the account purge has no step for
  it. Don't add `created_by`: the purge test sweeps such columns.
- **Surfaced, never enforced** (ONTOLOGY §6.4, §12). A blocked task is in
  every list it was in, and can be completed. Don't make `blocked_by`
  part of `asks_for_attention`, the feeds' `WHERE`, or any order.
- **Shown only through tasks the reader sees.** `shown_to(task, node, $n)`
  is the one spelling: the other task is live (not in the trash) and on a
  node the reader can view. `blocked_by_count(task_id, $n)` is the one
  spelling of "how many prerequisites hold this back": `shown_to` plus
  `holds_back_sql`, which is built from `task_dependency::holds_back`
  (everything but Done; a Cancelled prerequisite blocks for good).
  The two lists, the remove, `not_shown`, the node's task list and the
  three feeds all use them
  (`the_blocked_count_is_one_rule_on_every_task_list`). Anything new that
  shows or counts a dependency does too.
- The count rides on `ListedTask` (the node's list) and `MyDayTask` (the
  feeds), **never on `Task`**: it is per reader and not stored, and a
  `Task` is also what a write answers with and what a backup reads. In a
  feed it is a correlated subquery with its own `visible_to`: a
  prerequisite sits on its own node, so this is not the "second join to
  nodes" the feeds forbid. `feed_cols(n)` takes the placeholder the feed
  binds its reader at.
- `POST /tasks/{id}/dependencies` checks, in order:
  1. a task named as its own prerequisite (`refused_outright`, 422, from
     the request alone);
  2. the task, then `require_task_editor`;
  3. the other task: `or_missing_row(TASK)`, then `can_view` on its node,
     and a hidden one is `missing(TASK)`: the same 404 as one that doesn't
     exist. It is never looked at before step 2 has passed;
  4. the repo: the limit, the loop check, the insert.
  `a_dependency_is_added_only_by_an_editor_onto_a_task_they_can_see` and
  `a_prerequisite_the_caller_cannot_see_reads_exactly_like_a_missing_one`
  hold the order; the stub panics on a write that got past a check.
- `DELETE /tasks/{id}/dependencies/{other}` checks the task and
  `require_task_editor`, and `other` **only inside the delete**: it
  removes only a link whose other task the caller is shown. No link, a
  link to a trashed task and a link to a hidden one are the same 404, so
  the route can't be used to test an id.
- **A link nobody is shown must not be left behind** (security review,
  2026-11-16). It still decides which dependencies are refused as loops:
  an editor of a shared Project could tie two of its tasks together
  through a task of their own, for good. So `TaskDependencies.not_shown`
  tells someone who **may edit** the task how many of its prerequisites
  they aren't shown, never which, and `DELETE /tasks/{id}/dependencies/not-shown`
  removes them. "Not shown" is `not_shown_sql`: `NOT shown_to` the
  reader **and** its node is hidden from the owner of the task's node
  too. One in the trash also counts where its node is visible to the
  reader (only the trash hides it). One on a node the owner sees and
  the reader doesn't never counts, trashed or live. The owner half came
  with #349: see "Links not shown". A viewer gets 0 and the count is never read for them
  (the stub panics). It is the hidden-home rule (#228).
  `a_chain_planted_through_a_hidden_task_can_be_found_and_removed` holds
  it. They never count as blocking.
- **The loop check looks at every link**, trashed and hidden included
  (`closes_loop`, the edges' CTE with `UNION`), inside a transaction that
  holds `pg_advisory_xact_lock(hashtext('ember.task_dependencies'))`.
  Without the lock two inserts close a loop together:
  `two_dependencies_added_at_once_cannot_close_a_loop` fails with it
  removed (checked 2026-11-16). A refusal names no task. It can tell
  someone who may edit one task and view another that a chain runs
  between them; node edges tell the same.
- **The limit (`MAX_PREREQUISITES`, 50) counts every row of the task.** A
  count of the shown ones alone could be stepped round through the trash
  (trash fifty, add fifty, restore). It tells an editor nothing more
  than `not_shown` already does.
- `add` sets `lock_timeout` (2 s) and `statement_timeout` (5 s) before it
  takes the lock, and answers 409 "try again" on either, or a deadlock
  (`an_add_that_cannot_have_the_lock_in_time_says_try_again`). The lock
  is one for every account, and a waiter holds a pool connection.
- `add` does not lock the two task rows. A task trashed in the same
  instant leaves an inert link (the reads leave it out); one deleted for
  good fails the foreign key, mapped to the route's 404.
- **The picker (`…/dependencies/candidates`) is bound to the person**:
  the repo takes `subject: &str`, never `Option`, and the route passes
  `claims.sub`. An admin's picker is not widened, unlike `/nodes/lookup`.
  It reads every task still to do, so it spells visibility as
  `visible_among_many`. It offers tasks still to do, not on an archived
  node, not already a prerequisite, and never one `add` would refuse as a loop: its `waits`
  CTE walks the same links as `closes_loop`, the other way
  (`the_dependency_picker_offers_only_what_can_be_added`). `q` goes
  through `escape_like`.
- Add and remove answer with the fresh `TaskDependencies`. `may_edit` is
  `require_task_editor`'s rule read for the reader, so the page offers a
  control only where the call would pass. **No webhook**: the task
  itself is unchanged.
- **Whose view a call is made for is tested**: the route tests' stub
  records the `viewer` it was given (`assert_all_seen_as`). An ordinary
  account is `Some(sub)`, an admin `None`. A route that passed `None`
  for everyone would show and remove hidden links with every status code
  unchanged. A new dependency read or write joins those assertions.
- **Counted in the node deletion preview, per reader** (2026-12-05):
  `NodeDeletionPreview.waited_on` is the links from tasks still to do on
  nodes that stay to tasks on the nodes going, counted only where the
  waiting task is `shown_to` the reader. See "Node deletion preview".

## Node deletion preview (#281)

- `GET /nodes/deletion-preview?ids=a,b` feeds the delete confirmation.
  Each id passes `require_owner`, the check `DELETE /nodes/:id` makes,
  before anything is counted. A node that fails it is left out, the same
  as one that doesn't exist: only a 403 means "not yours", any other error
  propagates. The answer is counts only (`NodeDeletionPreview`).
- `NodeRepo::deletion_preview` counts the rows the `nodes` cascade
  removes. A new table that holds a node's content, and that a person
  would miss, joins that query and `NodeDeletionPreview::losses`.
- **`still_used_by` is the one count there that is not a loss** (S7a,
  §6.3): `references` links into the nodes from live nodes that stay.
  It has its own line (`NodeDeletionPreview::warning`), never
  `losses()`. It is the one count read **per reader**: the query takes
  `viewer` (`subject_scope`) beside `caller`, and counts a link only
  when its source passes `visible_to` (§14: a warning may understate,
  never reveal). It leaves out links from nodes in `mine`, the ids that
  passed `require_owner`, not the ids as sent. It counts links, so the
  UI's batches add up; a link from a node deleted in another batch of a
  bulk delete is counted (it overstates, and still never counts a
  hidden node). A new per-reader count there takes `viewer` the same
  way.
- **`waited_on` is the second warning count** (2026-12-05): links from
  tasks still to do (`task::still_to_do()`) on nodes that stay to live
  tasks on the nodes going. Read per reader the same way: the waiting
  task must be `shown_to` the viewer (`$3`), so an admin counts all and
  anyone else never a task they can't see. Not a loss: it goes into
  `warning()`, beside `still_used_by`.

## Reverse indexes (S7a, #342)

- **One answer, grouped in the page.** `GET /nodes/{id}/edges`
  (`EdgeRepo::list_for_node_with_titles`) holds only links whose two
  ends the reader can view, so every group, count and notice built from
  it is cut to what they see. `common::connections` reads it:
  `group_of(edge_type, outgoing)` is an exhaustive match (every type and
  direction has exactly one group, so no link is left off the page),
  `grouped` orders it, `live_users` is the archive notice's count.
  Don't add a list route per group, and don't count in the browser from
  anything but this answer. (S7b's `GET /nodes/{id}/blockers` is not a
  group: it is what lies beyond the answer. Its server-side count is
  held equal to `blockers::direct` of this answer by a test.)
- **"Live"** is `common::node::is_live(status, project_state)`: not
  archived, and not a complete or cancelled Project. Not "active": that
  is a Project's state. Its SQL is `repo::node::live(alias)`, built from
  `live_words()`; `the_sql_for_a_live_node_is_the_shared_rule` holds
  them together.
- **Who may remove a link is `EdgeType::removable_by(edits_source,
  edits_target)`**, one rule for `DELETE /edges/{id}`,
  `LinkRef::removable` and `EdgeWithTitles::may_remove`. The row's flag
  binds the reader's own subject through `editable_by` (grants only; an
  admin is the NULL subject), as `require_editor` reads it.
  `a_nodes_links_say_what_each_end_is_and_who_may_remove_them` checks it
  for every type from both ends and five readers.
- **An Area is never a `derived_from` origin** (§6.5):
  `EdgeRefusal::DerivedFromArea` in `edge_kind_violation`, after the
  rights checks like every kind rule. Data health's `DerivedFromArea`
  lists the old ones (`derived_from_areas`); each item carries
  `filed: FiledRef {kind, has_home}`, and `FiledRef::fix()` is the fix
  that fits (`MakeHome`, `LinkAsSource`, `Remove`).
  `LinkRef::filing_fix_allowed` offers one only where its calls pass.
  `has_home` is said as `GET …/home` would say it: to an editor of the
  filed node any home counts, a hidden one included; to anyone else
  (the Area's owner, who is listed the item too) only a home they can
  see. `MakeHome` is applied with `POST /edges`, never the home route:
  that one replaces a home, and a stale "no home" must be refused.
- **`POST /edges/{id}/convert` with `reverse`** turns the link round in
  the transaction it already has (`EdgeRepo::convert(.., swap)`).
  `convert_ends(from, to, reverse, source, target)`: step 3 then needs
  edit rights on the old target and view rights on the old source; a
  `related_to` has no direction to turn. It is general: any link the
  caller could delete and then make the other way round.

## Blockers (S7b, #346)

- **Display only.** Nothing here writes, prevents or reorders (§6.4).
  The rules are `common::blockers`: `satisfies_dependency` (the §6.4
  table), `still_waits` (in use and not itself met), `is_blocked` (it
  still waits and has an unmet dependency: a Published Article is never
  "Blocked"), `passes_on` (a chain goes on only through a node that
  still waits, never an Area), `chain` (generic; tasks use it through
  `task_dependency::chained`).
- **The SQL twins are built from the rule's own triples**
  (`repo::node::satisfies_dependency`, `passes_on`, from
  `satisfying_triples()` / `passing_triples()`): an `IN` over whole
  `(kind, status, state)` rows with `COALESCE(project_state, '')`.
  Never `NOT (state IN (…))`: it is NULL for a node with no state and
  drops the row. `the_sql_for_a_met_dependency_and_for_going_on_are_the_shared_rules`
  holds them to the rule.
- **A walk's row is the link alone**, `(source_id, target_id)`, and its
  halves are joined with `UNION` (`EdgeRepo::blockers`,
  `TaskDependencyRepo::chain`). A depth or a path in the row makes every
  pass a new row, and a legacy loop (a restore keeps one) never ends.
  The cut (`LIMIT CHAIN_LIMIT + 1`, numbered with `row_number()`)
  comes before the titles are joined, and the link past the limit is the
  one dropped: it is the last found, so nothing kept hangs on it. Never
  trim by the order of the joined rows: that dropped a link from the
  middle of a long chain. The limit counts the node's own unmet
  dependencies too.
- **Every hop checks the reader, and so does the start.** The start's
  own visibility is in the SQL of all four reads (`blockers`,
  `blocked_by_for_nodes`, `chain`, `blocked_tasks_for_nodes`), though
  every route checks it first: a count of links from a hidden node is a
  link with a hidden end. A link is taken when its target is
  `visible_to` the reader (tasks: `shown_to`) and not met. The walk
  stops at a hidden node and shows nothing beyond it, even a node the
  reader could read: "stops here" and "nothing further" must be one
  answer. `a_chain_of_blockers_is_walked_only_through_what_its_reader_can_see`
  checks that every node of a chain hangs on a link the reader finds in
  that hop's own `list_for_node_with_titles`.
- **`ViewedNode.may_edit`** (2026-12-05) is `require_editor` read for
  the caller: only a 403 is "no", any other error propagates. The page
  offers a write control by it; it grants nothing. `links_not_shown` is
  asked of the repo only when it is true.
- **A per-reader count never goes into `Node`.** `GET /nodes/{id}`
  answers `ViewedNode { node, blocked_by }` (the `ListedTask`
  precedent). `Node::edge_count` is the cautionary case: only `list`
  fills it, and the dashboard's internal `list` call runs with no
  subject.
- **The cards' counts** (`ProjectDashboardEntry::blocked_by`,
  `blocked_tasks`) are read in `dashboard_entries` with
  `subject_scope(claims)`, after its five other reads: a Focus card may
  be someone else's Project. `blocked_tasks_for_nodes` reuses
  `blocked_by_count`; the caller has checked the nodes.

## Links not shown (#349, ONTOLOGY §14)

- A link's source needs an editor and its target only a viewer, so an
  editor of a shared node can link it to a node its owner can't see; a
  share ending hides a link too. Nobody lists such a link for the owner,
  and it still decides loop refusals and reads as a blocker to whoever
  sees both ends (owner decision 2026-11-17: it stays a real link until
  removed).
- **`EdgeRepo::not_shown(node, viewer)` and `remove_not_shown`** share
  one predicate (`not_shown_predicate`): the link is one
  `EdgeType::is_its_nodes_to_clear(outgoing)` accepts, the reader holds a
  grant to edit the node (`editable_by`), and the other end is visible
  **neither to the reader** (`visible_to`) **nor to the node's owner**
  (`owned_or_granted("o", "n.owner_id")`).
- **The owner half is the security of it.** "Hidden from the reader"
  alone tells an editor of a shared node how many private nodes its
  owner links it to, and gives them one statement that deletes those
  links. `an_editor_is_not_told_of_and_cannot_clear_the_owners_private_links`
  holds it. The task rule shipped without it in 3.26.0; `not_shown_sql`
  in `repo/task_dependency.rs` has it now
  (`an_editor_is_not_told_of_the_owners_private_prerequisites`).
- **The owner is a column in the SQL**, never a bound value: bound as
  an `Option`, a NULL reads as "sees everything" in `visible_to`. Use
  `owned_or_granted(alias, "n.owner_id")`.
- **Which links** is `EdgeType::is_its_nodes_to_clear`, derived from
  `removable_by`: what the node's editor could remove if shown it. Not
  an incoming `contains` (the Home row), not another node's link into
  this one, never a `wiki_link` (counting it would let `[[a guess]]`
  probe titles). The SQL's type lists come from
  `EdgeType::a_nodes_to_clear`; don't write the names in a query.
- **The remove is one statement that applies the predicate itself.**
  Never delete ids taken from an earlier count: a link that became
  visible meanwhile must stay. No lock: taking a link away can't make a
  loop or a second home.
- **Routes.** `GET /nodes/{id}` fills `ViewedNode.links_not_shown` only
  when `require_editor` passes (else 0, and the repo isn't asked).
  `DELETE /nodes/{id}/edges/not-shown` calls `require_editor` before
  anything is read, so a foreign and a missing id answer alike (403, as
  node routes do). Both pass `subject_scope(&claims)`: an admin is shown
  every link, so their count is 0 and their remove takes nothing.
- **Never write it into History, a webhook or the activity log**: each
  would tell the node's viewers the count. The route logs the node id
  and the number on the server.
- **"The node's owner" is `nodes.owner_id`**, seeing by ownership or a
  grant. Not a second Owner by grant (their private link is told to the
  canonical owner), and not what an admin opens by role: SQL can't read
  a token. `the_owner_of_the_rule_is_the_account_the_node_belongs_to`
  pins all three, with the one thing two editors learn together (whether
  the owner sees a third person's node one of them linked to). Changing
  any of it is a decision, not a fix.
- **An editor's unexplained loop refusal is left to the owner.** A link
  the owner sees and a shared editor doesn't still decides loops for
  that editor, and they are told nothing: it is the owner's link.
- **The hidden home is a different, older rule** (`home_for`, #228): it
  has no owner half, so an editor of a shared child is told of a home
  that is the owner's own private node, and may free the child. Owner
  decision of #228; raised again with the owner in the review of #349.
- **The task rule follows the task**, and only its Project's owner
  moves it to another account (#351; "Task rules"). `not_shown_sql`
  reads the owner of the task's *current* node. An editor could once
  move a task to a Project of their own and so become that owner; the
  move is refused now. Never gate a move on whether hidden
  prerequisites exist: that refusal would be the count's answer.

## Security rules from the 2026-11-10 audit

- **A note or task follows its node's rights, not its author's** (owner
  decision). `require_task_editor`: an editor of the task's node, never
  its owner as such. Since S5c a task can't be taken off its node either
  (422): that was one way to keep a task after a share ended. A move to
  a Project of the editor's own was the other, refused since #351 (see
  "Task rules"). Notes:
  `repo::note::author_may_write` (author **and** still an editor) for
  update, `may_remove` (that, or the node's owner, or an admin) for
  delete and restore; the routes pass a `NoteActor`. The owner's feeds
  (My Day, calendar, backlog, notes feed) leave out an item whose node
  the reader can't see (`ON_A_NODE_THEY_SEE`; the notes feed's inner
  join). Never let `owner_id = caller` alone open something that hangs
  on a node. Rights read the `permissions` table only: a pg test's node
  needs its creator's Owner row (`own` in `pg_tests`).
- **Only an admin's invite creates an account** (owner decision).
  `invite` answers a non-admin 422 (`NO_ACCOUNT_FOR_ADDRESS`) before
  anything is asked of Cognito beyond the lookup. Any new route that can
  reach `UserDirectory::create_user` needs `is_admin`.

- **A task event is sent with `dispatch_task_event`, never `dispatch`**
  (owner decision, 2026-11-16). It goes to the hooks of the task's
  author only while that person can still see the task's node
  (`NodeRepo::visible_titles`, the `visible_to` rule: they own it or hold
  a grant). A task follows its node's rights: someone whose share ended
  used to keep hearing about the tasks they wrote there. The author is
  read as an ordinary account (`Some(subject)`), so an admin's hooks hear
  only about nodes the admin owns or was given; a failed read sends
  nothing. The node `dispatch` **refuses** a task event
  (`common::webhook::is_task_event`), so a call site can't skip the
  question however it passes one (`the_node_dispatch_refuses_a_task_event`);
  the delivery itself is the private `fan_out`. Node events stay with
  `dispatch`, to the node's owner. `WebhookRepo::list_active_for_event`
  takes the owner and reads only their hooks. A task moved onto a node
  its author can't see is no longer told to them. "Sees" is the lists'
  rule (`visible_to`: owns it or holds a grant), not the routes'
  (`permissions` only); they differ for a creator whose Owner row an
  admin removed.

- **A node's owner always holds an Owner grant** (migration 071, #412
  entry 5). Node routes read `permissions` only; the lists read
  `owner_id`. A node without the row is listed to its owner and refused
  by every route, and only a token shows it (an admin's role passes).
  Anything that writes nodes in bulk ends as `restore_into` does, with
  `OWNER_GRANTS` (backup.rs) after the archive's grants.
- **Every grant path calls `guard_canonical_owner`**: grant, update,
  revoke *and invite*. `PermissionRepo::grant` is an upsert, so any new
  route that ends in it can rewrite the creator's row.
- **A node's grants are listed with `list_visible`**, never `list`, in
  anything a non-owner can call. `list` is for checks inside a route that
  already required Owner.
- **History for a non-owner goes through `common::activity::redact_emails`.**
  New metadata that holds an address joins `EMAIL_KEYS`.
- **An id in the path gets its own ownership check** even when the route
  already checked the node: `attach_tag` loads the tag and answers a
  foreign one like a missing one.
- **A URL the app will open is `common::node_link::is_web_url`** (http or
  https from the first character). The forms send
  `with_web_scheme(typed)`.
- **Roles come from the token, so removing `admin` needs
  `auth::demoted`**: the route writes `admin_demotions`, then the
  in-memory `DemotedSet`, then asks Cognito. `validate_and_map` drops
  `admin` from a token issued at or before the demotion. The purge deletes
  the row; the daily sweep drops rows older than a day.
- **Webhooks**: create and update call `validate()`; at most
  `MAX_WEBHOOKS_PER_OWNER` per account. Each delivery runs in
  `webhook_dispatch::in_a_slot` (`MAX_IN_FLIGHT`). The client stays one
  per hook: it carries that hook's pinned DNS answer, and a shared client
  can't.
- **A route that fetches something by its own id answers a foreign id
  like a missing one**: `permissions::or_missing_row(WHAT)` on the fetch
  and `or_missing(check, may_see, WHAT)` on the rights check. `may_see`
  is whether the caller can already see the thing (`can_view` on its
  node, or it being their own grant): only then is a refusal a 403. The
  test `a_foreign_thing_reads_exactly_like_a_missing_one` lists every
  such route; a new one joins it.
- **A count shown beside a node counts only what its reader can see**:
  the node list's link count is `visible_link_counts`.
- **The edge proxy sets `X-Forwarded-For $remote_addr`**, never
  `$proxy_add_x_forwarded_for`: the API's limiter keys on that header.
  Tests in `routes/mod.rs` read `deploy/nginx.prod.conf` and hold this
  and the limits.
- **`release.yml` prints no API log lines**: its log is public.
- **The production logs don't keep what a person typed** (2026-11-18).
  - The proxy's access log (`deploy/nginx.prod.conf`) is the `noquery`
    format: the path, never the query string (`/api/people?q=…`, the
    sign-in callback's `code`) nor the Referer. Each `server` block
    names it, because that replaces the image's default.
    `the_proxys_access_log_keeps_no_query_string` holds it. Only this
    proxy: `deploy/nginx.conf` (local and e2e) and the Kubernetes
    ingress keep their defaults.
  - Still true: nginx's error log names the request line of a request
    it refuses or fails, and `/api/nodes/slug/{slug}` has a slug in its
    path. A new route that takes personal text takes it in the body
    where it can, not in the query string.
  - **Every search is a POST** (2026-12-03): `POST /search`,
    `/people/search`, `/nodes/lookup`, `/notes/feed`,
    `/tasks/{id}/dependencies/candidates`, `/nodes/resolve-titles`. Each
    is POST only since 2026-12-04 (the GETs answer 405), and `GET
    /people` refuses a `q` rather than ignore it. The `the_posted_…`
    route tests and `no_typed_text_is_read_from_a_query_string` hold
    them. A new search or filter that takes typed text is a POST from
    the start; never add a GET twin "for convenience". A POST costs the same rate
    budget as a GET (one limiter for every method), and the service
    worker caches no POST.
  - Postgres runs with `log_error_verbosity=terse`
    (`the_production_database_logs_errors_tersely`): no DETAIL ("Failing
    row contains", "Key (…)=(…)"), HINT or CONTEXT. What it still logs:
    a value quoted in an error's own message (a bad cast), and the text
    of a failed statement, literals included: so never build SQL with a
    value in its text, in a migration or a backfill either. What it
    costs: the log no longer says which rows deadlocked or which
    trigger raised, and the API logs only sqlx's message, so a
    constraint's detail is recorded nowhere.
  - A change to the database's command line in the compose file makes
    the deploy recreate its container (`api` depends on it): a restart
    of a few seconds. Take the VM snapshot first, as for a migration.

## Personal API tokens (#412; `common::api_token`, migration 068)

- **The token path comes first in `require_auth`**: a bearer value that
  starts with `et_pat_` is checked as a token (`auth/api_token.rs`) and
  never falls back to the cookie or the e2e bypass. A refusal is a 401
  whose message is `Refusal::code` (`token_invalid`, `token_expired`,
  `token_revoked`), never the value.
- **SECURITY: no role.** `claims_for` builds the claims with
  `roles: []`, so an admin's token is an ordinary account
  (`subject_scope` is `Some`, `require_admin` refuses). Never copy the
  owner's groups onto a token.
- **SECURITY: deny by default.** The route must be in
  `common::api_token::ROUTES` (method and matched pattern) for a scope
  the token holds, or it is 403 before the handler runs. A new route is
  closed to tokens until it is added there, after asking what it
  answers. Never add the export, people, companies, events,
  attachments (they have `files:read`), webhooks, permissions, admin, metrics, backups, auth,
  usage or token routes to `nodes:read`.
  `nodes_read_only_reads_and_notes_write_only_adds_notes` holds each
  scope to what it says.
- The token routes (`routes/api_tokens.rs`) are owner only, no admin
  bypass (`&claims.sub`), and refuse a call that carries `TokenCaller`
  (a token's) even though the gate already did.
- **Storage**: the SHA-256 of the whole secret (256 random bits from
  `aws-lc-rs`), looked up by hash; no pepper (a 256-bit secret can't be
  brute-forced from its hash, and a pepper's rotation would end every
  token). Never `DATA_KEY`. The secret is in `CreatedToken` alone, whose
  `Debug` hides it; it is never logged. The log names the token's id.
- `touch` writes the last-used snapshot at most once a minute per token.
- **Renew** (`POST /tokens/{id}/renew`, session only): `ApiTokenRepo::renew`
  holds the old row `FOR UPDATE` (by id **and owner**), refuses a revoked
  one (`Renewed::Revoked`, 422: it was stopped on purpose), revokes it,
  then inserts the new one copying name, note and scopes, under the same
  active-count bound, all in one transaction. Two renewals of one token
  make one new token (`a_renewal_replaces_a_token_in_one_step`). The
  page renews for `lifetime_days` of the old token.
  - **A renewal is the only way a token's scopes change** (#481, owner
    decision 2026-12-15). The body's optional `scopes` (`renew_scopes`,
    checked as a create's) replace the old ones in the insert
    (`COALESCE($8::text[], scopes)`); none keeps them. **Never add an
    in-place scope edit**: it would give a power to a secret that may
    already have leaked. A renewal mints a new secret and stops the old
    (`a_renewal_can_add_a_scope_and_only_with_a_new_secret`).
- **`GET /tokens/current`** is the only token route a token may call:
  `common::api_token::SELF_ROUTE`, allowed for every scope by
  `token_may_call` (the auth layer's one rule), and kept out of
  `ROUTES`. It answers `TokenSelf` (no note, no last call) for
  `TokenCaller.id` and the claims' owner; with a session, 404. **Never
  let a token make, renew, list or revoke tokens**: each such handler
  calls `session_only`.
- **Purge, backup**: `api_tokens` is in `SETTINGS` (the purge deletes an
  account's tokens and the preview counts them). Tokens are in no backup
  (no credential goes into an archive) and a restore leaves them alone.
- Suspension: the token path runs inside `reject_suspended`, so a
  suspended account's tokens stop at once.
- **`notes:write` (stage 2, migration 069) adds notes, nothing else.**
  Its routes are the two note creates; `nodes_read_only_reads_and_notes_write_only_adds_notes`
  holds the table to that, and the edit, delete and restore of a note
  stay closed to it (`a_notes_write_token_adds_notes_…`). The edit is
  `notes:edit`'s (#520) and the delete `notes:delete`'s, both below.
  - The mark is `node_notes.via_token_id` / `via_token_name`, set by
    `NoteRepo::create_via` from `TokenCaller` (inserted by the token
    path, never read from the body: `a_note_typed_in_the_app_is_never_marked_…`).
    No foreign key: deleting a token's record leaves History as it was.
  - **SECURITY: the name is the author's.** `Note::for_reader` drops it
    for anyone but the note's owner; every route that answers a note
    calls it (`list_notes`, the feed, `saved`). A new one does too.
    Everyone is told *that* a token wrote it (`via_token`).
  - Not in a backup (`BackupNote::from` leaves it out): a restored note
    loses the mark. An edit in the app keeps it; a token's edit
    (`notes:edit`) moves it to that token.
- **`notes:edit` corrects a note its owner wrote** (#520; typed notes too
  since the owner decision of 2026-12-23; no migration): `PATCH /notes/{note_id}`, and nothing else.
  Implied by no scope and implying none.
  - **From the request alone** (`common::api_token::note_edit_refusal`,
    422 before any lookup): no `color` (refused, not dropped; the stored
    colour stays) and `expected_updated_at` required. `dated_at` is
    allowed, as in the app (2026-12-23). The route reads
    `UpdateNoteBody` to know what was sent. A session's edit is
    unchanged and reads no version.
  - **SECURITY: `NoteRepo::correct` holds every rule in the statement
    that writes**: `author_may_write` (the session's rule),
    not in the trash, `updated_at = $expected`. No row is
    `NotFound` in the same words for all of those, and
    `PreconditionFailed` only when the same rights hold without the version: a 412 can't probe a note. Don't
    move any of them to the route.
  - **No copy of the replaced words is kept** (owner decision): keeping
    them would put a note's text in a second table. The version is
    what keeps a token off words it has not read.
  - **No token rule asks how the content was written** (owner decision,
    2026-12-23: the owner writes through an assistant, so a mark doesn't
    say whose words they are). Limit a token by scope, rights and version,
    never by `via_token_id`.
  - The mark (`via_token_id`, `via_token_name`) becomes the editing
    token's; `created_at` is untouched and `edited_at` stamped as for any
    edit. It is one of the statements that write a note's text, so it
    calls `sync_note_on` on its connection.
  - Restore stays closed to every token; delete is `notes:delete`'s.
  `a_notes_edit_token_corrects_a_note_at_its_version_and_nothing_more`,
  `a_token_corrects_its_owners_notes_at_the_version_it_read`.
- **`notes:delete` deletes any note its owner may delete** (owner
  decision, 2026-12-23; no migration): `DELETE
  /notes/{note_id}?expected_updated_at=`, and nothing else. Implied by no
  scope and implying none. Typed notes too, as for `notes:edit`.
  - The version is required (422 from the request alone,
    `NOTE_DELETE_NEEDS_VERSION`): the note may have been edited since. It
    is in the query: a DELETE's body is dropped by some clients, and an
    instant is no typed text.
  - **SECURITY: `NoteRepo::delete_at` has the session's rule**
    (`may_remove`), through the one statement both use (`tombstone`). A
    token has no role, so the admin's branch never applies to it. The 412
    is told only to someone who may delete the note.
  - The delete is the ordinary tombstone (30 days). Restore stays closed to
    every token: it could bring back a note a person deleted. So does
    the trash's list. History says a note was deleted, with
    `via_token: true`, as for a session's delete.
  `a_notes_delete_token_deletes_a_note_at_its_version_and_nothing_more`,
  `a_token_deletes_the_notes_its_owner_may_at_the_version_it_read`.
- **`nodes:write` (stage 3, migration 070) saves a body or a Brief,
  nothing else.** Routes: `PUT /nodes/{id}` and `PUT
  /nodes/{node_id}/brief`, and since #465 `PUT /nodes/{id}/project-state`
  (below). Everything else that writes a node (create, delete, home,
  edges, version restore, Brief delete, duplicate) stays closed: the
  scope-table test and
  `a_nodes_write_token_saves_a_body_only_and_only_at_a_stated_version`.
  - **A body save is refused from the request alone** by
    `common::api_token::body_save_refusal` (422, after `validate`, before
    any read): a title, status, metadata or project status; no body; no
    `expected_updated_at`. So the version check is always on, and a 412
    is the usual answer to a stale read.
  - **Reversible**: before a token's save the route snapshots the body
    as it is (`snapshot_body`, unmarked, after `require_editor`); after
    it, the new body is a version marked with the token
    (`NodeVersionRepo::record_via`). The audit gets an `edited` line with
    `"via_token": true` every time (no coalescing into or after one).
  - **A Brief's 412 says what to send** (`common::brief::version_refusal`):
    no Brief now (send null or nothing), a Brief and no version (send
    its `updated_at`), or a changed one. The app reads only the status.
  - **A Brief saved with a token always supersedes** (`save_via`): the
    one it replaces goes to History (`brief_superseded`, `"via_token":
    true`), never updated in place, even for its own author in the
    window. A session save clears the Brief's mark.
  - **SECURITY: the name is the maker's.** `NodeVersion::for_reader`
    (the saver, `created_by`) and `ProjectBrief::for_reader` (the
    author) drop it for anyone else; `list_versions`, `get_brief`,
    `save_brief` and the dashboard's Briefs call them. History and
    Activity metadata hold only `via_token: true`, never the name.
  - The marks are `via_token_id` / `via_token_name` on `node_versions`
    and `project_briefs` (set together, 1..80 chars, no foreign key).
    Backups read `BACKUP_COLS` / `BACKUP_COLUMNS`, which leave them out.
  - `nodes:delete` is not built (owner: separate and off).
- **A token and a Project's state** (#465, owner decision 2026-12-13).
  - `PUT /nodes/{id}/project-state` is on `nodes:write` in the scope
    table: Park and Make active. **Complete and Cancelled also need
    `projects:close`** (`Scope::ProjectsClose`), which opens no route of
    its own. `common::api_token::state_change_refusal` decides it from
    the token's scopes and the state asked for, **before** the rights
    check, so its 403 says nothing about the node. The route reads the
    scopes from `TokenCaller::scopes`, set by the auth layer.
  - **A token's close has no confirmation step** (owner decision): the
    cascade closes what is still open under the project.
    `routes::nodes::token_close` reads the plan (`cascade_preview`) and
    confirms that plan's token itself, so the repo keeps its one rule; a
    plan changed between the read and the write (412) is read once more.
    A repeat of the closed state stays a no-op: the catch-up needs an
    explicit `confirm`, as for anyone. Don't add a "no confirm" path to
    the repo.
  - That is why closing is its own scope: with no confirmation, a leaked
    `nodes:write` token must not cancel tasks and sub-Projects in bulk,
    and re-opening brings none of them back.
  - Every History entry of a token's state write says
    `"via_token": true` (`state_actor`: the master, each closed
    sub-Project, `cascade_closed`), never the token's name.
  - **`PUT /nodes/{id}` that carries `project_state` is a 422 for
    everyone** (`project_state::SET_ON_ITS_OWN_ROUTE`, from the request
    alone), read by the route's `UpdateNodeBody`. It used to be dropped
    silently, and a client believed the park had worked. Not a field of
    `UpdateNodeRequest`, which the app builds in many places.
  - The plan route (`GET …/project-state/cascade`) stays closed to tokens.
- **The create scopes create, never change or delete** (owner decision
  2026-12-06): `nodes:create` (`POST /nodes`), `edges:write` (`POST
  /edges`), `people:write` (`POST /people`, `POST /nodes/{node_id}/people`),
  `events:read` (`GET /events`, `/events/{id}`, `/nodes/{id}/events`),
  `events:write` (`POST /events`, `PUT /events/{id}/people/{person_id}`;
  since #487 also `POST /nodes/{node_id}/debrief` and `PUT`/`DELETE
  /events/{id}/no-debrief-needed`, the owner's own review mark).
  Every route keeps its own checks; the gate only lets it run.
  `each_create_scope_opens_its_routes_and_no_change_or_delete` holds the
  closed list (delete, rename, convert, home replace, person edit,
  membership change, event change).
  - **`edges:delete`** (#567, 2026-12-29; no migration) opens `DELETE
    /edges/{id}` and nothing else, under the route's own checks
    (`EdgeType::removable_by`, the wiki-link refusal, a hidden link reads
    as missing). **Implied by no scope and implying none**: never fold it
    into `edges:write`. The conversion, `PUT`/`DELETE /nodes/{id}/home`
    (it replaces a home, hidden ones included) and `DELETE
    /nodes/{id}/edges/not-shown` (bulk) stay closed to every token. A
    token re-homes a node in two calls: delete the `contains` link, then
    `POST /edges`. A link has no History, so a removal leaves no line;
    the audit is the token's log line and the usage count.
    `an_edges_delete_token_removes_a_link_only_where_its_owner_may`,
    `removing_a_link_is_its_own_scope_that_nothing_else_brings`.
  - A node a token creates logs `created` with `"via_token": true`
    (`node_created(.., via_token)`), so Activity says "via an API
    token". Links, people, memberships and events have no History and
    no mark.
- **Files** (#488, owner decision 2026-12-15; no migration):
  `files:read` (`GET /nodes/{id}/attachments`, `GET
  /attachments/{id}/download`) and `files:write` (`POST
  /nodes/{id}/attachments`). **SECURITY: neither implies the other, and
  no other scope implies either**: a file can hold far more than a note.
  Each route keeps its own checks. A token's upload is held to
  `MAX_UPLOAD_BYTES` while it is read (`read_upload`), so a refused file
  is never held whole. Since #517 that is the app's own 50 MB (owner
  decision 2026-12-19; it was 10): a leaked `files:write` token fills the
  store five times faster, accepted because nothing implies the scope.
  The route's body limit is the same number and answers first; keep the
  check all the same. Activity says `"via_token": true`.
- **`files:delete`** (#517, owner decision 2026-12-19; no migration):
  `DELETE /attachments/{id}` and nothing else. **SECURITY: implied by no
  scope and implying none**: it is the one token write that can't be
  undone (the row goes, the trigger queues the stored file). The route's
  checks are the session's (`require_editor` on the file's node; a file
  the caller can't see is the missing one). Every delete, a session's
  too, logs `attachment_deleted` with the file name, and `"via_token":
  true` for a token. **The line is written by `AttachmentRepo::delete`,
  in the transaction that deletes** (the route passes `state_actor`): a
  delete that can't write its line is not made
  (`a_files_delete_is_logged_with_its_name_or_not_made`). Never move it
  to `log_activity`, which runs after the commit and drops its error.
  Never fold the scope into `files:write`.
  `a_files_delete_token_deletes_only_where_its_owner_may_and_activity_says_so`.
- **`nodes:rename`** (#517, owner decision 2026-12-19; no migration)
  opens no route: with `nodes:write`, a token's `PUT /nodes/{id}` may
  carry `title` (`common::api_token::rename_refusal`, a 403 from the
  scopes and the request alone, before `body_save_refusal` and any
  lookup). `expected_updated_at` stays required. No `PATCH /nodes/{id}`:
  one write route per thing.
  - **A title has no version, so the way back is the `renamed` line**
    (`from`, `to`, `"via_token": true`), written by `PgNodeRepo::save` in
    the transaction that renames, for an actor whose metadata says
    `via_token` (the route passes `state_actor`). A rename that can't
    write its line is not made
    (`a_tokens_rename_is_logged_with_the_old_title_or_not_made`). Never
    move that line to `log_activity`, which runs after the commit and
    drops its error.
  - A rename in the app writes no `renamed` line (the editor sends the
    title with every save); logging those is a separate decision.
  - A token's save with no body is a rename or a publish alone: no
    version snapshot and no `edited` line.
- **`nodes:publish`** (owner decision 2026-12-24; no migration) opens no
  route: with `nodes:write`, a token's `PUT /nodes/{id}` may carry
  `status` as `draft` or `published`
  (`common::api_token::publish_refusal`, a 403 beside `rename_refusal`).
  **Never `archived`** (`body_save_refusal`, 422): Draft and Published are
  labels, archiving hides a node from every list. The way back and the
  audit are the `lifecycle_changed` line the save's transaction writes,
  with `"via_token": true`
  (`a_tokens_publish_is_logged_and_shares_the_node_with_nobody`).
- **`tasks:write` adds and changes tasks, nothing more** (owner
  decision 2026-12-06; no migration). Routes: `POST
  /nodes/{node_id}/tasks`, `POST /tasks`, `PATCH /tasks/{id}`, each with
  the app's own checks (`require_editor`, the Tasks capability,
  `require_owner_to_move_out`). Delete, restore, reorder and every
  dependency route stay closed
  (`a_tasks_write_token_adds_and_changes_tasks_and_deletes_none`).
  - **No mark on the task**: tasks have no History and no "via" column.
    The audit is the token's log line (token id, route, status) and its
    last use. Adding a mark needs a migration and a place to show it.
- **`tasks:delete`** (#572, 2026-12-30; no migration) opens `DELETE
  /tasks/{id}` and nothing else, under the route's own check
  (`require_task_editor`; a task on a node the caller can't see reads as
  missing). **Implied by no scope and implying none**: never fold it into
  `tasks:write`. The delete is the session's tombstone, but the app has no
  page of deleted tasks (only the Undo toast restores one) and restore
  stays closed to every token, so to the owner the task is gone, and for
  good after `TRASH_KEPT_DAYS`. Its dependency links go inert (the reads
  leave a trashed task out). No version is asked: `tasks:write`'s `PATCH`
  asks none either, and a task has no History to keep. The audit is the
  token's log line and the usage count (`api:` route), and `task.deleted`
  to the author's hooks as for a session.
  `a_tasks_delete_token_deletes_a_task_only_where_its_owner_may`,
  `deleting_a_task_is_its_own_scope_that_nothing_else_brings`.
- **`people:details` and `people:edit`** (#494, owner decision
  2026-12-16; no migration): `GET /people/{id}` (the whole card) and
  `PATCH /people/{id}`.
  - **Scopes of their own**: widening `people:read` would hand phones,
    addresses, birthdays and notes to every token that holds it.
  - **The `PUT` stays closed**: it replaces the card, and a field a token
    left out would be erased with no version to go back to. The `PATCH`
    (`common::person::PersonPatch`) changes the named fields onto the
    card as stored, requires `expected_updated_at` (checked in the
    statement that writes), and refuses an unknown field (#465's lesson).
  - It answers `PersonSaved` (id and version), never the card: else
    `people:edit` alone would read it.
  - Nothing marks a change as a token's: a person has no History. The
    audit is the token's log line.
- **`people:read` reads the People directory, nothing more** (owner
  decision 2026-12-06; no migration: scopes are a `TEXT[]` with no list
  in SQL). Routes: `GET /people/directory`, `POST
  /people/directory/search {q}`, `GET /people/directory/{id}`
  (`routes/people.rs`; open to a session too, owner only, no admin
  bypass). `/people` itself, a person's card and every other People
  route stay closed to every token.
  - **SECURITY: its own scope**, not part of `nodes:read`: a leaked
    reader of notes must not also read contacts.
  - **Fields**: `common::person_directory::DirectoryEntry` (id, name,
    company line, position, the email addresses without labels).
    `DirectoryEntry::of` names each field it takes, so a field added to
    `Person` is not told to a token until someone decides it is. Never
    phones, postal addresses, a birthday, the notes, the owner or dates
    (`a_token_is_told_the_matching_fields_and_nothing_else`).
  - **A node's members** (#451, owner decision 2026-12-09):
    `GET /nodes/{node_id}/people` is open to `people:read`, after the
    route's own `require_viewer`. A token is always answered
    `MembershipView::redacted` (id, person id, name, role), even on its
    own account's Project where a session gets the card: the handler
    matches on the `TokenCaller` extension. Adding a member stays
    `people:write`
    (`a_people_read_token_reads_a_nodes_members_by_name_and_role_only`).
  - **The search matches those fields only** (`DirectoryEntry::matches`,
    in Rust over the owner's list, at most `DIRECTORY_SEARCHED`), never
    the repo's `q`: that one also matches phones, and a token could learn
    a number one digit at a time. The text is in the body.
  - Linked companies are not in an entry (Companies stay closed): a
    person whose line a link replaced (S10b) has `company: null`.

- **`tags:write`** (#507, 2026-12-18; no migration): `POST /tags`,
  `POST` and `DELETE /nodes/{id}/tags/{tag_id}`, each with the app's own
  checks (`require_editor`; a tag not the caller's is the missing one).
  **A tag's rename and delete stay closed to every token**: a delete takes
  the tag off every node at once, with nothing to bring it back. Reading
  the tags stays `nodes:read`'s. Activity's `tag_added` / `tag_removed`
  carry `"via_token": true` (`tag_change`), never the token's name.
  `a_tags_write_token_creates_and_attaches_its_owners_tags_and_nothing_more`.
  - **SECURITY: taking a tag off is `common::tag::removable_by`**, for a
    session and a token alike (review of #509): the caller's own tag, or
    any tag when they hold Owner on the node (`require_owner`; only a 403
    means "no"). To anyone else a tag that isn't theirs is the same 404 as
    a missing one, and nothing is logged. It used to check the node alone:
    an editor of a shared node took off its owner's tags.
    `a_tag_comes_off_only_for_its_owner_or_the_nodes_owner`; the stub
    panics on a tag taken off past the rule. The tag bar reads the same
    function for its remove button.
  - **An account holds at most `common::tag::MAX_TAGS`** (1,000),
    checked in the insert (`TOO_MANY_TAGS`, 422), for a session and a
    token alike: the tag list is answered whole, and no token deletes a
    tag. A bound, not a quota (the companies' rule); a restore brings back
    what its archive holds. `an_account_holds_only_so_many_tags`.
- **`Node::edge_count` on `GET /nodes/{id}`** (#507) is set in the route
  from `NodeRepo::link_count(id, subject_scope)`, the list's own count
  (`visible_link_counts`). The repo's `get` still answers 0: a `Node` from
  anywhere else (a write's answer, the slug route, a backup) has no
  reader.
- **`favorites:write`** (#472, owner decision 2026-12-14): the four
  `/favorites` routes, owner only as for a session. **A token works with
  node favorites only** (`common::favorite::token_sees`): the list drops
  web links, `POST` with a `url` is 422 from the request alone, `DELETE`
  of a link is `missing("favorite")` like an unknown id (checked before
  the repo), and a reorder must name each node favorite once
  (`token_reorder`, which writes the order into the node favorites' own
  slots so the links keep theirs). Why: a link's address can hold a
  secret, and a token could plant a look-alike link. The node-wide pin
  (`PUT /nodes/{id}/pin`) is a different thing and stays closed.
  `a_favorites_token_works_with_node_favorites_and_never_sees_a_link`.

## Usage counters (2026-12-05; `common::usage`, migration 067)

- **Anonymous by construction.** `usage_daily(day, event, count)` and
  `usage_paths(day, from_page, to_page, count)` have no account column,
  and no statement in `repo/usage.rs` takes one. The day is the
  database's `CURRENT_DATE`, never the browser's; there is no time of
  day. Don't add a subject, a session, an id or a timestamp: that turns
  statistics into a log of a person.
- **Only names from the closed list are stored**: `common::usage::tally`
  parses each name (`Event::parse`, `Page::parse`) and drops the rest,
  so a tab from another release keeps working (204 whatever it sent)
  and no free text can reach the table. A page is a route
  (`Page::of_path`), never a path. A new name joins `Page` or `Action`.
- `POST /usage` is any signed-in person's, behind `require_auth` and the
  rate limiter, with `DefaultBodyLimit` of `MAX_BODY_BYTES`. The tally
  holds each key once, so one `INSERT … SELECT … UNNEST … ON CONFLICT`
  per table never meets the same row twice.
- `GET /admin/usage` is `require_admin`; `report_days` holds the window
  to 1..=`KEPT_DAYS`.
- **The report over time** (2026-12-21; `common::usage_report`): the
  answer carries `today` (the database's `CURRENT_DATE`, never the
  browser's) and `daily`, each name's count per day. A day's `api:` rows
  are summed in SQL under one bound name (`API_CALLS`): by route the
  series would grow with every route. The three readings (`weekly_actions`,
  `rhythm`, `feature_use`) are pure functions over it. `FEATURES` groups
  pages and actions by purpose; **a new `Action` joins one feature**
  (`every_action_is_in_one_feature_and_nothing_is_in_two`), a new page
  joins one or none. Nothing new is stored for the report.
- Not account data: in no backup, no restore, no purge (the purge
  sweep test finds no owner column).
- **Token calls** (#470) are `Event::Api(ApiRoute, Outcome)`, counted by
  `auth/api_token.rs` (`state.count_api_call`) at the scope gate and
  after the handler answers, into `AppState::api_usage`
  (`common::usage::ApiCounter`), and written by `flush_api_usage` once a
  minute (main.rs). The route is an index into `api_token::ROUTES`,
  `SELF_ROUTE` or `Closed`, never a path: a new route joins the names by
  joining `ROUTES`. The pattern is read with
  `common::api_token::bare_pattern`, the gate's own reading: production
  nests the router under `/api`, and read as matched every call was
  counted as `closed` until 2026-12-21 (those counts stay so). A test of
  it mounts the router under `/api`
  (`token_calls_are_counted_by_route_where_the_api_is_mounted_under_its_prefix`).
- **What a token did** (2026-12-21, owner request: an agent makes most
  changes now) is `Event::ViaToken(Action)`, stored as
  `token_action:<action>`: the app's own closed list of actions, so the
  report sets the two side by side (`actions_side_by_side`). Counted only
  on success, by `state.count_token_action`:
  - where the route alone says what was done, by the auth layer
    (`Action::of_token_route`);
  - where the request decides, by the handler, only when the call carries
    `TokenCaller`: `update_task` (`Action::of_task_update`) and
    `declare_project_state` (`Action::of_project_state`). The app counts
    with the same two functions, so the counts mean one thing.
  - **A new token route that does something the app counts joins
    `of_token_route`** (or its handler counts), and `Action::open_to_tokens`;
    `a_token_route_is_the_action_the_app_counts_for_it` holds the three
    together. Still no token id and no path.
- `tally` drops `api:` and `token_action:` names, so a browser can't write
  one. No token id: `token_calls_are_counted_by_route_and_outcome_with_no_token_or_path`. The daily loop in `main.rs` deletes
  days older than `KEPT_DAYS` (400).

## Admin permission model

- `require_role()` returns `Ok(())` immediately when `claims.roles.contains("admin")`.
- `list_nodes` skips the `subject_id` filter for admins.
- Ownership of a non-node resource is `require_resource_owner(claims, owner_id)`
  (auth/permissions.rs): the owner, or an admin. People, captures and
  memberships are the exceptions: owner only, no admin bypass.
- Admin sub: `f1eb2590-0091-70e4-d9b3-24e4a23d24d1` (`julian@chultarsky.com`).

## AWS SDK / TLS

- AWS SDK crates (`aws-sdk-{s3,cognitoidentityprovider,sesv2}`) use
  `default-features = false` + `default-https-client` (modern rustls 0.23 + aws-lc-rs).
  Do **not** re-enable the legacy `rustls` feature — it drags in the advisory-laden
  rustls 0.21 / rustls-webpki 0.101 chain that was deliberately eliminated (see
  `.cargo/audit.toml` history and `.claude/ERRORS.md`).
- AWS SDK requires rustc ≥ 1.91.1; the pinned toolchain (`rust-toolchain.toml`) clears it.

## Cognito Hosted UI

- `SetUICustomization` uses an allowlist — unlisted CSS classes raise
  `InvalidParameterException`. Authoritative CSS: `deploy/cognito.css` + `deploy/logo.png`.
- Apply via `boto3.client('cognito-idp').set_ui_customization(...)` (or the `aws` CLI with `--region us-east-2`).
- Pool: `us-east-2_4RQfxhKqn` · Client: `eogq2sehdad3uc8nmar7aneol`.
