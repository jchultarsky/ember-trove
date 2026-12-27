# Leptos / UI Rules (auto-relevant for `ui/`)

Leptos 0.8 CSR/WASM + Tailwind v4 + `leptos_router` 0.8. Canonical code in
`.claude/patterns/`. Build/lint UI with the wasm target:

```
cargo check  -p ui --target wasm32-unknown-unknown
cargo clippy -p ui --target wasm32-unknown-unknown -- -D warnings
```

## Navigation (`leptos_router` 0.8)

- Browser back/forward works natively.
- **`NavigateFn` is `Clone`, not `Copy`.** In reactive contexts wrap it in
  `StoredValue` and call via `get_value()`:
  ```rust
  let navigate = StoredValue::new(use_navigate());          // ui/src/components/tasks_view.rs
  navigate.get_value()("/path", Default::default());
  ```
  Or clone it before each inner `move ||` closure. See `.claude/patterns/navigate-reactive.rs`.
- Route paths require the `path!()` macro:
  ```rust
  use leptos_router::path;
  <Route path=path!("/tasks/captures") view=|| view!{ <TasksView active=TasksTab::Captures/> } />
  ```
- **The sidebar's "My Day" is the `/tasks/*` area** (tabs Today, Captures,
  Calendar; owner decision, 2026-12-27). It was "Tasks", with a first tab
  "My Day"; the addresses kept their words. "Tasks" on screen means tasks
  themselves (a Project's section), never that entry.
- **URL map:** `/tasks/my-day` · `/tasks/captures` · `/tasks/calendar` · `/dashboard` ·
  `/graph` · `/search` · `/notes` · `/notes/trash` · `/people` · `/people/:id` · `/companies` · `/companies/:id` · `/events` · `/review` · `/nodes` · `/nodes/new` · `/nodes/:id` ·
  `/nodes/:id/edit` · `/tags` · `/templates` · `/data-health` · `/webhooks` · `/admin/users` · `/admin/permissions` ·
  `/admin/backup` · `/admin/performance`. Legacy `/my-day`, `/inbox`, `/calendar` redirect to `/tasks/...`
  (bookmarks/PWA shortcuts predating v2.3.0). The Inbox became Captures (S4c,
  #240): `/tasks/inbox` and `/inbox` go to `/tasks/captures` through
  `GoTo keep_query=true`, because installed service workers still land a
  share on `/tasks/inbox?captured=1`. `/admin` goes to `/admin/users`
  and unknown URLs to My Day, both through `GoTo` (layout.rs): **never put a
  `<Redirect>` in the `<Routes>` fallback** — it panics (#246, ERRORS.md).

## Reactivity gotchas

- **`window_event_listener` handles MUST be removed in `on_cleanup`** — Drop
  does not detach; a leaked listener panics on disposed signals and poisons
  all event dispatch (see ERRORS.md, 2026-06-10).
- **Overlay close keys must not depend on focus.** An exclusive overlay's Escape
  is resolved by the window dispatcher (`common::keyboard::escape_target`); an
  in-panel handler may also handle it but must `stop_propagation()`. Autofocus by
  tracking the `NodeRef` in an `Effect`, not `requestAnimationFrame` (ERRORS.md,
  2026-10-17 palette flake).
- **Page-level data boundaries are `<Transition>`, not `<Suspense>`.** A Suspense
  falls back whenever any resource inside it reloads, which unmounts the page
  and resets scroll (#123, ERRORS.md). Keep `<Suspense>` for small leaf
  sections. Any component that handles Escape itself (editors, pickers) must
  `stop_propagation()`, or the window dispatcher acts on it too.
- **No `use_context` after an `.await`** in `wasm_bindgen_futures::spawn_local`
  — there is no reactive owner there; capture context values before spawning
  (toast.rs has a global fallback for this reason).

- **Forgotten timers and post-`.await` code use `try_` signal access**
  (`try_get_untracked`, `try_set`, `StoredValue::try_update_value`). A
  `Timeout::forget()` or a response can arrive after the component is gone,
  and a plain `get_untracked` on a disposed signal panics. Real example: the
  save watchdog in `node_editor.rs` (#161).
- **A watchdog must not wait for the request it watches** (#161 follow-up).
  A call whose 401 ends in the login redirect parks forever
  (`api::send_authed`), so aborting it does nothing. Give-up timers set the failure state
  and release the lock themselves, and late responses act only through
  `common::save_watch::SaveWatch`. Any path that reloads or redirects must
  assume in-memory edits are lost: keep a draft first.
- **Every API call goes through `api::send_authed`** (#161 gap). On a 401
  it renews the session once, shared by all calls that got a 401 meanwhile
  (`common::session_retry::RefreshGate`), and re-sends the call in place:
  no page reload. A new request builder belongs in `api/`, takes a `build`
  closure (it runs again for the retry; keep the abort signal on it), and
  never calls `.send()` itself. Only `/auth/me`, `/auth/refresh`, logout,
  `/health` and change-password stay outside, on purpose.
- **Editor drafts live under `common::save_watch` prefixes** (#161 gaps).
  A new kind of local draft uses a key `is_draft_key` recognises, so logout
  wipes it and the startup sweep expires it (`DRAFT_TTL_MS`, 14 days), and
  it carries `saved_at`, stamped by `crate::draft` on write. Edit drafts also
  carry `base_fps` (the editor's `own_fps`) so the restore offer can say
  whether the node changed since (`EditDraft::recovery`).
- **Static `style=` / `title=` must be closures** — `style=move || ...` — for reactive attrs.
- **Moving a non-`Copy` value into an inner closure makes it `FnOnce` and breaks
  reactivity.** Clone signals/`navigate` before the inner `move ||` in each `map` iteration.
  See `.claude/ERRORS.md`.
- **Shared submit logic:** use an `RwSignal<bool>` trigger + `Effect::new`; any handler
  sets it `true`, the effect does the work once and resets it. Real example:
  `ui/src/components/modals/create_node.rs` (`submit_pending`). See
  `.claude/patterns/submit-trigger.rs`.
- **Debounced search:** version counter + 300 ms `Timeout`; only the latest version
  commits. Real example: `ui/src/components/notes_view.rs` (`debounce_v`). See
  `.claude/patterns/reactive-effect-debounce.rs`.
- **Design tokens & display face (phase 3).** Heat colors live in `@theme`
  (`input.css`): `ember` (the one primary), `glow`, `heat-high`, `heat-max` —
  use the generated utilities (`text-heat-max`, …) in new code; warm color
  means urgency, informational stays stone. Display type is the
  `.font-display` utility (Fraunces + SOFT axis) — page titles, wordmark,
  zone names, empty states ONLY; interface text stays Inter. Completing a
  task must call `crate::spark::strike_spark(&ev)` on the →done transition
  (already wired in all three row components).
- **Node-page sections are a primitive too** (#131): every collapsible
  section under a node body is a `SectionShell` (`node_section.rs`) with a
  `NodeSection` variant. That gives one heading style, a region, the toggle,
  a count badge and an actions slot, and it answers the outline's jumps. A
  new section adds a variant and wraps its body; it never hand-rolls a
  chevron header.
- **The Brief is rendered by `BriefBody`** (`node_brief.rs`, #282) on the
  Project page and on the dashboard card (`compact`). The card shows the
  Brief and the open tasks. The dashboard no longer reads a Status
  section out of the body (retired 2026-11-12): don't bring the scrape
  back. On the Project page
  it leads, above the body (`SectionShell`'s `lead`; owner decision,
  2026-11-11): don't move it under the body. A new place that
  shows a Brief uses it, so the age and the stale marker are never left
  off. A write that changes two things (the Brief, then the body, for
  "Move Status section into Brief") saves the copy first and removes the
  original second: a failure in between leaves the words in both places,
  never in neither.
- **A project's state is the page's, not the chip's** (S6a).
  `NodeView` owns `project_state` and `project_state_at` and hands them
  to `ProjectStateChip` (`project_state.rs`), to the Focus control
  (`focusable` is derived from it) and to `TaskPanel`. A new place on the
  Project page that depends on the state reads that signal; it never
  keeps its own copy. `project_state::declare` is the one write, shared
  with the dashboard's Park / Make active buttons and Data health's
  fixes. The chip sets the state when a choice is made, before the server
  has it, so the page reads the server (the Focus entry) only from the
  chip's `on_settled`, never from an effect on the state (ERRORS.md,
  2026-11-13). The chip is one stable `<button>` with reactive
  attributes: a button rebuilt on each change would drop the keyboard.
  Its choices are a radio group like `SegmentedRadio` (one tab stop;
  arrows, Home and End move; Enter chooses), close on Escape and when
  focus leaves, and span the screen below `sm`. Active is the unmarked case: `ProjectStateBadge` renders
  nothing for it and the chip is its icon alone, so no row says "Active"
  twice (the label often does already).
- **The dashboard's Area groups hold active projects; parked ones go to
  `ParkedGroup`**, closed by default (owner decision, 2026-11-13). A
  parked card has `CardFocus::Absent` (it can't be in Focus) and a card
  in the Focus section has no state button (it may be someone else's
  project). Completing or cancelling is offered on the Project page
  only.
- **A My Day row decides with `MyDayTask::in_my_day` /
  `in_overdue_zone`**, never with the task alone: they carry the
  project's state. The Agenda and the Backlog are split by one listing
  (`common::agenda::agenda`), built on those rules. `KanbanTaskRow` takes `project_state`
  and says "Project parked" (`quiet_project_badge_view`) on a row whose
  project is not active. `toggle_done` takes the project's state too:
  only a task that was carried into Today is stamped "done today".
- **A parked or closed project's tasks wait in a closed fold** under the
  Backlog (#478, owner decision 2026-12-14): `MyDayTask::set_aside`
  (`!lets_tasks_ask`) splits them off, `set_aside_words` is the fold's
  line, and `j`/`k` reach them only while it is open. Closed on every
  load (`show_set_aside`), like the dashboard's `ParkedGroup`. Never
  hide them outright: the count says they exist. The Agenda leaves them
  out (`common::agenda::agenda`), but for one its person marked for today. Search and node pages are not filtered.
- **Parking asks for a handover note** (#443). `project_state::declare`
  with Parked opens the app's one park dialog
  (`modals/park_handover.rs`, mounted in `Layout`): the Brief editor in
  park mode (`BriefEditor`'s `park_without`). It saves the Brief only
  when the form changed (`BriefForm::unchanged`: a save would date old
  words as new), then parks; a park that fails after a saved Brief says
  the project is not parked. The chip waits for the answer (no
  optimistic flip for Parked). Data health's label fix uses
  `declare_without_note`; the quiet review's bulk park calls the API
  through `paced` after its own confirmation. A new place that parks
  goes through `declare`.
- **The quiet review** (`quiet_review.rs`) is a secondary read on the
  dashboard: loading, failed or empty, it is not there. Its words are
  `common::quiet::notice`; the order is the server's.
- **Closing a project goes through `project_state::declare`** (S6b,
  #326), never `api::declare_project_state` from a view. It sends the
  plain request; a 412 means something under the project would close, so
  it fetches the plan and opens the app's one confirmation
  (`modals/cascade_confirm.rs`, mounted in `Layout`). `on_failed` also
  runs when the person goes back, so the caller puts back what it showed
  and says nothing. The catch-up on an already closed project is
  `project_state::ask_to_close` (the page's `StillOpenNotice`, Data
  health's "Close them…").
  - The dialog is opened with `cascade_confirm::ask`, through a
    thread-local handle like the toasts': the question is asked after an
    `.await`, where there is no context.
  - **No optimistic flip for a terminal state.** The chip shows Complete
    only when the server has it: while the dialog asks, the project is
    still what it was. Parking and re-opening still flip at once.
  - Its callbacks are `Fn + Send + Sync` and are kept in an `Arc`, not a
    `Callback`: they are stored after an `.await`, with no owner to
    dispose a `Callback`'s slot.
  - After a state settles the page re-reads what a cascade can have
    changed: the task list (`TaskRefresh`), History
    (`history_writes`, read by `HistoryPanel`) and the notice. A new panel
    that shows tasks or History on the project page joins `state_settled` in
    `node_view.rs`.
  - The dialog shows the server's plan and nothing else. Don't work out
    in the browser what would close. Whether it is a catch-up is the
    plan's `is_catch_up()` (the master already has the state), never the
    caller's belief: `ask_to_close` refuses to ask when the project is no
    longer in that state.
  - **A question belongs to the page it was asked on.** `declare` and
    `ask_to_close` read `current_path()` at the click, before any
    `.await`; `ask` refuses when the page has been left or another
    question is on screen, and an open dialog is withdrawn on navigation.
    Every path ends in exactly one of `on_saved` or `on_back`, or the
    caller's lock stays set.
  - **A button that opens the dialog is `aria-disabled` while busy, not
    `disabled`** (and ignores its click): the dialog returns focus to
    it, and a disabled button can't take focus. The same for the
    dialog's own commit button while it saves.
- **An open modal's keys must not depend on where the focus is.**
  `ModalShell`'s panel has `tabindex="-1"`, so a click on its text keeps
  the focus inside (Escape, the Tab trap). The cascade confirmation is
  also known to the window's key handler (`CascadeConfirm::is_open`):
  Escape goes back and no shortcut acts on the page behind it.
- **History is one section, `HistoryPanel`** (`history_panel.rs`, S6d,
  #329): the node's notes and the changes to it, merged by
  `common::history::merge`. It was the Notes section; its slug and test
  id are `history`.
  - **Two reads, never one empty state.** Notes come from `/notes`,
    changes from `/activity?scope=history`
    (`api::fetch_history_changes`, which also returns the server's
    "there are more" header). A failed notes read is `LoadError`; a
    failed changes read leaves the notes on screen with a line that says
    so. Don't fold the two failures together.
  - **The list is a keyed `<For>`, and its frame switches on a memoised
    phase** (loading / failed / loaded), not on the notes themselves. A
    read that brings notes again then redraws nothing but the cards
    whose key changed (a note's key carries its `updated_at`), so an
    open editor stays. Matching on the notes signal directly rebuilt
    every card on each answer, whatever the keys said. A saved note is
    put into the list in place (`NoteCtx::saved`); a failed re-read
    keeps the notes on screen and says so.
  - **Empty only when both reads say so**: "Nothing yet" needs the
    changes read to have answered well. While it is loading, or after it
    failed, an empty notes list is not an empty History.
  - **Anything on the page that writes History bumps `history_writes`**
    in `node_view.rs` (`history_changed`): the state chip
    (`state_settled`), the status chip (`on_saved`), the Brief
    (`on_changed`). A new control that changes a node's status, state or
    Brief does the same.
  - **Deleting a note, and its Undo, write History too**: both reads
    follow `NoteCtx`'s `trashed` signal, so the line shows at once.
  - **Deleted notes** (`note_trash.rs`, `/notes/trash`, 2026-12-23) shows
    the server's list as it comes; the page works out no rights. It is
    reached from the Notes page's header, not from the sidebar. Notes
    there name nobody (`render_note(body, &[])`).
  - **A note's buttons come from its flags** (`ReaderNote.may_edit`,
    `may_remove`), never from who owns the node.
    The add-note box follows `ViewedNode::may_edit` (2026-12-05): an
    owner, a shared editor or an admin. It was the owner's alone, and a
    shared editor, whom the API lets add notes, had no way to. The "edited" mark is
    `edited_at`; nothing reads a note's `updated_at` except the list key.
  - **A note's date is `Note::at()`** (2026-12-23), never `created_at`
    alone. `note_date.rs` holds all of it, shared with the Notes page:
    `NoteDateLine` shows it ("added <day>" when the author dated the note,
    then "edited" and the token mark), `NoteDateInput` over a
    `NoteDateDraft` sets it.
    - The draft's `change()` says what to send: nothing when the boxes
      were left alone (they keep minutes, a note its seconds), null when
      they are back at the day it was written, else the date. A day
      missing or half typed is refused, never read as "no date".
    - The boxes are in the reader's own time (`local_day_and_time`,
      `place_in_time`), and `date_refusal` is asked before sending.
    - The Notes page's From and To are the reader's days too:
      `api::fetch_notes_feed` sends the instants they start and end at,
      since the server doesn't know the zone.
    - A note just given a date may have left the lines on screen:
      `NoteCtx::reveal` opens the whole list and scrolls to it
      (`focus_note::reveal_note`) once the list holds it.
  - **A change line is text.** `activity_lines.rs` words every log entry
    for both History and Activity (`action_detail`, `change_details`).
    A status label and a Brief's words are free text: never
    `inner_html`.
  - A save of a note that changed nothing sends nothing.
- **A log entry this build can't read is skipped** (`api/activity.rs`,
  `known`): a tab open across a release must not lose a whole list to
  one new action.
- **Words**: History is what occurred about a node; **Versions** is its
  saved texts ("it stays in Versions"); **Activity** is the audit trail.
  Don't call body versions "history" on screen.
- **Recent is the account's** (#422; `crate::recent`). One
  `RecentList` context (app.rs), read by the sidebar and the palette;
  nothing reads `localStorage` for it any more. `Layout` loads it once
  the person is known, seeding the old browser list first (then
  removing the key). The node page calls `recent::record`, which sends
  one request per node and title however often the page renders, and
  `forget_visit` on unmount. Each answer replaces the list. Every read
  is secondary: a failure keeps what is shown and says nothing.
- **Versions** (`version_panel.rs`, 2026-12-25): a keyed `<For>` over what
  was read, a page at a time (`offset` is how many are held). Which one is
  current is the server's `is_current`, never "the first row". A version's
  text is a text node in a `<pre>`, never rendered Markdown. Both deletes
  ask with `InlineConfirm`; "Delete all old versions" names the newest on
  screen, so one saved since stays.
- **Focus is the viewer's own** (#282). `FocusToggle` / `FocusMenuItem`
  (`project_focus.rs`) take `state: RwSignal<Option<bool>>` and render
  nothing while it is `None`: a control that guessed "not in Focus" would
  show the wrong word. The dashboard's Focus section and its cards are in
  `project_dashboard.rs` (`FocusSection`, `CardFocus`); a Focus card is a
  `ProjectCard` with its strip, never separate markup. A card in the
  Focus section may be a project shared with the viewer, so it has no
  owner-only control (no pin star).
  The Focus cards are a keyed `<For>`: a move reorders them in place.
  Don't rebuild them from the fetched list on a move (a why-line saved a
  moment ago showed as it was before). Reorders are sent one at a time,
  the latest last. The why-line saves through `set_focus_why`, which
  never adds an entry; a control whose state failed to load offers a
  retry (`FocusRetry`). The age and its tooltip use the reader's own
  calendar (`local_date`, `local_today`), never UTC.
- **Who a task waits on** (#455): `TaskWaitingSection`
  (`task_waiting.rs`), in `TaskEditor` for a task saved as Waiting
  (`TaskEditDraft::is_waiting`). It applies at once (the dependencies'
  precedent) and bumps `TaskRefresh` on unmount if it changed
  something. Its chooser holds the reader's own People and Companies
  only; a party set by someone else is shown "(not yours)" and can only
  be replaced. Rows show `waiting_badge_view` beside the Waiting badge.
  `api::update_task` adds the reader's `today` to any change of state.
- **Task dependencies live in the shared `TaskEditor`** (S5d, #338):
  `TaskDependenciesSection` (`task_dependencies.rs`) is its third child,
  so My Day and the node page both have it. What it changes **applies at
  once** and is not part of the draft (the ☀ button's precedent); it is
  set apart and says so. Don't route it through `TaskEditDraft` or Save.
  - The row owns its blocked count as a signal (`blocked_by`), and the
    section sets it from what it loads and after each change. Don't bump
    the list's refresh from the section while it is open: a refetch
    rebuilds the open editor. It bumps `TaskRefresh` once, on unmount,
    if something changed: a row rebuilt later from the list's own data
    (a reorder, a zone folded and opened) would otherwise show the old
    count.
  - After a change the section puts the focus back on itself when it is
    left on nothing (the pressed remove button went with its row).
    Otherwise the next key goes to the page's shortcuts: Escape left the
    node page, and My Day's `d` deleted a task. My Day's key handler
    also stands down while any task editor is open.
  - A linked task's title goes to the task's row when it is on this page
    (`focus_task::focus_task_here`), and navigates only otherwise: a
    navigation to `?task=` on the page already shown does nothing (the
    router doesn't run a route again for a new query). A modified click
    is left to the browser.
  - The section's parts each read the lists; the picker reads only
    `may_edit`. A change replaces the lists and must leave the picker
    mounted, with its focus.
  - Controls follow the API's `may_edit`, and the "not shown" line its
    `not_shown`: nothing about who sees what is decided in the browser.
  - `TaskPicker` is its own combobox: it answers an empty query, and asks
    nothing before it is focused. A click must open its list as well as
    a focus (after an add it still has the focus), without asking again
    (`arm_and_open`: setting a signal to the value it has still notifies).
    Ctrl/⌘+Enter is left to the editor (Save); only the main mouse
    button picks.
  - The "Blocked" chip is `blocked_badge_view`, shown where
    `task_dependency::is_blocked` says. Neutral tone: it is information,
    and the task's place in every list is unchanged.
  - A linked task's title is plain text (`markdown_inline_plain_text`).
- **A node's links are read once for its page** (S7a, #342):
  `NodeLinks` (`node_connections.rs`), made in `NodeView` on the
  home-and-links counter, and handed to `ConnectionsPanel` and
  `UnlinkedMentionsPanel`. A section calls `links.wanted_while(open)`;
  nothing is read until one opens. A new section that needs the links
  takes the same `NodeLinks`; it never calls `fetch_edges_for_node`
  itself. The groups, their order and their headings are
  `common::connections` (`grouped`, `Group::heading`); don't sort or
  name them in the UI.
  - A group's heading is an `h3`: the `h2`s are the page's sections.
  - The Home group is `HomeRow`; the list leaves it out wherever that
    row shows it with its controls (`listed`). It stays for a Reference
    (no row) and for a reader who may remove the home's link but is not
    the row's `can_edit`.
  - A row removed or linked from the page leaves its list at once
    (`just_linked`), not when the next read lands: until then its button
    is live, and a second click repeats the action.
  - An empty list says "none" only when everything was looked at
    (`stopped_short`).
  - A remove control is rendered only when the row's `may_remove` is
    true (the server's answer). Never offer one by `can_edit` alone.
  - "Add Edge" is offered when the reader may write on the node
    (`may_add`): `can_edit` (owner or admin), or their own grant is an
    editor's (`common::permission::holds_editor` over
    `GET /nodes/{id}/permissions`, which lists a non-owner only their
    own rows). Unknown or unreadable means not offered. A new write
    control on a node page that a shared editor may use goes the same
    way; `PermissionRole::satisfies` is the API's rule too.
  - A row is an `<a href>`, not a `<button>` with a navigate call.
- **Don't read a memo and a memo derived from it in one render closure
  or effect** (S7b, 2026-11-17). With `unmet = Memo(…)`, `shown =
  Memo(unmet > 0)` and a closure that reads `shown`, then `unmet`:
  checking `shown` recomputes `unmet` without marking the closure (a
  memo that changes marks its subscribers dirty, all but the one
  reading it at that moment), `shown` doesn't change, and the closure
  never runs again. The node page's "Blocked" chip kept saying "2"
  after a dependency was removed. Make the derived one a
  `Signal::derive`. A resource has nothing to do with it: a `Memo` over
  a `LocalResource` does run again when the read lands (the first
  version of this rule said otherwise, and was wrong).
- **Blockers on the page** (S7b, #346; rules in `common::blockers`):
  - The header chip (`NodeBlockedChip`, `node_connections.rs`) counts
    with `unmet_dependencies`: `ViewedNode::blocked_by` until the links
    are read, `blockers::direct` of them after. Never count a
    dependency in the browser any other way: the server holds its count
    equal to that one.
  - The chain (`GET /nodes/{id}/blockers`) is read only while
    Connections is open, the node `still_waits` and a dependency is not
    met. It renders in its own `<Suspense>` inside the list, so the
    list doesn't blink.
  - A "Depends on" row's word is `Connection::standing_in(group)`; its
    order is `common::connections`' own. A chain row has no remove
    control: it is not this node's link.
  - The chip is `task_row_scaffold::blocked_chip` / `BLOCKED_CHIP`: one
    look for a task, a node and a card. Neutral, never a warm colour.
- **Links not shown** (#349): the page keeps one
  `RwSignal<u32>` (`links_not_shown` in `NodeView`), set from
  `ViewedNode::links_not_shown` and then from what the remove answers.
  The header's `LinksNotShownChip` and the line in `ConnectionsPanel`
  (`not_shown_line`) both read it. The server sends 0 to anyone who may
  not edit the node, so neither asks about rights. The line sits
  outside the list's `<Suspense>`: it must show beside "No connections
  yet". The confirmation is `data_health_view::InlineConfirm`.
- **A refused person save** (S8a): `EmailTakenNotice` names who has the
  address and never offers to save anyway. It navigates with the dialog
  **still open**, so the unmount keeps what was typed as a draft (#170);
  closing first drops it, as every closing does. The rows the refusal is
  about are marked through `ContactListEditor`'s `flagged` (`Flagged`):
  a mark is worked out from what the rows hold now (`Flagged::marks`),
  and a row's input calls `flagged.notify()`, so it goes when the row is
  put right. The same address twice is caught by `listed_twice` before
  anything is sent. Both key a typed value with `typed_key`, which trims
  first, as the API does. After a refusal the keyboard goes to the first
  marked address when it fits under the notice, and to the notice when
  it doesn't (`focus_flagged`): neither may be scrolled out of view. A
  new alert in that form needs `tabindex="-1"`.
- **What the notice offers is a `TakenOffer`** (S8b, #357), chosen by
  the dialog's `PersonForm`: `CarryOver` for a new person, `AddHere` on
  a node (`OnNode`, which offers opening only, when the reader may not
  add people there), `Merge` for an edit of a saved person (S8c).
  - **Carry-over** is `common::person_carry::carry_into`, pure. The
    typed input travels in memory (`draft::PersonHandOff`, taken once
    when the other person's dialog mounts) and is merged in the restore
    effect, against the person as fetched or an unsaved edit of them
    the device kept (`Carried.on_kept_edit`, which the review says).
    Never merge at the click, and never write the typed input to a URL
    or a new storage key.
  - The report rides the dialog's own draft (`PersonFormDraft.carried`).
    A reload restores it. The same source again (`source_fp`) is shown
    as it was left, not merged again; another source joins the report
    (`CarryReport::joined`).
  - The new-person draft is dropped only when the other person is saved,
    and only if it still holds what was carried
    (`clear_person_draft_if`). `carry_to` refuses when the draft can't
    be stored (`try_keep`): backing out must have it to go back to.
  - "Added" marks are `carried`, not `flagged`: neutral, never
    `aria-invalid`, and about the value (`CarryReport::marks`, `fills`).
  - **`AddHere`**: the panel that owns the dialog does the add
    (`NodePeoplePanel::add_existing`) and closes the dialog only once it
    has succeeded. Offered only when the reader may add people there
    (`can_add`); a person already there is said, not offered.
  - One set of signals serves every opening of that dialog, so an
    answer acts on it only if it is still the opening the button was
    pressed in (`AddHere.opening`, bumped by the editor). Anything else
    that awaits and then touches a dialog checks the same way.
  - A button that starts a request is `aria-disabled`, not `disabled`,
    while it runs (a disabled button drops the keyboard), with a guard
    in the handler. When an answer removes the focused control, the
    keyboard goes to the form's alert (`focus_alert_if_lost`).
- **Merging two people is one dialog** (S8c, #363):
  `modals/merge_people.rs`, mounted in `Layout`, opened with
  `merge_people::ask(MergeAsk { kept, other, among, .. })`, like the
  cascade's. A new place that merges people asks it; never call
  `api::merge_people` from anywhere else.
  - The words are `common::person_merge::plan_lines` (the kept person,
    the other: two records of one person often have one name, so a
    sentence never relies on the names) and `MergeRefusal::says`. With a
    refusal there is no Merge button.
  - The server's plan is the only thing shown, and its token the only
    thing confirmed. A 412 reads the plan again and says it changed.
  - **Never two dialogs at once.** From the person editor's notice the
    merge dialog takes the editor's place (`merge_with`): going back
    reopens the editor with what was typed; a merge does not save it,
    and the notice says so. The draft stays stored while the merge
    dialog stands in (`standing_by`), so a reload there keeps it. Reopening the editor
    after a merge with what was typed would write the old lists over
    what the merge added.
  - After a merge the dialog drops both people's edit drafts. The
    person page then shows the one kept, with `replace` when that is
    another page: Back must not land on a person who is gone.
  - Its Escape is the window dispatcher's too (`layout.rs`), as for the
    cascade: it deletes something.
- **A person's save carries the version it was made from** (S8c):
  `PersonEditor`'s `based_on`, the `updated_at` the page read, sent by
  `api::update_person`. A 412 or a 404 on an edit is
  `stale_save_message`: it says to reload, and promises a kept draft
  only when `try_keep()` stored one. Any other write of a person from
  the browser sends its version the same way.
  - **The version travels with the form's values** (`read_at`, set by
    `stamp()`), never read when Save is pressed (2026-11-28; the company
    editor does the same). `stamp()` is called wherever the form is
    filled from `initial` or put onto it: a fresh opening, the restore
    effect, `put_back`. Read at Save it was the page's newest version,
    and a form put back while the page was still reading the person
    again (Undo right after a merge) passed the check and wrote its
    older values over the merge. A new place that loads the form calls
    `stamp()` beside the load.
  - A form that was set aside and comes back (a kept draft, Undo, back
    from the merge dialog) may have been read before the person
    changed. Every such path goes through
    `PersonFormDraft::rebased_on` (`put_back`, and the restore effect):
    only what was typed, on the person as they are now, with the
    `CHANGED_SINCE` notice (`rebased` keeps it across a reload). A new
    way to bring a form back does the same.
  - **An Undo acts only while its dialog is closed**
    (`open == Some(false)`): pressed after the dialog was opened again,
    it loaded over the form in use. And **a save that succeeds clears
    its draft key itself**, and calls `on_saved.try_run`: the page may
    have been left while the request was on its way, and then no
    closing drops the draft the unmount kept (and `run` on the page's
    disposed callback panicked).
  - After a 412 the merge dialog ignores Merge for `SETTLE_MS`: a
    second press meant for the old plan must not confirm the new one.
  - **A save's answer acts on the form only in the opening it was
    pressed in** (`opening`, bumped by the open effect; 2026-11-29).
    Cancel is not held back by a save, so the dialog can be closed and
    opened again before the answer. A late success then clears the
    draft only if it still holds what was saved
    (`clear_person_draft_if`), and a late refusal is dropped. An Undo
    checks `open` again after it sent a merge dialog back: going back
    reopens the editor it was asked from.
  - **A draft is not offered while its save is on its way**
    (`draft::set_form_saving` / `is_form_saving`, a thread-local, since
    the request outlives its page). A page left and come back to before
    the answer would reopen the form with what is being saved, and
    nothing closes it. The company editor does the same; a new editor
    with a restore effect does too.
  - "Kept on this device" is said only when a draft was written
    (`kept_state() == Some(true)`), not when there was nothing to keep.
- **A page that re-reads after a save uses the save's own answer
  until the read lands** (`CompanyView`'s `saved`): a `LocalResource`
  keeps its old value while it reloads, so "is there a value" does not
  mean "it is the saved one". Where the Edit button sits inside a
  `<Suspense>` that falls back during the read (the person page), it
  can't be pressed then and this is not needed.
- **A confirmation dialog gives up on a request that doesn't answer**
  (the merge dialog and the cascade's; 2026-11-29). A timer of
  `save_watch::GIVE_UP_AFTER_MS`, which does not wait for the request,
  releases `busy` and says there is no answer yet, so Go back works.
  An answer is told apart by `opening` (which question) and `attempt`
  (which press): a success in the same question is carried out as
  usual; a success after the person went back only says so in a toast
  (the asker was already told `on_back`); a refusal of a press that was
  replaced or left is dropped. A new dialog that saves does the same.
- **The merge dialog and the cascade's confirmation are never open
  together**: each `ask` refuses while the other is `on_screen()`. A
  third dialog of that kind joins both checks.
- **Companies** (S10a, #368; `companies_view.rs`): the registry, a
  company's page and `CompanyEditor`, modelled on the person editor.
  - **Nothing typed goes into a URL.** The list is whole and the filter
    box filters it in the page (`CompanySummary::matches`, in `common`);
    the domain check is `api::companies_at_domain`, a POST. Don't add a
    `?q=` to the page or the API.
  - **The editor's draft is `CompanyFormDraft`** (`common::form_draft`,
    `draft::write_company_draft`), under the form-draft prefix, so
    logout wipes it and the sweep expires it. A form that comes back
    (a kept draft, Undo) over a company changed since goes through
    `CompanyFormDraft::rebased_on`: Save sends the version the page
    read last, which proves nothing about a form read earlier.
  - Save runs `common::company::normalize` on `for_sending(typed)`
    first (a website or key link typed without a scheme gets
    `https://`), so a refusal is the API's own sentence without the
    round trip. A 412 or 404 is `stale_save_message`, which promises a
    kept draft only when `try_keep()` stored one.
  - **The domain warning never blocks.** It is asked 400 ms after the
    website stops changing, only the latest answer is shown, and a
    failed ask says nothing (a secondary read). Its links leave the
    dialog open, so the unmount keeps the draft.
  - The editor's own lists (`NameListEditor`, `KeyLinkEditor`) track
    their signal and write typing through untracked: a load redraws
    them, a keystroke does not.
  - **A web address is an `href` only through `web_link`**, which
    checks `is_web_url` again in the page. The body is
    `render_markdown_plain` (sanitized; no wiki links, no mentions: a
    company is never shared, and its text names nobody).
  - Rows and the back control are `<a href>`. Delete is
    `DeleteConfirmModal` with `details` since S10b: the people linked
    to it.
  - The icon is `sidebar::COMPANIES_ICON` (`work`, already in the font
    subset).
- **People linked to Companies** (S10b, #373; `company_links.rs`):
  `PersonCompanies` (a person's page), `CompanyPeople` (a company's)
  and `LineSuggestions` (the Companies page).
  - **A link write applies at once** and is not part of the person
    editor's draft (the task dependencies' precedent). After each one
    the page reads the person again (`on_changed`): the link replaces
    the typed line, so the card may have changed. The section sits
    outside the card's `<Suspense>` so that read does not unmount it.
  - A put answers the person's links: the list is set from that answer,
    not read again.
  - **Nothing typed in a URL**: the companies to choose from are the
    whole list (`fetch_companies`), filtered in the page to those not
    linked; a line is posted in a body (`link_company_line`).
  - `LineSuggestions` is a secondary read: loading, failed or empty, the
    section is not there. After a press it reads again whatever the
    answer (a refused line may be gone), and tells the page
    (`on_linked`) so the registry shows a company just made.
  - One write at a time per section (`busy`); a commit button is
    `aria-disabled` while it runs, never `disabled`.
  - The words shared with a test are in `common::company_link` (`who`,
    `delete_losses`, `delete_note`). The company's delete passes them to
    `DeleteConfirmModal` as `details`, from the page's own read of the
    company: Delete is off until that read is on screen.
  - A company's name and a title are text. Rows are `<a href>`.
- **Account numbers** (S10c, #376; `company_accounts.rs`):
  `CompanyAccountsSection` on a company's page.
  - **SECURITY: a number is on the page only while it is shown.** The
    list holds labels. Show asks the API for that one number
    (`api::reveal_company_account`, a POST) and keeps it in the row's
    own signal; Hide, an edit, a re-read of the list or leaving the
    page drops it. Never put a number in a draft, localStorage, a URL,
    a toast or a resource that outlives the row.
  - That is why it is **not part of `CompanyEditor`**: that form is
    kept as a draft on the device. The section applies at once (the
    links' precedent).
  - It sits **outside the page's `<Transition>`, inside a `<Show>` on
    a memo** (`present`): the page reads the company again after each
    add or remove (its delete confirmation counts them), and that read
    must not rebuild the section.
  - What is offered follows the API's answer: `available` (no data key:
    a line says so, nothing can be added or shown, a label can still be
    changed and a row removed) and a row's `readable` (another key's:
    said, no Show). Nothing about keys is decided in the browser.
  - Hidden is the same eight dots for every number: its length tells
    nothing. A screen reader is told "Hidden".
  - Remove asks first (`InlineConfirm`): a number can't be brought back.
  - The fields are checked with `common::company_account`'s rules
    before anything is sent, and are `autocomplete="off"`.
- **Events** (S11a, #379; `events.rs`): `EventsView` (the page, its own
  sidebar entry by owner decision of 2026-11-30), `NodeEventsSection`
  (a Project's or an Area's page), and the one `EventForm` and
  `EventRow` they and History share.
  - **A node's events are read once for its page**: `NodeEvents`, made
    in `NodeView` only for a kind that holds events
    (`common::event::kind_holds_events`), and handed to the Events
    section and to `HistoryPanel`. A new place on the node page that
    shows events takes the same handle; it never calls
    `fetch_node_events` itself.
  - **The section shows what is to come; History shows what has
    occurred.** The split is `common::event::by_day` with the reader's
    own `local_today()`. Never decide "past" from a UTC date, and never
    ask the server.
  - **In History an event is placed by the reader's own clock**
    (`place_in_time`: its day and time as written, read in the
    browser's zone; the start of the day when it has no time). That
    instant is only for ordering among notes. What is shown is always
    `when_words`, as written.
  - History draws an occurred event with `EventRow` itself, so one that
    did not happen is changed or deleted there. A change bumps
    `NodeEvents::reread`, and both sections follow.
  - "Nothing yet" in History also waits for the events read
    (`changes_known`): unread or failed is not empty.
  - **Controls follow the API's answers**: a row's `may_edit`, a list's
    `may_add`. Don't work out rights from `is_owner` or a grant list
    here.
  - **A write applies at once**; the form is no part of any draft. It
    sends what `common::event::normalize` lets through (`typed_event`),
    so a refusal is the API's sentence without the round trip. Save
    sends the `updated_at` the row was drawn from.
  - On a node's page the form has no node picker (`fixed_node`): a new
    event goes on that node and a changed one stays where it is. The
    Events page's form has the picker (`NodePicker`, Projects and
    Areas) and says who will see the event.
  - The lists are keyed `<For>`s (`EventRows`) under a memoised phase,
    as History is: a read that brings the same events redraws none, so
    an open form stays.
  - A form's Escape is its own (`stop_propagation`); Ctrl/⌘+Enter
    saves. Plain Enter does not: the notes field is a textarea.
  - A title, a label and the notes are text. A node's name is an
    `<a href>`.
  - Icons: `events::EVENTS_ICON` (`event`) for the sidebar and the
    page, `calendar_month` for the node section (a section's icon must
    differ from the sidebar's, #173).
  - The capture dialog's Event choice sends the same fields; its node
    is optional.
  - **A person's page lists their events** (`PersonEvents`, 2026-12-05):
    the shared `EventRows`, from `GET /people/{id}/events`, under a
    memoised phase like the Events page. A failed read is `LoadError`,
    and "Not on any event yet" only follows a good read.
  - **People on a row are the reader's own** (`EventPeople`): the row
    shows `ListedEvent.people` as answered and then what each change
    answers, kept in a signal of the row. It is offered to every reader
    of the row, not by `may_edit`, and says "only you see these",
    because on a shared node the rest of the row is not private. The
    chooser is a `<select>` of the reader's registry (read when it
    first opens; a failed read says so and offers a retry), without
    those already named. A change applies at once; nothing about it is
    in the event form.
- **The Project Plan is a view over two reads the page already makes**
  (S12, #386; `node_plan.rs`, rules in `common::plan`). It takes the
  place of `NodeEventsSection` on a Project (`Capability::Plan`); an
  Area keeps Events.
  - **What is listed and in what order is `common::plan::plan`**:
    overdue tasks, then the days to come by month, a day's milestones
    first, then its other events, then its tasks due. A milestone is
    `plan::is_milestone(label)` and nothing else; its "to do by then"
    count is the plan's. Don't sort, count or decide "milestone" in the
    page.
  - **A timeline of days** (owner decision, 2026-11-30): no bars, no
    start date on a task, no end on an event. Don't draw a length.
  - **The node's tasks are read once, by `NodeView`** (`NodeTasks`, on
    `TaskRefresh`) and handed to `TaskPanel` and the Plan. A new
    section that needs the node's tasks takes the same resource; it
    never calls `fetch_tasks` itself.
  - **Each read fails on its own**, and "Nothing planned yet" needs
    both to have answered well.
  - The rows are a keyed `<For>` (`Row::key`): a task ticked in Tasks
    reads the tasks again, and an event's open form in the Plan stays.
    A key holds everything the row shows (a milestone's count, the
    day's words).
  - An event is the shared `EventRow`; a task is shown, not edited, and
    its title goes to its row in Tasks (`focus_task_here`, else the
    section is opened).
  - **A card's next milestone** (S12b, #388; `ProjectCard`): the
    dashboard and Focus reads send `local_today()`, and the card shows
    `ProjectDashboardEntry.next_milestone` only while
    `NextMilestone::still_to_come(today)` (a page left open past
    midnight). Its words are `NextMilestone::when_words`. The title is
    text. Don't read a project's events from a card.
  - **The Milestone switch is the label** (`plan::form_label`): on, the
    Kind box is disabled and `milestone` is sent. `MILESTONE_ICON`
    (`flag`) marks one on a row and on the Calendar's chip, whose name
    is `calendar::event_kind`. Never by colour alone.
- **The mixed graph** (S13, #390; `graph_vertices.rs`): the graph view
  keeps one `positions` map for nodes and the new vertices, and
  `vertex_kinds` says which ids are a person, a company or a task, so a
  drag is saved to `PUT /graph/vertex-positions` and a node's to its own
  route. What is drawn is `common::graph::drawn_vertices` and
  `shown_links`; don't filter vertices in the view.
  - Tasks start hidden (`VertexFilter::default`). Every vertex is laid
    out on load, hidden ones too, so turning a kind on shows it in place.
    Auto-arrange arranges the kinds shown and leaves the others' places.
  - A vertex is told apart by shape and icon, never colour alone; its
    name is text. It opens on double-click, Enter or a tap, as a node
    does.
  - The tag filter and the orphans lens hide the new kinds.
- **The Agenda is My Day's main list** (#453; owner decisions
  2026-12-22: it replaced the Today/Focus zone and the Overdue section).
  `AgendaZone` in `my_day_view.rs` draws `common::agenda::agenda(events,
  feed, open, today)`: Overdue, Today (the focus list, due today, events),
  then three working days ahead. Don't filter, order or place a task in
  the page.
  - Three reads: the calendar's events over `window(today)`, My Day's
    feed (it holds tasks finished today), and the open tasks. Each fails
    on its own; "nothing" (`nothing_words`, `agenda-empty`) is said only
    when all three answered well. A failed feed is a `LoadError` in the
    Agenda's place; failed events are a line inside it.
  - Every task is the shared `KanbanTaskRow` (`zone` is `Today` for a
    task `in_focus`, else `Backlog`: it decides ☀ or ×). A task is on the
    page once: the Backlog is what `Agenda::holds` does not, less
    Decisions and what is marked for today. The keyboard's order
    (`flat_tasks`) is built from the same listing.
  - A drop on the Agenda marks for today, on the Backlog takes off
    (`drop_task`). An event row is `agenda::agenda_row`.
  - My Day's Enter key leaves a focused link to the browser
    (`active_element_is_link`).
- **The prep sheet is a view over reads that exist** (#449;
  `prep_sheet.rs`, rules in `common::prep`): the node, its Brief, tasks,
  events (`NodeEvents`), People, the reader's own company links, notes
  and History changes. Don't add a route that answers them at once:
  each keeps its own rights and redaction (History's precedent).
  - Whose move, the next events and "since when" are `common::prep`
    (`whose_move`, `next_events`, `start`, `changes_since`). A task's
    age is `changed_words` of its `updated_at`: never call it "waiting
    since", nothing stores that.
  - Companies are shown only beside a person who is the reader's own
    (`MembershipView::person` is set): a sharee sees names and roles.
  - Each part fails on its own; the change list says which read failed
    and still shows the others.
  - Printing hides `.app-chrome` (the sidebar and the phone's top bar)
    in `input.css`; a control on a printable page is `print:hidden`.
- **The debrief** (#457; `debrief.rs`): `DebriefButton` owns its
  `DebriefDialog`. It is offered where `debrief::offered_now` says (a
  call on a Project that has taken place by the reader's clock, and
  `may_edit`): `EventRow` (History), the Agenda (instead of Prep) and
  the prep sheet (`common::debrief::last_call`). A new place offers it
  the same way. The node page provides `DebriefWritten`, and a save
  calls it so the tasks, History and the Brief read again; elsewhere a
  toast says what was saved (`DebriefSaved::words`). The draft is
  `DebriefDraft` under the form-draft prefix, per account, node and
  call; an empty one is dropped, a save or "Discard it" clears it.
- **The weekly review is a view over reads that exist** (#460;
  `review.rs`, rules in `common::review`): the reader's open tasks
  (`list_open_tasks`, which carries `waiting`), the week's events
  (`fetch_events` over `review::week_ahead`) and `QuietReviewSection`.
  Each fails on its own; the week ahead still shows its events when the
  tasks failed. Nothing on the page writes: a row is a link to where the
  thing changes (`/nodes/{id}?task=`). Don't add a route that answers the
  whole page, and don't group, sort or threshold in the view.
  A task of a parked or closed Project (`MyDayTask::set_aside`) is in no
  section (#485); its Project's events and milestones are.
  - **Calls not debriefed** (slice 2) is a read of its own (`/events`
    over `review::calls_window`), decided by `calls_to_debrief`. Its two
    controls are the only writes on the page: the shared
    `DebriefButton` (the page provides `DebriefWritten`, which reads the
    calls and the tasks again) and "No debrief needed"
    (`api::mark_no_debrief_needed`, with an Undo toast). A marked row is
    hidden at once by its id, not by a re-read.
  - **The review day and "Reviewed"** (slice 3) are `ReviewControls` in
    the header. "Reviewed" is offered only while the bell's own list
    (`Notifications`) has a `WeeklyReview` item, and is that item's
    dismiss; both controls reload the bell. Nothing here decides which
    week it is.
- **Decisions and undated work** (#467):
  - My Day's **Decisions** zone is filtered from the page's `/tasks/all`
    read with `MyDayTask::asks_for_decision`; a pinned task is in no
    other zone (`agenda::in_focus` leaves it out of the Agenda). It
    takes no drop. The switch is `DecisionSwitch` in the shared
    `TaskEditor`, part of the draft and Save, shown only while the
    picked state is Open; `changed_decision` sends it only when changed.
  - The **Agenda's tasks** come from My Day's own reads; which ones is
    `common::agenda::agenda` (a pinned task is on Decisions alone).
  - The **review's sweep** (`UndatedSection`) is the tasks read plus the
    reader's keeps; `common::review::undated` decides. Each row's write
    applies at once and the row leaves.
  - The **suggested due date** is `common::plan::suggested_due` over the
    page's `NodeEvents`, handed from `NodeView` through `TaskPanel` to
    `NewTaskForm`. Only offered, never applied on its own.
- **The Calendar is a view over three reads** (S11b, #383;
  `calendar_view.rs`): the tasks due on the caller's nodes and those shared
  with them (`/calendar`, per month; the events' rule since 2026-12-05),
  events (`/events?from=&to=`) and birthdays (`/people/birthdays`),
  both over `common::calendar::two_months`. Each route holds its own
  rule of sight; the page merges by day with `common::calendar::on_day`
  (birthdays, events by time, tasks). Don't add a route that answers
  the three at once, and don't order a day in the page.
  - **Each read fails on its own**: a `LoadError` naming its kind, and
    the other two stay on screen.
  - A chip for a birthday or an event is an `<a href>` with text
    children (a name and a title are typed text: never `inner_html`),
    an icon of its kind and an `aria-label` that starts with the kind.
    The day's own click stands down on a link or a button inside it
    (`on_a_control`): never `stop_propagation` on a link, or the router
    doesn't see the click and the page reloads.
  - **The composer is `DayComposer`**, mounted above the month's grid,
    one at a time. `common::calendar::Compose` is the choice and its
    rule (`refusal`: a task needs a Project). An event is checked with
    `common::event::normalize` before it is sent. A day clicked again
    while its composer is open does nothing (`open_composer`): setting
    the signal again would build a new composer and drop what was
    typed. Closing by Escape or Cancel calls `focus_day`.
  - A new kind of thing on the Calendar joins `DayItem` and `on_day`,
    with its own read.
- **A person's birthday in the editor is three boxes** (S11b, #383):
  `PersonDraft::birth_month` (the month's number, a `<select>`),
  `birth_day`, `birth_year`. `common::birthday::from_fields` is the one
  reading of them. `try_read` (the draft, the dirty check) takes half a
  birthday as none; **Save checks `try_birthday` first** and says the
  refusal in the API's words, because sent as read it would save the
  person with no birthday. A new place that edits a person sends the
  birthday it loaded: `PersonInput` always carries the key, and `null`
  clears.
- **The bell** (#433; `components/notifications.rs`). One
  `Notifications` handle (context, provided in `app.rs`) is shared by the
  sidebar's bell and the phone's: the list is read once, on sign-in, every
  `REREAD_EVERY_MS` and when a bell opens, always for `local_today()`.
  - What is listed, in what order, and the count are the server's answer
    (`common::notification`): don't filter, sort or count in the page.
  - Two bells are in the DOM (one hidden by CSS), each with its own
    test id: `notification-bell` in the sidebar's header, in both sidebar
    states, and `notification-bell-mobile` in the phone's top bar (#437).
    Not beside the search box: it took width from search. The header has
    room because the theme switch is in the sidebar's footer; don't put
    a third icon back in the header, or "Ember Trove" loses its line.
  - A dismiss takes the row off at once and puts it back if the server
    refuses; the keyboard goes to the panel (`tabindex="-1"`), not to the
    page. Escape closes the panel and returns to the bell
    (`stop_propagation`); a press outside closes it.
  - **The panel is drawn in a `Portal`, placed with `position: fixed`**
    under the bell (`Placement::under`, kept inside the window; #435).
    Drawn inside the sidebar it was cut to a strip: the sidebar's list
    scrolls (`overflow-y-auto`), which clips sideways too. Anything that
    opens from a control in the sidebar does the same. The panel takes
    the keyboard when it opens (it is at the end of `<body>`, so Tab from
    the bell would skip it), handles its own Escape, and closes when the
    window changes size.
  - A title is text, never `inner_html`. An item's tier is told by a
    warm left edge **and** words for screen readers, never colour alone.
- **Vault references** (#417; `ui/src/vault.rs`,
  `components/vault_insert.rs`): a chip, written as events like a mention,
  before the HTML, the sanitizer last. Its tags hold only the slug; the
  names are `Text` events. Each render gives its chips a random class of
  their own (`vault::new_mark`, allowed by that render's
  `sanitizer_naming`), **not** the mention's mark: `Resolved::intact`
  must find nothing of its mark but mentions.
  - The chip has **no `href`**. One window listener in `Layout`
    (`vault::activate`) acts on a click, Enter or Space on a chip that
    carries a render's class; it prevents the default (a chip inside a
    writer's `<a>` must not follow it), copies the name and opens
    `Provider::open_url`. A typed chip has no mark and does nothing.
  - `navigator.clipboard` is missing outside a secure context: check it
    before calling (`Reflect::get`), or the call throws into the WASM.
  - All renderers show chips, `render_markdown_plain` (Briefs) too.
  - The insert form (`VaultInsert`) sits in the body editor's header and
    under every note editor (`ResizableEditor` with `mentions`). It
    inserts with `insertText` at the box's selection (UTF-16 offsets:
    `splice_utf16`), so Ctrl+Z takes it back. A value-like name
    (`looks_like_a_value`) needs a second press.
  - **The registry is the reader's** (part B): `crate::vault::own()`, a
    thread-local signal made by the app (`install`) and filled at sign-in
    (`load`) and by the Vaults page (`set_own`). Renders read it
    **tracked** (`with_vault_refs`), so a page drawn before it arrives is
    drawn again; handlers use `own_untracked()`. Never build a
    `Registry` from `PRESETS` alone in the page.
  - The Vaults page (`vaults_view.rs`) checks `checked_vault` before
    sending; a refusal is the API's sentence (`UiError::explained`).
- **A task's title with names** (#426): `crate::mention::title_view`
  where a link may stand (the task rows), `title_words` inside a control
  (a calendar chip, the Plan's button, a dashboard card). Both cut the
  title with `common::mention::pieces`: words are rendered (and
  sanitized) a piece at a time, names are text nodes. Never write a name
  into a title's Markdown. Where no names come with the title (History
  lines, the cascade dialog), `common::mention::plain`. The picker is on
  `TaskEditor` (`ResizableEditor` with `no_vault`) and on
  `NewTaskForm`'s input (`MentionPicker::for_line`), which leaves Enter to
  the form unless someone is highlighted.
- **A Brief's names** (#426, slice 2; `node_brief.rs`): the pitch is
  `render_note(pitch, &brief.mentions)` (the checked path, vault chips
  included), each point `title_view`, the headline `plain_line_view`
  (text, never Markdown). `render_markdown_plain` names nobody: don't
  use it for a Brief again. Each field has its own `MentionPicker`
  (`for_line` on the headline); a field's keydown stops propagation
  when the picker used the key, so Enter on a highlighted person never
  reaches the form's submit, and Ctrl/⌘+Enter still saves.
- **A capture's and a template's names** (#426, slice 3): a capture
  card renders `render_capture_named(body, &names)` (the checked path,
  line breaks kept), with `names` a `StoredValue` set from the list and
  then from each save's answer; a template's preview is `render_note`.
  The capture editors (`ResizableEditor`, the card and Quick capture)
  pass `mentions=` with `no_vault`; the template's body textarea wires
  its own `MentionPicker` as the Brief's fields do.
- **Links in a task title** (#445): `render_markdown_inline` gathers the
  parser's words outside links and code, and makes a link of each
  `[label](url)` left in them (escaped on the way in; every production
  link title was) and each bare web address
  (`common::node_link::written_links`, `bare_web_urls`: linear, http and
  https only). The stored text is never rewritten and gives every link
  `target="_blank"` through its own sanitizer setting. The sanitizer is
  still the last thing that touches the HTML. A row that navigates on a
  click stands down on a link (`task_row_scaffold::on_a_link`). Links
  look like links through `.task-title` (`TITLE_CLASS`, `input.css`).
- **A mention's link is `MentionName::link_target()`**, never
  `person_id`: after a merge the token's id can be an alias, which is
  no page.
- **Mentions of people** (S9, #360). `common::mention` reads
  `@[label](person:id)` for the API; never scan for `@[` anywhere else.
  - **A mention is shown only where both readers agree it is one**
    (`ui/src/mention.rs`, `with_mentions`): `common::mention::mentions`
    reads a token at that place in the text **as written**, **and** the
    Markdown parser read the same bytes as an inline link, outside an
    image. That is true of one reader's page. Don't build on "every
    reader's Markdown reads the same links": it does not (see "Nothing
    writes a person's current name" below).
  - **The text is scanned for mentions once, as written** (`Token::all`),
    and each one is found again by position after the wiki links are
    written as HTML (`wikilink::Moved`). Never scan the rewritten text:
    it holds other tokens (a wiki link's HTML changes which backticks
    pair), and the API, which decides who is mentioned, reads the text
    as written (fifth review of #362).
    It is replaced among the parsed events: a fixed opening tag, the
    name as a `Text` event (the HTML writer escapes it), a closing tag.
  - **The sanitizer is the last thing that touches rendered HTML.**
    Two designs were tried and must not come back (both reviews of
    #362):
    - HTML for the name put into the Markdown **source**: a token
      inside a writer's own `<a href='https://elsewhere/?q=…'>` carried
      the person's name to that address on a click.
    - HTML put in **after** the sanitizer, at markers in the text: a
      writer forged the markers, and the fill cut through sanitized
      markup, leaving attributes of the writer's choosing on an
      allowed element.
    Anything new that a renderer adds goes in as events, before the
    HTML is written.
  - **The result is checked, not trusted** (`Resolved::intact`; third
    review of #362). Markdown and the HTML parser read a text
    differently: raw HTML can end inside an open attribute
    (`<div><a href='https://elsewhere/?q=`, a blank line), and what
    Markdown writes next is then that attribute's value to the
    sanitizer. No rule about where a token sits lists every such case.
    So every mention written must be in the sanitizer's output as the
    element written for it, as often as written. One that names nobody
    is checked too: its label is a name someone picked, and a page is
    not the same for every reader (a wiki link is an `<a>` for one and
    a `<span>` for another, and inside `<svg>` the HTML parser treats
    them differently). The check reads the output and never changes
    it. Anything else that puts a reader-only secret into rendered
    Markdown needs the same check.
  - **A text that fails the check is shown with its raw HTML as text**
    (`markdown::checked`, `RawHtml::AsText`): nothing of the writer's
    is then HTML, so there is no attribute to fall into; the mentions
    are mentions and the writer's link is no link. Both attempts parse
    **the same text** (wiki links written as HTML; their own tags
    stay, `Moved::wrote`), so Markdown reads the same links in each.
    `checked` never returns an attempt that failed the check; were all
    to fail (none has), it renders nothing.
  - **The check is one pass over the page** (`Resolved::intact`): the
    writer chooses how many different labels a text has, and a search
    of the page for each took a third of a minute on a body of the
    size the API allows. Anything checked per mention must not search
    the whole page per mention.
  - **The element it looks for can't be typed** (`Resolved::mark`;
    fourth review). Each render makes a random class, writes it on
    every mention, and allows it in that render's sanitizer alone
    (`sanitizer_naming`). Without it a writer typed the
    element once per guessed name beside a mention made to fall into
    their link's address, and the right guess made the count come out.
    So rendered markup is `class="mention m-<32 hex>"`: match
    `.mention` to find a mention, never `[class="mention"]` (that is
    exactly a copy a writer typed). Only the look of a link to a person,
    and the test of it, match on the start of the attribute
    (`[class^="mention m-"]`). Never allow a class in the sanitizer
    that a text could know and a check relies on.
  - Test a claim like "never in an attribute" by walking the output's
    attributes (`attribute_values` in the tests) and with the
    fixed-sequence fuzz, not with `contains("href=\"https://evil")`.
  - The sanitizer allows the mention's classes by name (`mention` on
    `a` and `span`, `mention-unresolved` on `span`), so a writer can
    type them and give their own words the plain look of a name, as
    they can make them bold. That is accepted: no name is told by it.
    The look of a link to a person is styled only for an element that
    carries a render's own class and leads to `/people/…`
    (`a[class^="mention m-"][href^="/people/"]` in `input.css`): the
    sanitizer strips every `m-…` but its own render's, so a writer's
    `<a class="mention" href="/people/…">` does not get it.
  - A token inside a link the writer wrote in HTML names nobody
    (`anchors_opened`): it is written with its label, and checked like
    the rest. That is tidiness, not a boundary: it reads tags by eye
    and can be fooled. Don't leave such a token to Markdown as a plain
    link: unchecked, its label fell into the writer's address.
  - `mine` → `<a class="mention" href="/people/{id}">`; otherwise
    `<span class="mention">` with no id in the markup; nobody to name →
    `<span class="mention-unresolved">` with the label. Told apart
    without colour (`input.css`).
  - `render_markdown` and `render_body` take the people to name;
    `render_note` is for notes (no wiki links there). Anything else
    (`render_markdown_plain`: a Brief, a template) shows "@name" with
    no link, because the sanitizer drops the `person:` scheme.
  - **The names come from the API with the text** (`ViewedNode.mentions`,
    `ReaderNote.mentions`, `SavedNote`). Don't add a "resolve these ids"
    call: there is deliberately no such endpoint.
  - **The editor names only who the text came with and who was picked
    in it** (`MentionPicker::set_known`, `names`), never "everyone in
    my registry". A token someone else typed with the id of the
    author's person is not a mention; the preview must not show it as
    one.
  - **Nothing writes a person's current name into a text.** A label is
    the name as it was when the mention was picked; the page shows the
    current one. An "Update" for labels that show an older name was
    built and taken out (2026-11-19). It wrote the name into every
    token the editor's page showed as a mention, and three reviews in
    a row found a text for which one of those was, to another reader
    or after the edit itself, the address of a link: the Markdown
    parser reads a text differently by its length and by which wiki
    links lead somewhere (a link label's limit of 1,000 counted
    characters, a budget for reference links that the text's size
    sets). Before building it again, give the parser one text for
    every reader (a placeholder of fixed shape for each wiki link,
    swapped after the parse), and check the text again after the
    edit. It belongs with the merge tool (S8c).
  - **The picker is `MentionPicker`** (`mention_picker.rs`), one hook
    for the body textarea and `ResizableEditor` (`mentions=` is opt-in:
    notes only). The textarea calls `on_keydown` first and returns if
    it was used.
    - People are offered by `common::mention::picker_match`: a word of
      the name, or the start of an email address. Never by company or
      phone (`"lunch @12"` offered whoever had 12 in a number).
    - Enter and Tab pick only a highlighted option; one is highlighted
      only when a **name** matches what was **typed**. A bare `@`, an
      address-only match, or a list that opened because the cursor
      moved into an `@…` already in the text (`after_click`,
      `on_keyup`; `by_typing` false) needs an arrow key first: Enter at
      the end of a line that ends in `@bob` is a new line. A paste, a
      drop and an undo are not typing either: `after_input` takes the
      event and reads its `inputType` (`common::mention::typed_by`).
      Nor is an edit the picker itself makes (`editing`). Before a
      pick, Enter and Tab check the list is still about where the
      cursor is.
    - Escape closes the list only (it must not reach the editor's
      Escape), and the "couldn't load your People" alert the same way.
      Ctrl/⌘+Enter stays the editor's and closes the list; any other
      key with a modifier is left alone (AltGr types letters, and `@`
      itself, on many keyboards). Shift+Tab leaves the field.
    - A pick is one `insertText` edit by the browser (`edit`), so
      Ctrl+Z undoes it and the box's own `input` handler sets the
      signal. Don't `set_value` a textarea for an edit the user may
      want to undo, and don't replace the whole text for a small
      change: the box's `input` handler then sees the cursor at the
      very end.
    - Offsets from the box (`selectionStart`) count in the box's own
      text (`el.value()`), not in the editor's signal: a text saved
      with CRLF line ends differs until the first keystroke.
    - The registry is read when an `@` starts a mention: at the first
      one, and again at each later one (a person added since, a read
      that failed). Never per keystroke: `reads` is bumped only when
      the `@` is a new one (a signal set to the value it has still
      notifies).
    - The highlight is derived from the list as it is
      (`active_in`): whoever an arrow key moved to, **by person**, else
      the first when a name matches. So it is right when the registry
      arrives after the name was typed, and Enter never picks someone
      who slid into a highlighted row.
    - `on_keyup` follows the cursor on an arrow, Home or End.
    - Option ids are keyed by person, and an `aria-live` line says how
      many people there are and who is highlighted.
    - The list docks under a note's box (`Dock::Below`): above it, the
      Notes page cut it off.
  - **A stale label is never rewritten**, in a body or a note. The
    editor's baseline, Revert, the 412 fingerprints and draft recovery
    all hold "the text as loaded".
- **A bulk action is paced by request** (`task_actions::paced`; S7a):
  a job that is more than one request uses `paced_by` with its cost
  (`FilingJob::requests`). A bulk button checks the card's `busy` before
  it starts, as a row's does.
- **A fix that is two writes saves the copy first and removes the
  original second**, and on a failure reads the report again: the first
  write may have gone through (`Fix::File`, `apply_filing`).
- **The archive notice** (`ArchivedNotice`, `status_picker.rs`) is read
  when Archived is chosen. A failed read says it couldn't check, never
  nothing: silence there reads as "nothing uses it".
- **A node's home is shown and edited in two places that share one
  counter** (2026-11-12): `HomeChip` in the page header and `HomeRow` in
  Connections (`node_home.rs`). `NodeView` owns the counter
  (`home_refresh`) and passes it to both, so a change in one shows in the
  other. A third place that changes a home bumps the same counter.
- **Task states in the UI (S5a, #314).** The state is set in the one
  `TaskEditor` through `StatePicker` (`TaskStatus::PICKABLE`: Open,
  Waiting, Cancelled); Done is only ever the checkbox
  (`task_actions::toggle_done`). The editor sends the state only when it
  was changed there (`TaskEditDraft::take_request`), and shows no picker
  for a done task. Rows say Waiting and Cancelled with
  `state_badge_view`; the Project page's task list also shows a done
  task's day (`completed_badge_view`).
  The draft's state is unlike its other fields: it changes outside the
  editor (the checkbox, another tab). `TaskEditDraft` therefore keeps the
  task's own state (`base_status`), which `EditSession` refreshes with
  `follow` each time it hands the draft out, and sends a state only when
  the picker differs from it (`common::task::changed_state`). Never
  compare against "what Save last sent": a Save that failed would drop
  the state on the retry.
  A new small picker is a `SegmentedRadio` with its own `Segment`s, like
  `PriorityPicker` and `StatePicker`: don't copy the radio-group markup.
  Waiting is cool (`WAITING_TONE`), never warm. My Day's backlog is
  "everything still to do that is not `in_my_day`", not "no focus date";
  of that, a set-aside task (#478) is in the fold below it.
- **Favorites move by one rule** (#473; `favorites_section.rs`):
  `common::favorite::move_favorite(list, id, FavoriteMove)` (Up, Down,
  Top, Bottom), within the favorite's group; the other group keeps its slots.
  The screen changes at once; the full order goes to
  `PATCH /favorites/reorder` one request at a time, the latest last, and
  a failure reads the list again. The list is drawn again after a move,
  so `refocus` puts the keyboard back on the moved row. The controls show
  on hover **and** `group-focus-within`; on a screen with no hover they
  are reached by the keyboard only (owner decision, 2026-12-14: not
  always shown).
- **Page headers & empty states are primitives, not markup.** Top-level views
  use `PageHeader` (`ui/src/components/page_header.rs`) and `EmptyState`
  (`empty_state.rs`) — never a hand-rolled `<h1>` bar or centered-icon block.
  Radius convention: cards `rounded-lg` · popovers `rounded-xl` · modals
  `rounded-2xl`; card row dividers `divide-stone-100 dark:divide-stone-800`.
  See `.claude/patterns/page-scaffold.rs`.
- **Buttons: icon, icon + word, or word (owner rule, 2026-10-26).** One design
  language everywhere:
  1. **Icon only** for actions in page headers, toolbars, rows, cards and
     inline editors: edit, delete, add, inline save ✓ / cancel ✕, copy, link,
     expand/collapse, close. Use `IconButton` (`icon_button.rs`): its `label`
     is the tooltip and the accessible name. Never a text "Edit" next to an
     icon trash can.
  2. **Icon + word** for the commit button of a dialog or form, and for
     call-to-action buttons (Reload, Logout, Load more). The create-node
     dialog's "+ Create" is the model: a lone ✓ next to ✕ is easy to misread
     at the moment of decision.
  3. **Word only** for a dialog's secondary Cancel, segmented tabs and filter
     pills, menu items, and links inside sentences or notices ("Show 3
     more…", Undo).

  A new glyph renders as its raw name until it's in the font subset: run
  `scripts/refresh-icon-font.sh` after adding one, and commit the font,
  the `?v=` stamps and `ui/icon-names.txt` together. An icon name returned
  by a helper must come from a function whose name contains `icon`, so
  the script finds it (ERRORS.md, 2026-11-10).
- **Phone width is a gate** (#262): `e2e/tests/mobile_layout.spec.ts`
  loads the main pages at 375px and fails on sideways scroll. A header row
  that holds a title and controls needs `flex-wrap`, and the title a
  minimum width, or the title is squeezed to a few characters a line.
- **A paged list is filtered and sorted by the server** (#257). The node
  list sends its kind, filters and `NodeSort` in `NodeListQuery`
  (`api::fetch_node_list`) and shows the rows as they come. Filtering or
  sorting a page in the browser orders only what happened to be loaded.
- **Wiki links are read by `common::wikilink` only** (#281, 3.1). The
  renderer (`wikilink.rs::preprocess_wikilinks_moved`) and the excerpts use
  `replace_wikilinks`; don't scan for `[[` in the UI. The editor's `[[`
  autocomplete is the exception: it looks backwards from the cursor.
- **Rendered Markdown keeps only classes the renderers write, by name**
  (2026-11-10): `markdown::sanitizer` allows `wikilink` and `mention`
  on `<a>`, `wikilink-unresolved`, `mention` and `mention-unresolved`
  on `<span>` (and each render's own random class, `sanitizer_naming`)
  through `add_allowed_classes`, and nothing else: the app's own
  stylesheet has classes that cover the screen. A writer can type the
  named ones, so none of them may place or size anything. A renderer
  that needs a new class adds it there, by name.
- **The service worker keeps no files** (security review, 2026-12-03):
  exports and attachment files pass straight through (`isFile` in
  `sw.js`). A new route that answers a file to save joins it.
- **ammonia allows attributes by default that `add_tag_attributes` can't
  take back** (`width`/`height` on `img`): remove them with
  `rm_tag_attributes`, and test the rendered output, not the builder.
- **Typed text goes in a body, never a URL** (2026-12-03): a search,
  filter or picker posts what was typed (`api::search_nodes`,
  `search_people`, `fetch_people(Some(q))`, `lookup_nodes`,
  `fetch_notes_feed`, `dependency_candidates`, `resolve_titles`), and no
  page puts it in its own address. `typed_text.spec.ts` watches the
  requests. A new one uses `post_json`.
- **The service worker never writes** (2026-11-10). Any site can make a
  browser post to an address the worker answers, and the worker's own
  requests carry the session. A share goes to the app as
  `/?capture=1#shared=…`; `layout.rs` reads it into the capture box and
  the person presses Capture. Anything else that arrives from outside
  the app gets the same treatment: shown, then confirmed.
- **Data that outlives a session is keyed or cleared**: logout calls
  `draft::clear_all_drafts` and `draft::clear_device_history`;
  `draft::note_signed_in_subject` clears the history when the person
  changes. A new localStorage key that holds a person's content joins one
  of them. `sw.js` purges cached API answers on a 401 from `/auth/me` and
  on a change of person, and never caches `/api/admin/*`.
- **API tokens** (`api_tokens_view.rs`, #412): the list leads and the
  create form opens from the header ("New token"; tokens are renewed more
  often than made). Active tokens and "Expired and revoked" are two groups. the secret is on the
  page only between the create answer and Done, in one signal of the
  page: never in a draft, storage, a URL, a title or a toast. Done is
  `aria-disabled` until "I've stored this token" is ticked. Revoke,
  Delete record and Revoke all ask with `InlineConfirm`. Expiry says the
  date and `expiry_hint`; `expires_soon` marks it. Nothing about rights
  or scopes is decided in the page beyond `normalize` before sending.
  A note added with a token shows `Note::via_words` beside its date
  (`note-via-token`), as text; the API has already dropped the token's
  name for anyone but the author. A version and a Brief do the same
  (`version-via-token`, `brief-via-token`), and a log line whose
  metadata says `via_token` ends "· via an API token"
  (`activity_lines::action_detail`, `common::activity::made_with_token`).
  Renew (a row's, asked with `InlineConfirm`) hands its secret to the
  page's one `secret` signal through `on_renewed.try_run`: the same
  `Reveal`, scrolled into view. The create form and a renewal share
  `ScopeChoices`, which ticks through `common::api_token::ticked`
  (`nodes:write` brings `projects:close`, which can be unticked; owner
  decision, #481). A renewal sends `scopes` only when they changed.
  `nodes:rename` (#517) and `nodes:publish` are never ticked for anyone
  and are unticked with `nodes:write`.
  An active token's row says what it can't do (`token-cannot`, #485):
  `common::api_token::cant_words`; a new scope adds its
  `Scope::missing_words`.
- **Usage counters** (`ui/src/usage.rs`, `common::usage`): `Layout`
  counts the page on every path change and sends the counts once a
  minute (`SEND_EVERY_MS`) and on `visibilitychange` (hidden) and
  `pagehide`, by `sendBeacon`. An action is counted with
  `crate::usage::did(Action::…)` **after** the call succeeded, in the
  `api/` function itself where it has one caller's meaning (create a
  note, a task, a node…), so every place in the app that does it is
  counted once. Counts live in memory only (never localStorage) and a
  failed send is dropped. **A new page or a new kind of write gets its
  name in the change that adds it** (`Page::of_path`, an `Action`): the
  review, the prep sheet, Vaults, parking, the debrief, "waiting on" and
  decisions went uncounted until 2026-12-21, so the first weeks of the
  readiness work can't be read from the counts. Never count anything a
  person typed, and never
  a path: `visit` takes the pathname and keeps only its route. The Usage
  page's Actions table is `common::usage::actions_side_by_side`: one row
  per action, the app's count beside the tokens' (a dash where no token
  route does it). Don't join or sum counts in the page.
  Above the tables is the report over time (`weeks_chart`, `rhythm_strip`,
  `features_table`), drawn from `common::usage_report` and shown only when
  the answer has `today` and a series. Two series, one colour each in
  every view (`APP_FILL` blue, `TOKEN_FILL` aqua; checked for colour-blind
  separation on both surfaces), always named in words beside the colour,
  and never a warm colour: these are information, not urgency. "Today" is
  the report's, never `local_today()`. A week's group in the chart is the
  hover and focus target (its whole slot), and says itself in the readout
  line under the chart. It puts `api:` names (token calls, counted by the API, #470) in a
  table of their own (`usage-api`).
- **Accessibility basics** (#281):
  - A row or card with `on:click` needs a keyboard way in: make its
    title a real `<button type="button">` (its click bubbles to the row's
    handler, so there is one navigation), or give a non-HTML target
    (an SVG `<g>`, a calendar cell) `tabindex="0"`, a `role`, an
    `aria-label` and an Enter handler.
  - No `opacity-0 group-hover:opacity-100` on a control. Always visible
    and muted.
  - A `<label>` has `for=` and its control the matching `id`; an input
    with only a placeholder gets an `aria-label`.
  - An error that appears after an action has `role="alert"`.
- **`draft::write_edit_draft` returns whether the draft was stored**
  (#281, 1.11). Word any "kept on this device" through `kept_note(kept)`
  in `node_editor.rs`; a full localStorage is a normal case.
- **A request that outlives its component must finish the user's work
  some other way** (#281, 1.6): the editor's image upload settles its
  placeholder in the *saved* text through `settle_closed_upload`, with
  `expected_updated_at`, when its signals are gone.
- **A failed load is `LoadError`, never the empty state** (#281, 1.7;
  `load_error.rs`). Don't write `.and_then(|r| r.ok()).unwrap_or_default()`
  or `.await.unwrap_or_default()` on the data a view's empty state reads:
  match `Some(Err(_))` first and render `<LoadError what=… on_retry=…/>`.
  Defaulting is fine only for a secondary read (a counter, a keyboard
  index) beside a view that shows the error.
- **An action's error is shown, never `let _ =`** (#281). A dropped error
  on revoke, delete or save tells the person it worked. Toast it. After
  the `.await`, use `try_` access.
- **Deleting a node goes through `DeleteConfirmModal` with `details`**
  (#281): `details=node_delete_details(show, ids)` loads the counts of
  what goes with the node and keeps Delete off until they are shown.
  `DeleteDetails::Counted.warning` (S7a) is the preview's "still used
  as a source" line: shown apart from the losses, and never a block. A new
  place that deletes nodes must pass it; never call `api::delete_node`
  behind a bare confirm.
- **Context newtypes** to prevent collisions:
  `#[derive(Clone, Copy)] struct ShowCapture(pub RwSignal<bool>);` (see `ui/src/app.rs`).
- **Required context = `expect_context::<T>()`, never `use_context::<T>().expect(..)`.**
  A missing provider is a build-time wiring bug, not a runtime/data failure, so the
  blessed Leptos helper is the sanctioned exception to the zero-panic lint
  (`clippy::expect_used`) — it reads as intent and keeps the lint strict for genuine
  `.unwrap()`/`.expect()` on fallible values. For a context that may legitimately be
  absent, use `use_context::<T>().unwrap_or_else(|| …)` instead (real example:
  `ui/src/components/node_list.rs`, `tag_filter`).

## SVG & Tailwind

- SVG z-order = DOM order. Use `style="..."` for hyphenated attrs (`stroke-width`,
  `stroke-linecap`, …), **not** `attr:`.
- Tailwind v4 `group-hover` is unreliable — use an always-visible muted element plus a
  `:hover` color change instead.

## Domain field access

- `MyDayTask` fields are reached through the nested task (serde `flatten`):
  `my_day_task.task.node_id`.
