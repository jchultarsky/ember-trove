# E2E / Playwright Rules (auto-relevant for `e2e/`)

Suite architecture and how to run it: `e2e/README.md`. Orchestrator:
`scripts/e2e.sh` (Playwright in Docker — no local Node needed). Iterate with
`KEEP_STACK=1`. **Verify specs against the local stack before pushing** — the
CI job is too slow a feedback loop for selector work.

## Selector gotchas (all hit on day one, 2026-06-10)

- **CSS-uppercased text is not DOM text.** The Kanban zone header *displays*
  "TODAY" but the DOM text is "Today" (Tailwind `uppercase`).
  `getByText('TODAY')` finds nothing. Prefer role-based selectors:
  `getByRole('heading', { name: 'My Day' })`.
- **Material icon glyph names pollute accessible text.** An element like
  `<span><span class="material-symbols-outlined">event</span>"Due Fri…"</span>`
  has text "event Due Fri…", so anchored regexes (`/^Due /`) fail. Use
  unanchored matches: `getByText(/Due (Mon|Tue|Wed|Thu|Fri|Sat|Sun)/)`.
- **Placeholders use the Unicode ellipsis** (`…`, U+2026), not `...` — this
  codebase uses `\u{2026}` throughout. `getByPlaceholder('Task title...')`
  fails; `getByPlaceholder('Task title…')` matches.
- **Hidden duplicates cause strict-mode violations.** Triage hides the inbox
  list with CSS (`hidden`) — the task title then exists twice in the DOM.
  Scope assertions to a container (`getByTestId('triage-card')`); give new
  overlay-style surfaces a `data-testid`.
- **Gate keyboard shortcuts on app render.** A keystroke sent before the
  WASM bundle initializes (cold CI runners!) is silently lost — wait for
  `page.locator('main')` to be visible after `goto` before pressing keys
  (`gotoApp` helper in palette.spec.ts). Clicking a real element first
  (auto-waiting) achieves the same.
- **Visible ≠ focused** (2026-10-17, palette spec): `toBeVisible()` checks
  layout, not focus — before pressing a key whose handler needs focus, assert
  `await expect(input).toBeFocused()`. Better still, make the UI not need it.
- **Element refs go stale across re-renders** — a list refetch between a
  `find` and a click invalidates refs. Re-locate just before acting, or drive
  the assertion through `expect(locator)` auto-waiting.
- **Positional clicks hang on SVG canvas children** (2026-07-17, graph spec):
  `locator.click()`/`.dblclick()` on elements inside the graph `<svg>` time
  out in Playwright's actionability phase (scroll-into-view/stability) even
  though `toBeVisible()` passes. Use `locator.dispatchEvent('click' |
  'dblclick')` — it still runs the app's real handlers. Address graph nodes
  via `g[data-node-id="<uuid>"]`.
- **Graph node titles collide with toolbar button lookups** (2026-07-18):
  every graph node `<g>` is `role="button"` with the node *title* as its
  accessible name (keyboard phase 3), and `getByRole('button', { name })`
  substring-matches by default — a fixture titled "e2e fit far-a" makes
  `getByRole('button', { name: 'Fit' })` a strict-mode violation. Use
  `exact: true` for toolbar buttons on the graph page (`gotoGraph` in
  graph.spec.ts), and don't give fixtures titles that echo toolbar labels.

- **Fixture titles that contain badge words** (2026-10-23, my_day spec): a
  title like "e2e complete carried …" makes `row.getByText(/carried/)` match
  the title as well as the carry-over badge (strict-mode violation). Locate
  badges by `data-testid` (`carryover-prompt`), not by their text.

- **Fill date inputs, never type into them** (2026-10-24): set a native
  `<input type="date">` with `locator.fill('YYYY-MM-DD')`. Typing into its
  Month/Day/Year segments is fragile, and a stray digit silently changes the
  date (the #98 item 1 bug). Task due-date fields are
  `getByTestId('due-date-field')`, with `due-hint` and `due-warning` inside;
  the warning span is always rendered (an aria-live region), so assert
  `toBeEmpty()` / `toHaveText()`, not visibility.

- **Sidebar "+" buttons share names with palette commands** (2026-10-24,
  #111): each type row has a "+" named "New Project" / "New Area" /…, and so do
  the palette commands. Scope palette lookups to the dialog —
  `page.getByRole('dialog').getByRole('button', { name })` — and address the
  sidebar buttons by `data-testid="new-<type>"`.

- **A `title` is not the accessible name of a button with text** (2026-10-25,
  #123): the History toggle has `title="Collapse history"` but its name is its
  content ("history History …"), so `getByRole('button', { name:
  'Collapse history' })` waits forever. Use `button[title="…"]`, or give the
  control an `aria-label`.

- **A `<select>` is a combobox too** (2026-10-25, #126): `getByRole('combobox')`
  matches the node picker *and* every select on the form. Use the name:
  `getByRole('combobox', { name: 'Search for a node…' })` (the picker's
  `aria-label` is its placeholder). Open picker lists are absolutely
  positioned and cover the fields below them, so a click on such a field
  waits forever. Click something beside the picker instead.
- **An `<input list=…>` (a datalist) is a combobox too** (2026-10-26, #147):
  the People section's Role field has `role="combobox"`, so
  `getByRole('textbox', { name: 'Role' })` never matches. Use
  `getByRole('combobox', { name: 'Role' })`.
- **Wait for the person picker's option before Enter** (2026-10-26, #162):
  the registry loads after the picker opens, so `fill` then `Enter` can land
  on "Create “…”" and open the editor. Assert
  `getByRole('option', { selected: true })` contains the person first.
- **Node saves are `PUT /api/nodes/:id`, not PATCH** (#161). A `page.route`
  filter on `PATCH` matches nothing, and the save goes through.
- **Faking stuck and late requests** (#161 follow-up, save_state.spec.ts):
  - A route handler that never answers holds a request. `page.unroute`
    releases held routes to the network itself, so settle them first.
  - To make a request that **landed late**, call `route.fetch()` (the
    server commits it) and withhold the answer.
  - To make a call that **never settles**, answer the PUT with 401 and
    hold `**/api/auth/refresh`. That is the path that parks it.
- **The second identity in the browser** (#161 follow-up):
  `page.setExtraHTTPHeaders({ 'x-e2e-subject': 'other' })` makes the
  *page* run as `e2e-other-user` and keeps the same localStorage.
  `setExtraHTTPHeaders({})` switches back. Use it for per-user client state
  such as drafts.
- **Duplicate titles can't be made with one user** (the API returns 409). To
  test same-titled search results, intercept `/api/search` with
  `page.route` (`node_picker.spec.ts`).

- **Two test identities** (2026-10-25, #135): `request` is `e2e-test-user`.
  The `otherRequest` fixture is `e2e-other-user`, selected by the bypass-only
  `x-e2e-subject: other` header; any other header value gets 401. Share with
  `shareNode(otherRequest, id, E2E_SUBJECT)`. Use them for sharing,
  same-titled nodes across owners and permission boundaries instead of
  routing fake responses, and clean up `otherRequest`'s nodes with
  `otherRequest`.
- **Realistic data for content-dependent features** (2026-10-25, #135): use
  `seedTrove(request, stamp)` from `seed.ts`. It creates nodes whose bodies
  mention a title, titles that share a prefix, wiki links, a task and a
  note. Empty-body fixtures hid the v2.33.0 picker bug.
- **Connections rows are links in named groups** (2026-11-17, S7a):
  a group is `getByTestId('connections-<slug>')` (`used-in`, `sources`,
  `contains`, `mentioned-in`, …; `Group::slug`), a row
  `getByTestId('connection-row')` holding a `link`, not a `button`.
  The remove control is named for its row, "Remove the link to
  <title>", and is absent for a reader who may not remove the link, so
  assert `toHaveCount(0)`, never "disabled". A node's home is
  `getByTestId('node-home')`; there is no `connections-home` group
  beside it.
- **Blockers** (2026-11-17, S7b): the page's chip is
  `getByTestId('node-blocked')`, a card's `project-blocked`, a task
  row's `task-blocked`; a card's blocked-task count is `count-blocked`.
  The chain is `connections-chain` with `chain-row`s (a task's:
  `chain-list`). A node's state is set with
  `PUT /api/nodes/{id}/project-state {state}`. To prove a read is not
  made, count it with a `page.route(...)` that falls back
  (`countChainReads` in blockers.spec.ts), and wait for `networkidle`
  before asserting zero.
- **A project in Focus has two cards on the dashboard** (2026-11-11,
  #282): one in the Focus section and one in its Area group, so
  `getByTestId('project-card').filter({ hasText: title })` is a
  strict-mode violation. Scope it: `getByTestId('focus-section')` or
  `getByTestId('project-groups')`. Focus belongs to the identity, not to a
  node, so deleting a spec's nodes is not enough on a retry: empty both
  identities' Focus before and after each test (`wipeFocus` in
  focus.spec.ts).
- **My Day's zones have test ids** (2026-11-13, S5a): `zone-today`
  and `overdue-section` (which holds `zone-overdue`), both inside the
  Agenda since 2026-12-22 and there only when they hold a task, and
  `zone-backlog`. A
  task row is `[data-task-id="<uuid>"]` in every list; its state badge is
  `task-state`, its completion day `task-completed`. The pickers in the
  task editor are `priority-picker` and `state-picker`, radio groups:
  `getByRole('radio', { name: 'Waiting' })`. Tasks of a parked or closed
  project are in `set-aside-section`, a fold closed on every load:
  press `set-aside-toggle` (`aria-expanded`) after each `goto`/`reload`
  before looking for a row there (#478).
- **My Day's header has two counts**: `accomplished-today` (every task
  finished today, absent at none; other specs' tasks count too, so assert
  the change, not the number) and "X / Y done" (the tasks marked for today).
- **A clipped control doesn't scroll the page** (2026-11-13): the state
  picker's last label was cut off inside its own `overflow-hidden` box at
  375px, and the phone-width gate (page scroll width) stayed green. To
  hold a control to its box, compare its own `scrollWidth` and
  `clientWidth`.
- **A project's card may be in one of two places on the dashboard by its
  state** (2026-11-13, S6a): active ones in `project-groups`, parked ones
  in `parked-group`, which is closed until `parked-toggle` is pressed.
  Scope a card lookup to one of them, and open the group before looking
  in it. A card carries `data-project-state`. The state chip on the
  Project page is `project-state-chip` (`data-state`), its choices
  `project-state-option-<state>`. Active has no words on the chip or a
  badge: assert the attribute or the accessible name, not text.
- **Don't keep a stack's database across an edit to a migration file**
  (2026-11-13): `KEEP_STACK=1` keeps the volume, and the API then refuses
  to start ("migration N was previously applied but has been modified").
  Tear the stack down (`docker compose -p <project> down -v`) first.
- **A task fixture needs a Project** (2026-11-16, S5c). `POST /api/tasks`
  without a `node_id` is a 422 and `GET /api/tasks/inbox` is gone. Use
  `createProject`, `addTask` and `tasksOf` from `fixtures.ts`; delete the
  Project to clean up (its tasks go with it) and wipe by title prefix with
  `deleteNodesByPrefix` before and after. `createNode` still defaults to
  an Article, which holds no task. A Project's title shows in each task
  row's chip, so keep words a test looks for in a row out of it.
- **No API call makes data that breaks the model any more** (2026-11-16):
  a task with no Project was the last. To test a Data health card and its
  fixes, serve the report to the page over real rows
  (`serveTasksOutsideAProject` in data_health.spec.ts builds it from a
  real Project's tasks on every load), so the fixes still hit the real
  API.
- **The task editor has a second combobox** (2026-11-16, S5d): the
  dependency picker. Address it by name,
  `getByRole('combobox', { name: 'Wait for a task…' })`, and wait for
  `getByRole('option', { selected: true })` before Enter: with nothing
  typed no option is highlighted, on purpose. A dependency applies at
  once, so a test that adds one and presses Cancel still has it.
  `task_dependencies.spec.ts` wipes both identities' Projects by title
  prefix before and after each test.
- **The header search's list** (#420, search.spec.ts) is
  `search-bar-dropdown`, with `aria-busy="true"` while it shows an older
  query's answer; `search-bar-empty` ("No results for “…”") and
  `search-bar-failed` sit inside it. A person row is `search-bar-person`.
- **Service workers can't be exercised here** (2026-10-25, #129). The e2e
  origin (`http://host.docker.internal`) isn't a secure context. Mapping
  `localhost` to it (`--host-resolver-rules`) gives a secure context, but
  Playwright-in-Docker then aborts the worker's install fetches, for the
  v2.34.0 worker too. `--unsafely-treat-insecure-origin-as-secure` has no
  effect in headless Chromium. Test `sw.js` with `node --test
  ui/public/sw.test.mjs` instead (fakes for `self`/`caches`/`fetch`).

- **The project state chip ignores input while it saves** (2026-11-14):
  it is `aria-disabled="true"` until the PUT answers, and a click or key
  then is dropped. A step that opens the chip right after a choice waits
  for `aria-disabled="false"` first (`saved()` in project_state.spec.ts).
  The optimistic `data-state` flips before the save lands, so it is not
  the thing to wait for.

- **The cascade's confirmation** (2026-11-14, #326) is
  `getByRole('alertdialog', { name: 'Confirm closing a project' })`, with
  `cascade-heading`, `cascade-projects`, `cascade-tasks`,
  `cascade-skipped`, `cascade-back` and `cascade-confirm` inside. Closing
  a project that has an open task or sub-project opens it; a fixture that
  must just be closed uses the API with the plan's token (`closeByApi` in
  cascade_ui.spec.ts). The buttons that open it (the chip, "Close them…",
  Data health's state fixes) are `aria-disabled` while busy, never
  `disabled`: `toBeEnabled()` says nothing about them. In-app Back and
  Forward need in-app navigation first: a `goto` reloads the app.

- **The History section** (2026-11-14, #329) is `node-history` (it was
  `node-notes`), open by default. Its list is `history-list`; a note is
  `history-note` with `data-note-id`, a change is `history-change` with
  `data-action="status_changed"` and the like, so order is read from the
  list's children (`order()` in history.spec.ts). A change that holds
  more has `history-change-toggle` and opens `history-change-details`.
  The "edited" mark is `note-edited`. Status, state, cascade and Brief
  lines are **not** in `node-activity` any more: that is the audit trail.
  Body versions are `node-versions`, titled "Versions".
- **Deleted notes** (note_trash.spec.ts): the page is `note-trash`, a row
  `trashed-note` with `data-note-id`, its button "Restore"; the Notes
  page's way in is the link "Deleted notes". Deleting a note adds a
  `history-change` with `data-action="note_deleted"`, and an Undo one with
  `note_restored`: a test that counts changes after a delete counts them.
  Other specs' deleted notes are on the page: scope by note id.
- **A note's date** (history.spec.ts): the boxes are `note-date`, holding
  `note-date-day` and `note-date-time`; set them with `fill`
  (`localISO(-n)`, `HH:MM`), never by typing. A new note's form shows them
  after "Set an earlier date" ("Use now" takes them away); a note's editor
  has them open, with "Use the date it was added" while they say another
  moment. A dated note has `note-added`: absent otherwise
  (`toHaveCount(0)`). Read the order from the ids under `expect.poll`.
- **Links not shown** (#349, hidden_links.spec.ts): the header marker is
  `node-links-not-shown`, the line in Connections `links-not-shown`, its
  confirmation `getByRole('group', { name: 'Confirm remove' })`. To see
  a page as the second identity, set the header and then `goto`: the
  page learns who it is on load. Reset the header in `afterEach` too, or
  the next test's page runs as the wrong person.
- **People and the email rule** (S8a, people.spec.ts): the refusal is
  `email-taken` (it was `duplicate-warning`); a marked row is the email
  textbox with `aria-invalid="true"`. With more than one address,
  `getByRole('textbox', { name: 'email', exact: true })` matches every
  row: scope it with `getByTestId('email-row').nth(i)`. Two people can't
  be given one address through the API any more; a spec that needs a
  pair has no way to make one (the Postgres tests use the restore's
  setting).
- **Mentions** (S9, mentions.spec.ts):
  - The list is `mention-picker`, its rows `getByRole('option')`. Type
    with `pressSequentially` (a `fill` puts the cursor nowhere useful
    and fires one input). The person's name holds the stamp, so type
    `@Ada <stamp>` minus a few characters to get exactly one option.
  - On the page: `a.mention` (the reader's own person),
    `span.mention` (someone else's, name only), `.mention-unresolved`.
    Other test ids: `mentioned-in`, `mentioned-in-row`.
  - What a reader is told is `GET /api/nodes/{id}` → `mentions`; assert
    it with `toEqual` on the whole list, so an extra field fails.
  - A row is made only by a save that **adds** the token, made by the
    person's owner: to set up a real mention through the API, create
    the node with the token in its body, or save the body as that
    identity with the token new in that save. Saving a body that had
    the token already makes nothing.
  - Where the cursor is after a key (2026-11-19): an undo of a pick
    leaves what it put back **selected**, so the cursor is at the `@`,
    not after the name, and the list does not reopen. `Home` in a
    textarea goes to the start of the line as laid out; on a long
    wrapped line that is not the start of the line. Test cursor keys
    on a short line of its own.
  - To fake the registry: `page.route((url) => url.pathname ===
    '/api/people', …)`. Hold the answer to make it arrive late, fulfil
    with 500 for the alert. `unroute` before the next step.
  - A list that opened because the cursor moved (a click, End) has
    nobody ready, and neither has one that follows a paste (its `input`
    event is not typing). Playwright's `fill` and `pressSequentially`
    both arrive as `insertText`, which is typing. To fake a paste,
    `setRangeText` and dispatch `new InputEvent('input', { inputType:
    'insertFromPaste', bubbles: true })`.
  - A text whose raw HTML would swallow a mention is shown with that
    HTML as text. To read attributes under the rendered text, walk
    them in `evaluate` (`attributesWith` in mentions.spec.ts); don't
    match on `innerHTML`, where the writer's HTML is now words.
  - A mention's class attribute is `mention m-<random>`: locate one
    with `.mention` / `a.mention`. `[class="mention"]` is exactly a
    copy a writer typed, and `[class^="mention m-"]` exactly one the
    page wrote: use those two only to tell them apart.
- **Task-title mentions** (#426, task_mentions.spec.ts): the new-task
  box is `getByRole('textbox', { name: 'Task title' })` in
  `new-task-form`; the editor's is `getByPlaceholder('Task title…')` in
  `task-editor`. In a row, the owner's name is `a.mention`, someone
  else's `span.mention`, nobody's `.mention-unresolved` (`@label`).
  Names come with `GET /api/nodes/{id}/tasks` as each row's `mentions`.
- **Brief mentions** (#426, brief_mentions.spec.ts): the fields are
  `getByLabel('Headline' | 'Pitch' | 'Points')` in `brief-editor`; names
  show in `brief-headline`, `brief-pitch` and `brief-points` as in a
  task row (`a.mention`, `span.mention`, `.mention-unresolved`). Names
  come with `GET /api/nodes/{id}/brief` as `mentions` (absent when
  none). A "Mentioned in" row says `Brief`.
- **Capture and template mentions** (#426,
  capture_template_mentions.spec.ts): a capture's names are in
  `capture-body`; a template card is `template-card`, its preview
  `template-preview`, its edit button `button[title="Edit"]`, its body
  `#template-body-markdown`. Names come with `GET /api/captures` and
  `/api/templates` as `mentions`.
- **People at a collision** (S8b, people_collision.spec.ts):
  - Test ids: `carry-over`, `carry-review`, `carried-mark`,
    `carry-kept-edit`; on a node `add-here`, `already-here`,
    `add-here-failed`.
  - The notice's buttons hold the person's name ("Add what I typed to
    them: {name}", "Add {name} here"), so the name button itself needs
    `exact: true`.
  - After a refusal the keyboard is on the marked row, or on the notice
    in a short window: assert
    `input[aria-invalid="true"]:focus, [role="alert"]:focus`, not the
    row alone.
  - Every person there has `MARK` in the name and `wipePeople` removes
    them all, so a crashed attempt leaves nothing for its retry.
  - To make a draft fail to store, replace `Storage.prototype.setItem`
    in `page.evaluate` with a function that throws.
- **Decisions** (#467, decisions.spec.ts): the zone is
  `zone-decisions`, the badge `task-decision`, the editor's switch
  `decision-switch` (a checkbox). The Agenda's task rows are
  ordinary `[data-task-id]` rows inside `agenda`. The review's sweep is
  `review-undated`, its rows `review-undated-task` with
  `data-undated-task`, the date box `undated-day`; the buttons are named
  "Date …", "Mark … as a decision", "Keep … undated for four weeks". The
  new-task form's chip is `due-suggestion`. Fixtures hold `e2e dc`.
- **Timestamps in Postgres tests** (2026-11-14): `Utc::now()` has
  nanoseconds on Linux and the database keeps microseconds, so an
  equality against a value read back passes on macOS and fails in CI.
  Truncate first (`db_grain` in pg_tests), and take "the same instant"
  from one clock read, not two.

- **A card's next milestone** (S12b, plan.spec.ts): `card-milestone`
  inside a `project-card`, holding `card-milestone-title` and
  `card-milestone-when`; absent when there is none (`toHaveCount(0)`).
  The API gives one only with `?today=YYYY-MM-DD`.
  The page's reads of `/api/focus` and `/api/dashboard/projects` carry
  that query, so a `page.route` glob without it matches nothing: match
  on `url.pathname`.
- **Recent** (#422, recent.spec.ts): the sidebar's list is
  `getByTestId('recent-section')`, its rows buttons named by the title.
  `GET /api/recent` is the list to assert on. Creating a node records it
  for its maker, so a spec's fixtures fill the identity's list: assert on
  the order of ids, not the whole list. To exercise the old browser list,
  set `ember_trove_last_subject` to `E2E_SUBJECT` beside
  `ember_trove_recent`, then reload: an unknown subject clears it first.
- **Every node a spec creates is now a sidebar button** (#422): Recent
  holds what the identity created through the API too, as a button
  named by the title. A fixture titled "e2e exit revert …" made
  `getByRole('button', { name: 'Revert' })` a strict-mode violation.
  Give page controls `exact: true`, or scope them to `main`.
- **Parking asks first** (#443, park_handover.spec.ts): choosing Parked
  on the chip, or a card's Park button, opens
  `getByRole('dialog', { name: 'Park this project' })`. A spec that only
  wants the state presses `getByTestId('park-without-note')`; "Park" is
  `getByRole('button', { name: 'Park', exact: true })`. The quiet review
  is `quiet-review` (`quiet-notice`, `quiet-toggle`, `quiet-list`,
  `quiet-row`, `quiet-park-all`). Nothing can make a project quiet
  through the API, so the spec serves `/api/dashboard/quiet` over real
  projects (`serveQuiet`) and lets Park and Keep reach the real API.
- **The Project Plan** (S12, plan.spec.ts): a Project's page has
  `node-plan` and no `node-events` (an Area the reverse). Rows are
  `plan-row` with `data-kind` (`milestone`, `event`, `task`); an event
  row holds the usual `event-row`, a task `plan-task` with
  `data-plan-task="<id>"` (never `data-task-id`: that is the Tasks
  section's row). Others: `plan-list`, `plan-month`,
  `plan-overdue-heading`, `plan-day`, `milestone-due-by`,
  `plan-undated`, `plan-empty`, `plan-tasks-failed`,
  `earlier-events-note`. The add button is "Add an event or a
  milestone"; the switch is `getByRole('checkbox', { name:
  'Milestone' })`. Read the order with `listed()` there, under
  `expect.poll`. Fixture days are relative to today and may fall in two
  months: don't count `plan-month`. To release a `page.route` made with
  a function, keep the function and pass the same one to `unroute`.
- **The mixed graph** (S13, graph.spec.ts): a vertex is
  `g[data-vertex-kind="person|company|task"][data-vertex-id="<id>"]`,
  a link `g[data-link-kind="member|works_at|task_of"]` with its words in
  a `<title>`. Tasks are hidden until the legend's "Tasks" button is
  pressed. Drag one with in-page touch events, as for nodes, and read
  `vertex_positions` from `GET /api/graph`. Fixtures hold `e2e gx`.
- **The Agenda** (agenda.spec.ts; My Day's main list since 2026-12-22):
  `agenda`, holding `overdue-section` (`zone-overdue`) and `agenda-day`s
  (`data-date`, an `h3` of its words) with `agenda-event` rows
  (`agenda-time`, `agenda-label`, `agenda-node`, `agenda-prep`) and task
  rows, which are ordinary `[data-task-id]` rows: Today's are in
  `zone-today`, a later day's in `agenda-tasks`. There is no separate
  Today zone and no fold on Overdue. A row's tick is
  `button[title="Toggle done"]` (not a checkbox role); a carried one has
  `carryover-prompt`. `zone-today` and `overdue-section` exist only when
  they hold a task: wait on a row, or on `zone-backlog`, which is always
  there. Other specs' tasks and events can be on it: filter by the
  spec's stamp, and fake `/api/events` (`isEvents`) and `/api/tasks/all`
  to test the empty line (`agenda-empty`). The window's last day is three
  working days on (`lastOffset`).
- **The prep sheet** (#449, prep_sheet.spec.ts): `prep-sheet`, with
  `prep-brief`, `prep-moves` (`prep-we-owe`, `prep-they-owe`; a row is
  `prep-task` with `data-prep-task`, its age `prep-changed`),
  `prep-next` (`prep-event`), `prep-people` (`prep-person`,
  `prep-person-companies`) and `prep-changes` (`prep-since`,
  `prep-change-list`, `prep-change` with `data-kind`). The header's
  button is `open-prep-sheet`. Check print with
  `page.emulateMedia({ media: 'print' })`. Everything the spec makes has
  `e2e prep` in it.
- **The Calendar** (S11b, calendar.spec.ts): a day is
  `[data-date="YYYY-MM-DD"]`; its chips are `calendar-birthday`,
  `calendar-event` (links) and `calendar-task` (a button). A chip's
  inner text starts with its icon's name ("cake", "event"): strip it,
  or match unanchored. The composer is `calendar-composer`, **beside
  the grid, not inside the cell**: its title is
  `getByRole('textbox', { name: 'Title' })`, its choice
  `getByRole('radio', { name: 'Task' | 'Event' | 'Capture' })`
  (`compose-kind`), its time `composer-time`, its pickers the
  comboboxes "Project…" and "A Project or an Area (optional)…". To
  click a day and not a chip in it, click near its corner
  (`{ position: { x: 4, y: 4 } }`). Everything the spec makes has
  `e2e cal` in it, and `wipe` removes events, people, captures and
  nodes by that mark.
- **Birthdays** (S11b, birthdays.spec.ts): the editor's group is
  `birthday-field`, holding a `<select>`
  (`getByRole('combobox', { name: 'Birthday month' })`; its blank choice
  is labelled "Month") and two textboxes, "Birthday day" and one named
  /Birthday year/. The card's line is `person-birthday`. Every person
  there has `e2e bd` in the name and `wipe` removes them for both
  identities.
- **Companies** (S10a, companies.spec.ts): the editor is
  `getByRole('dialog', { name: /New company|Edit company/ })`. Test ids:
  `company-row` (holds a `link`, and `data-new` on the one just made),
  `company-card`, `company-website`, `company-key-links`,
  `company-body`, `same-domain` (the page), `same-domain-warning` (the
  editor; always rendered, so assert `toBeEmpty()` / `toContainText`),
  `no-company-matches`, `company-missing`. Every fixture's name holds
  `e2e co` and `wipeCompanies` removes those for both identities before
  and after each test: `GET /api/companies` takes no search text. The
  list's filter is `getByRole('searchbox', { name: 'Filter companies' })`.
- **People linked to Companies** (S10b, company_links.spec.ts): test
  ids `person-companies`, `person-company-row`, `link-title`,
  `no-person-companies`, `link-company-form`, `company-people`,
  `company-person-row`, `line-suggestions`, `line-suggestion`. The
  form's company chooser is a `<select>`:
  `getByRole('combobox', { name: 'Company' })` and
  `selectOption({ label })`. A suggestion's create button is named
  "Create the company … and link N people" (its text is "Create
  company"); a match's is "Link to <name>". Every fixture's name **and
  line** holds `e2e lk`: a company made from a line is named as the
  line, and a deleted company gives its name back to its people, so
  `wipe` deletes people, then companies, then people again. Other
  specs' people carry lines too: scope a suggestion with
  `filter({ hasText: stamp })`.
- **The bell** (#433, notifications.spec.ts): `notification-bell` (in
  the sidebar's header, in both states; `notification-bell-mobile` is in
  the DOM too, so scope the count to one),
  `notification-count`, `notification-panel` (a `dialog`), rows
  `notification` with `data-tier` (`act`/`info`) and `data-read`, and
  `no-notifications`. Other specs leave Data health findings and events
  behind, so never assert the count's number or the list's length: scope
  to a row with `filter({ hasText: stamp })`. Days come from `localISO`,
  the browser's own. A row's dismiss button is "Dismiss <title>".
  `openBell` checks the panel is whole (`expectWhole`, #435).
- **A clipped element is still "visible", and a click still lands**
  (2026-12-08, #435): `toBeVisible()` ignores an ancestor's overflow clip,
  and Playwright's click scrolls a scroll container sideways to reach a
  clipped control. So a popup cut to a sliver by the sidebar passed every
  test. To hold a popup to being usable, ask
  `document.elementFromPoint` at its corners before anything is clicked
  (`expectWhole` in notifications.spec.ts).
- **Account numbers** (S10c, company_accounts.spec.ts): test ids
  `company-accounts`, `company-account-row`, `account-label`,
  `account-number`, `add-account-form`, `edit-account-form`,
  `no-company-accounts`, `accounts-unavailable`, `account-unreadable`.
  A row's buttons are named for its label ("Show Customer no.", "Hide
  …", "Copy …", "Edit …", "Remove …"); the removal's confirmation is
  `getByRole('group', { name: 'Confirm remove' })`. A hidden number is
  dots: assert `body` does not contain the number, not that the cell is
  empty. `scripts/e2e.sh` sets a throwaway `DATA_KEY`, so the feature
  is on in the suite; "no key" and "another key" are covered by the
  route tests, not here (one stack, one key). Fixtures hold `e2e ac`.
- **Events** (S11a, events.spec.ts): the page is `events-page`, with
  `events-upcoming` and `events-earlier`; a node's section is
  `node-events`. A row is `event-row` (`data-event-id`), holding
  `event-when`, `event-title`, `event-label`, `event-text`,
  `event-node`, `event-private`. The form is `event-form`; set its day
  and time with `getByTestId('event-day').fill('YYYY-MM-DD')` and
  `getByTestId('event-time').fill('HH:MM')`, never by typing. An
  occurred event in History is `history-event` (an `event-row` inside).
  Other ids: `no-events`, `no-upcoming-events`, `earlier-events-note`.
  A row's buttons are named for it ("Edit <title>", "Delete <title>")
  and are absent for a reader who may not change it: assert
  `toHaveCount(0)`. Use `localISO(n)` for days, so "past" is the
  browser's own. Every fixture's title holds `e2e ev`; `wipe` deletes
  the spec's nodes first (their events go with them), then events, then
  people, then captures, for both identities. People on a row:
  `event-people`, `event-person` (a chip holding a `link`),
  `event-people-private`; the chooser is
  `getByTestId('event-person-choice')` with `selectOption({ label })`,
  opened by "Add a person to <title>"; a chip's remove button is
  "Take <name> off <title>".
- **The person editor across a slow read or answer** (2026-11-28,
  person_editor.spec.ts): hold the page's re-read of a person with a
  `page.route` on the exact pathname `/api/people/{id}` (GET only,
  `fallback()` for the rest), installed **after** the merge plan is on
  screen: the plan reads the person too. Sidebar entries are buttons
  ("group People"), not links: `getByRole('button', { name: /People$/ })`.
  The Undo toast can sit under a dialog's backdrop: `dispatchEvent('click')`.
  Drafts on the device are counted from `localStorage` keys.
- **The merge dialog is an `alertdialog`** named "Merge two people"
  (2026-11-20, S8c), not a `dialog`: `getByRole('dialog')` finds the
  person editor and not it. Two people who share an address can't be
  made through the API (it refuses the second), so the Data health card
  for them is served with `page.route` over real people
  (`people_merge.spec.ts`), and its fix runs against the real API.

- **API tokens** (api_tokens.spec.ts): a bearer value with the token
  prefix is checked before the e2e bypass, so
  `request.get(url, { headers: { Authorization: `Bearer ${secret}` } })`
  runs as the token. Test ids: `tokens-page`, `active-tokens`, `old-tokens` (the two groups),
  `new-token` (opens the form), `token-create`,
  `token-reveal`, `token-secret`, `token-row`, `token-status`,
  `token-prefix`, `token-expiry`, `token-last-used`, `token-danger`.
  Done is `aria-disabled`: click it with `{ force: true }` to prove it
  does nothing. Wipe both before and after (`wipeTokens`): at most 10
  are active. A note's token mark is `note-via-token` (History and the
  Notes page); a `notes:write` token is made with
  `makeToken(page, name, { notesWrite: true })`, a `nodes:write` one
  with `{ nodesWrite: true }`. Stage 3's marks: `version-via-token`
  (Versions, after the section is opened) and `brief-via-token` (the
  Brief's age line); a History change line ends "via an API token".
  `GET /api/nodes/{id}` is flattened: its version is `.updated_at`.
  Renew is a row's "Renew" button, then
  `getByRole('group', { name: 'Confirm renew' })`; the new secret is in
  the same `token-reveal`. The old row then has two matches by name
  (revoked and active): filter by `token-status`. While a row asks to
  renew it shows its scope checkboxes (`renew-scopes`, #481); the create
  form's are `token-scopes`. Ticking `nodes:write` ticks
  `projects:close` too: `makeToken` unticks it unless `also` names it.
  A `tasks:write` token is `{ tasksWrite: true }`, a `tasks:delete` one
  `{ also: ['tasks:delete'] }`; the create scopes
  are `{ also: ['nodes:create', …] }` (anchored names).
  A `notes:edit` token is `{ also: ['notes:edit'] }`: its PATCH needs
  the note's `updated_at` from `GET /api/nodes/{id}/notes`, read with a
  `nodes:read` token or the session (#520). A `notes:delete` token is
  `{ also: ['notes:delete'] }`; its DELETE takes the version as `params`.
  A `people:read` token is `{ peopleRead: true }`; its people are named
  `e2e tok person …` and `wipePeople` removes them before and after.

- **Usage** (admin_usage.spec.ts): the tables are `usage-pages`,
  `usage-actions`, `usage-api` (token calls, #470) and `usage-paths`; a
  row is `usage-row` with `data-name`. An action's row
  (`data-name="action:<name>"`) holds `in-app` and `with-token` cells.
  The report over time: `usage-weeks` (a week is `usage-week` with
  `data-week="YYYY-MM-DD"`, its Monday; `focus()` it, then read
  `usage-weeks-readout`), `usage-rhythm` (`usage-rhythm-row` with
  `data-row` holds the name and "N of M days"; `usage-rhythm-cells`, also
  with `data-row`, the day cells with `data-used`) and `usage-features` (`feature-row`
  with `data-feature` and `data-quiet`, `feature-quiet`). The stubbed
  report carries its own `today`, so no test there depends on the clock. Token calls are written once a
  minute by the API, so the page test serves the report; the counting
  itself is the route test's.
- **Vault references** (#417, vault.spec.ts): a genuine chip is
  `span[class^="vault-ref m-"]` (its text "Zoho Vault: name"); the insert
  form is `getByRole('dialog', { name: 'Insert a vault reference' })`
  with the combobox "Vault" and the textbox "Secret's name". The suite's
  origin is no secure context, so there is no clipboard: assert the
  popup (`page.waitForEvent('popup')`, the vault's address served by
  `context.route`) and the toast, not what was copied. Data health's
  cards are `data-health-vault_reference_convertible` /
  `…_malformed`, the found text `vault-found`. Fixtures hold `e2e vt`.
  The Vaults page is `vaults-page`; rows `vault-row` (`data-vault-slug`)
  with `vault-name`, `vault-slug`, `vault-url`; the form `vault-form`
  (textboxes "Name", "Web address (optional)"). Vaults belong to the
  identity: wipe them through `/api/vaults` before and after.

- **Versions** (versions.spec.ts): the section is `node-versions`, a row
  `version-row` with `data-version-id`, its text `version-text` after "Show
  the text saved …". The confirmations are
  `getByRole('group', { name: 'Confirm delete' })` and `'Confirm delete
  all'` (`exact: true`: one name holds the other). A node's first save by
  `PUT` makes its first version; creating it makes none.
- **The debrief** (#457, debrief.spec.ts): the dialog is
  `getByRole('dialog', { name: 'Debrief' })`; the opener is named
  "Debrief <title>" (`debrief-open`; `agenda-debrief`, `prep-debrief`).
  Inside: textboxes "What was said", "What we owe", "What they owe",
  "Where it stands"; the chooser is `combobox` "Who owes it" with an
  `optgroup` "On this call"; `debrief-brief-toggle`, `debrief-save`,
  `debrief-error`, `debrief-restored`. A call is only offered once it
  has taken place: make it on `localISO(-1)`. Fixtures hold `e2e db`.
- **The weekly review** (#460, review.spec.ts): the page is
  `review-page`, its sections `review-they-owe` (`review-party`,
  `review-they-owe-rest`), `review-overdue`, `review-ahead`
  (`review-day` with `data-date`, `review-event` with
  `data-milestone`, `review-prep`) and `review-quiet`; a task row is
  `review-task` with `data-task-id`. Other specs' tasks show here too
  (one test user): scope by the stamp or the task id, never count a
  section. Fixtures hold `e2e rv`. Calls not debriefed:
  `review-calls`, a row `review-call` with `data-event-id`, its buttons
  "Debrief <title>" (`review-debrief`) and "No debrief needed for
  <title>"; make a call on `localISO(-n)` so it has taken place.
  The review day is `getByTestId('review-day')` (a `<select>`, values 1
  to 7) and "Reviewed" `review-done`. "Reviewed" lasts the week in the
  shared database, so a retry may find nothing offered; set the day
  back to 5 in `afterEach`.

## Writing new specs

- One spec file per surface; keep the suite **sequential** (`workers: 1`) —
  tests share one backend DB.
- Unique titles via `Date.now()`; clean up created data (API `request`
  fixture is authenticated by the bypass — `finally { request.delete(...) }`).
- **Specs must be retry-safe, not just self-cleaning** (2026-07-18): the
  shared DB persists across Playwright retries, so a mid-test failure leaves
  its fixtures behind and poisons attempt 2 (duplicate rows → strict-mode
  violations; empty states never appear). A `finally` alone doesn't cover a
  crash before it runs on the *first* attempt's leftovers — wipe the spec's
  data via the API **before AND after** each attempt (`wipePresets` in
  search.spec.ts; found via develop run 29662335087, green on PR CI, red only
  on the retry).
- **Import `test`/`expect` from `./fixtures`, never `@playwright/test`**
  (2026-10-24). Its auto fixture fails any test on a `pageerror` — a WASM
  panic poisons event dispatch silently otherwise (the v2.21.1 lesson; see
  `.claude/ERRORS.md`). Shared helpers (`createNode`, `localISO`) live there
  too; add new cross-spec helpers there instead of copying them.
- **The fixtures also fail any test on a CSP violation** (2026-10-24,
  `cspViolations`; the stack's CSP has no `'unsafe-eval'`). To probe the
  guard, use a string `setTimeout` inside `page.evaluate`. A bare `eval()`
  there, or in a `<script>` it injects, runs with DevTools privileges and
  is NOT blocked, so it proves nothing.
- **Don't `goto` again before the app has rendered** (2026-10-24): it aborts
  the WASM bundle download, which the guard reports as `TypeError: Failed to
  fetch` (empty stack; the trace shows the `_bg.wasm` request `ERR_ABORTED`).
  After a setup `goto`, `await expect(page.locator('main')).toBeVisible()`.
- Single-key shortcuts need neutral focus first (`page.locator('main').click()`)
  — the global handler ignores keys from inputs/buttons.
- Use `ControlOrMeta+Enter` for submit chords (portable across macOS/Linux).

## Stack invariants

- **Don't rebuild a stack someone else is using** (2026-11-11). Before
  `./scripts/e2e.sh`, look at `docker ps`: an `ember-e2e-*` stack that is
  up may be another session's (its `com.docker.compose.project.working_dir`
  label says which checkout started it), and `up --build` would swap the
  app under its run. Run beside it:
  `E2E_PROJECT=ember-e2e-<name> E2E_PORT=18003 ./scripts/e2e.sh`. Only the
  UI gets a host port then. CI runs the defaults.

- The api image must be built with `--features e2e-bypass` AND armed with
  `E2E_AUTH_BYPASS=1`; `scripts/e2e.sh` refuses to run if `/api/auth/me`
  doesn't answer without a session. Release images never carry the feature.
- The same `e2e-bypass` + `E2E_AUTH_BYPASS=1` gate relaxes the API rate
  limiter (`rate_limit_budget` in `api/src/routes/mod.rs`; it covers reads
  as well as writes, #258). Without it the suite
  (one client IP, API-created fixtures) trips HTTP 429 on fast runners —
  symptom: random fixture `resp.ok()` failures / missing toasts (2026-10-16).
- Compose overlay caveats (already encoded in `deploy/docker-compose.e2e.yml`):
  `${VAR:?}` interpolation happens before override merging (the script exports
  COOKIE_KEY), and clearing an inherited list needs `!reset`.
- Bump the `@playwright/test` version and the Docker image tag in
  `scripts/e2e.sh` **together**.

- **Favorites** (#473, favorites.spec.ts): a row is `favorite-row`
  (`data-favorite-id`), its title button `[data-favorite-open]`, its
  controls named "Move to top: <label>", "Move up: …", "Move down: …",
  "Move to bottom: …" (`data-move`). They show only on hover or focus:
  `hover()` the row first. The groups are closed by default: open "Web
  Links" (`aria-expanded`). Other specs' favorites share the list, so
  read only this spec's (`e2e fv `) and wipe them before and after.
- **Waiting on** (#455, waiting.spec.ts): a row's line is
  `task-waiting`; the editor's section `task-waiting-section`, its
  chooser `getByRole('combobox', { name: 'Waiting on' })` (use
  `selectOption({ label })`), its day `waiting-since` (fill), its age
  `waiting-age`. Fixtures hold `e2e wt `; `wipe` removes nodes, people
  and companies for both identities.
