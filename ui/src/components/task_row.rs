//! Shared task-row component for the My Day Kanban (v2.6.0+).
//!
//! Renders one task as a row with consistent visual hierarchy:
//! checkbox · project chip · title · priority dot · due-date label · actions.
//! Drives both zones of the My Day Kanban (today + backlog) via a single
//! `KanbanZone` enum that swaps which "zone-swap" button is shown.
//!
//! `focus_date` is binary at the *write* boundary — committing a task to My
//! Day stamps it with today's date; removing clears it.  All focus mutations
//! on this row go through `PATCH /api/tasks/:id` setting `focus_date` to
//! `Some(today)` or `Some(None)` (= clear).  At the *read* boundary the Today
//! zone is sticky: any task whose `focus_date` is on-or-before today stays in
//! My Day until it is completed or removed — it never auto-drops at midnight.
//!
//! ## Click + drag (v2.6.2)
//!
//! Two ways to interact with the row body:
//! * **Click** the row body (anywhere outside the action buttons or the
//!   inline edit form) → navigate to the parent node, scrolled and
//!   briefly highlighted on the task.  Action buttons call
//!   `stopPropagation()` so they never trigger the row-click.
//! * **Drag** the row body → HTML5 native drag.  `dataTransfer` carries
//!   the task id; the destination zone fires the same PATCH the tap
//!   button would.  Mousedown-then-move triggers drag; mousedown-then-up
//!   triggers click — they don't conflict in practice.
//!
//! ## Inline edit (v2.6.2)
//!
//! The pencil button toggles an inline edit form (title, priority,
//! due_date, state).  No `focus_date` field — that's binary, owned
//! by the zone-swap button.  Save persists via PATCH; Esc cancels.
//!
//! Keyboard triage (Phase 5 / v2.7.0) will plug in here without
//! restructuring.

use common::id::TaskId;
use common::task::{Task, UpdateTaskRequest};
#[allow(unused_imports)]
use common::when::{Date, Strf};
use leptos::prelude::*;
use leptos_router::hooks::use_navigate;

use crate::components::task_actions::{
    PatchOpts, RowSignals, TaskCtx, TaskEditDraft, delete_with_undo, patch_task, toggle_done,
};
use crate::components::task_common::status_done;
use crate::components::task_row_scaffold::{
    CopyTaskButton, TITLE_CLASS, TaskCheckbox, TaskEditor, TaskRowBody, blocked_badge_view,
    decision_badge_view, due_badge_view, priority_dot_view, quiet_project_badge_view,
    state_badge_view, waiting_badge_view,
};
use crate::components::toast::ToastState;

/// Which zone of the Kanban this row currently lives in.  Determines which
/// zone-swap button (× Remove vs ☀ Add) is shown and the colour of the
/// row's left border accent.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum KanbanZone {
    /// `focus_date` is set and on-or-before today — row in the upper "today"
    /// zone.  Sticky: a task committed to My Day stays here across days until
    /// it is completed or removed (focus_date cleared).
    Today,
    /// No `focus_date`, or a `focus_date` in the future — row in the lower
    /// backlog zone.
    Backlog,
}

/// Newtype for the keyboard cursor: which task row is currently focused
/// for keyboard shortcuts.  Provided as a context by `MyDayView`; rows
/// read it to render a focus ring.  Also written by the row's own click
/// handler so mouse and keyboard share one source of truth.
#[derive(Clone, Copy)]
pub struct FocusedTaskId(pub RwSignal<Option<TaskId>>);

/// Newtype for the inline-edit cursor: which task row is currently in
/// edit mode.  Provided as a context by `MyDayView`; rows watch it to
/// open / close their inline edit form.  Letting an external signal
/// drive editing means the keyboard `e` shortcut and the pencil button
/// share one mechanism.
#[derive(Clone, Copy)]
pub struct EditingTaskId(pub RwSignal<Option<TaskId>>);

/// The draft of the one task being edited in a list, owned by the list
/// (#250). A list re-renders every row when it refetches (☀ on any task,
/// ticking one, a quick capture), and a row's own draft died with it: the
/// panel's editor closed and lost its text, My Day's reverted to the saved
/// task. A task can also move between My Day's zones mid-edit, two lists
/// that reload apart. So the draft lives here, its signals created under
/// the list's owner, and every row showing that task edits the same one.
///
/// Opening an editor (`open`) starts from the saved task; the draft then
/// lives until another task's editor opens or the list goes away, so
/// Escape's "Edit discarded · Undo" can still put the text back.
#[derive(Clone, Copy)]
pub struct EditSession {
    owner: StoredValue<Option<Owner>>,
    current: StoredValue<Option<(TaskId, TaskEditDraft)>>,
    editing: RwSignal<Option<TaskId>>,
}

impl EditSession {
    /// Provide the session for a list whose open editor is `editing`.
    ///
    /// The drafts get their own child owner. Storing the view's own owner
    /// here instead made a cycle (a value it owns holding it strongly): the
    /// page was never cleaned up, and My Day's key handler kept acting on
    /// other pages (review of #250).
    pub fn provide(editing: RwSignal<Option<TaskId>>) {
        provide_context(EditSession {
            owner: StoredValue::new(Owner::current().map(|_| Owner::new())),
            current: StoredValue::new(None),
            editing,
        });
    }

    /// Open `task`'s editor on its saved values (the pencil, `e`, Edit).
    /// A changed draft of the same task is kept: clicking Edit again on the
    /// open editor, or after a failed Save, must not throw the text away
    /// (`TaskEditDraft::worth_keeping`).
    pub fn open(&self, task: &Task) {
        let keep = match self.current.try_get_value().flatten() {
            Some((id, draft)) if id == task.id => {
                // The task's state may have moved while the draft waited
                // (a tick, an untick, its own save landing).
                draft.follow(task);
                draft.worth_keeping(task)
            }
            _ => false,
        };
        if !keep {
            self.replace(task);
        }
        self.editing.set(Some(task.id));
    }

    /// The draft `task`'s editor shows: the session's, or a fresh one if the
    /// editor was opened another way (an Undo reopening it).
    pub fn draft(&self, task: &Task) -> TaskEditDraft {
        match self.current.try_get_value().flatten() {
            Some((id, draft)) if id == task.id => {
                draft.follow(task);
                draft
            }
            _ => self.replace(task),
        }
    }

    fn replace(&self, task: &Task) -> TaskEditDraft {
        let draft = match self.owner.try_get_value().flatten() {
            Some(owner) => owner.with(|| TaskEditDraft::from_task(task)),
            None => TaskEditDraft::from_task(task),
        };
        if let Some(Some((_, old))) = self.current.try_get_value() {
            old.dispose();
        }
        self.current.try_set_value(Some((task.id, draft)));
        draft
    }
}

/// The caller's saved editor prefs (heights, note collapse), fetched once
/// for a page and shared by its panels. The node page's task and note
/// panels each fetched them (performance P1 #2). A page with more than one
/// reader calls `provide`; `with` falls back to its own fetch where no page
/// did (My Day reads them once anyway).
#[derive(Clone, Copy)]
pub struct EditorPrefs(RwSignal<Option<Vec<common::editor_pref::EditorPref>>>);

impl EditorPrefs {
    pub fn provide() {
        let prefs = RwSignal::new(None);
        provide_context(EditorPrefs(prefs));
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(p) = crate::api::fetch_editor_prefs().await {
                prefs.try_set(Some(p));
            }
        });
    }

    /// Run `apply` with the prefs once they're loaded: the page's shared
    /// fetch if there is one, or a fetch of its own.
    pub fn with(apply: impl Fn(&[common::editor_pref::EditorPref]) + 'static) {
        match use_context::<EditorPrefs>() {
            Some(EditorPrefs(prefs)) => {
                Effect::new(move |_| prefs.with(|p| p.as_deref().map(&apply)));
            }
            None => wasm_bindgen_futures::spawn_local(async move {
                if let Ok(p) = crate::api::fetch_editor_prefs().await {
                    apply(&p);
                }
            }),
        }
    }
}

/// Fetches the editor prefs once for everything inside it: the node page
/// wraps its task and note panels in it, once per node it shows, so each
/// node load reads fresh prefs, as each panel's own fetch did.
#[component]
pub fn EditorPrefsScope(children: Children) -> impl IntoView {
    EditorPrefs::provide();
    children()
}

/// Saved per-task inline-edit heights (px), keyed by task id. Provided as a
/// context by the surrounding view so each row can open its editor at the
/// previously-saved size.
#[derive(Clone, Copy)]
pub struct TaskEditorHeights(pub RwSignal<std::collections::HashMap<uuid::Uuid, i32>>);

impl TaskEditorHeights {
    /// Provide the map to this view's rows, filled from the saved editor
    /// prefs. (My Day, the former Inbox and the node panel each had a copy.)
    pub fn provide() {
        let heights = RwSignal::new(std::collections::HashMap::new());
        provide_context(TaskEditorHeights(heights));
        EditorPrefs::with(move |prefs| {
            heights.try_set(
                prefs
                    .iter()
                    .filter(|p| p.entity_kind == "task")
                    .filter_map(|p| p.height.map(|h| (p.entity_id, h)))
                    .collect(),
            );
        });
    }

    /// The saved height for an editor that is opening now (untracked).
    pub fn saved(task_id: TaskId) -> Option<i32> {
        use_context::<TaskEditorHeights>()
            .and_then(|c| c.0.get_untracked().get(&task_id.0).copied())
    }

    /// The editor's `on_resize`: remember the height here — reopening the
    /// editor used to snap back to the height loaded at page start — and
    /// persist it.
    pub fn on_resize(task_id: TaskId) -> Callback<i32> {
        let heights = use_context::<TaskEditorHeights>();
        Callback::new(move |h: i32| {
            if let Some(c) = heights {
                c.0.update(|m| {
                    m.insert(task_id.0, h);
                });
            }
            wasm_bindgen_futures::spawn_local(async move {
                // Best-effort: losing a height pref is cosmetic.
                let _ = crate::api::set_editor_pref("task", task_id.0, h).await;
            });
        })
    }
}

#[component]
pub fn KanbanTaskRow(
    task: Task,
    /// Pre-resolved parent node title; `None` for a node the caller can
    /// no longer see (#230), which the chip then says
    /// (`common::task::TaskParent`).
    node_title: Option<String>,
    /// The declared state of the task's Project (S6a), `None` for a task
    /// on a node that is not a Project (older data). A parked or closed project keeps its tasks out of
    /// Today's carry-over and Overdue; the row then says why it is in the
    /// Backlog.
    project_state: Option<common::project_state::ProjectState>,
    /// How many tasks it still waits for, among those the reader sees
    /// (S5d). The row says "Blocked"; its place in the lists is unchanged.
    blocked_by: u32,
    today: Date,
    zone: KanbanZone,
    refresh: RwSignal<u32>,
    /// Who the title names, for this reader (#426).
    #[prop(optional)]
    mentions: Vec<common::mention::MentionName>,
    /// Who a Waiting task waits on and since when, for this reader (#455).
    #[prop(optional_no_strip)]
    waiting: Option<common::task_waiting::Waiting>,
) -> impl IntoView {
    let waiting = StoredValue::new(waiting);
    let names = RwSignal::new(mentions);
    // The row's own count, kept current by the editor's dependencies
    // section; the list's next load brings the server's.
    let blocked_by = RwSignal::new(blocked_by);
    let task_id = task.id;
    let node_id = task.node_id;
    let priority = task.priority.clone();
    let due = task.due_date;
    // Asks its person for a decision since then (#467).
    let decision = task.decision_since;
    let focus = task.focus_date;
    // #230: a node the caller can no longer see has no title: say so,
    // rather than show a stale one.
    let parent_kind = common::task::TaskParent::of(node_title);
    let parent = parent_kind.label().to_string();
    let node_icon = parent_kind.icon();
    let parent_reachable = parent_kind.is_reachable();
    let has_node = matches!(parent_kind, common::task::TaskParent::Node(_));
    // Only a visible Project is amber. An unavailable node is a fact, not
    // urgency: stone.
    let (chip_icon_class, chip_text_class) = if has_node {
        (
            "material-symbols-outlined text-amber-600 dark:text-amber-500",
            "font-semibold uppercase tracking-wide text-amber-700 dark:text-amber-400 \
             truncate max-w-[12rem]",
        )
    } else {
        (
            "material-symbols-outlined text-stone-400 dark:text-stone-500",
            "font-semibold uppercase tracking-wide text-stone-500 dark:text-stone-400 \
             truncate max-w-[12rem]",
        )
    };
    let row_title = match parent_kind {
        common::task::TaskParent::Node(_) => "Click to open the task in its parent node",
        common::task::TaskParent::Unavailable => {
            "You no longer have access to this task\u{2019}s node"
        }
    };

    // Display state — title shows the latest known value (may be edited).
    let title_sig = RwSignal::new(task.title.clone());

    // Status flips locally on toggle; PATCH happens in the background.
    let status_sig = RwSignal::new(task.status.clone());

    // Keyboard-focus + edit cursors come from MyDayView via context.
    // Optional because KanbanTaskRow could in principle be used outside
    // a Kanban (no consumer today, but the type is reusable).  When the
    // contexts aren't provided we fall back to local-only signals so
    // mouse-driven UX still works. The `EditSession` (the draft) is
    // required: MyDayView provides it (#250).
    let focused_ctx: Option<FocusedTaskId> = use_context();
    let editing_ctx: Option<EditingTaskId> = use_context();
    let editing_local: RwSignal<Option<TaskId>> = RwSignal::new(None);
    let editing_id_sig: RwSignal<Option<TaskId>> =
        editing_ctx.map(|e| e.0).unwrap_or(editing_local);
    // Derived: is *this* row currently focused / editing?
    let is_focused = move || {
        focused_ctx
            .map(|f| f.0.get() == Some(task_id))
            .unwrap_or(false)
    };
    let is_editing = move || editing_id_sig.get() == Some(task_id);

    // Inline edit form state: the list's draft for this task (#250), so it
    // outlives a rebuild of this row or a move to the other zone.
    let session = expect_context::<EditSession>();
    let saved_task = StoredValue::new(task.clone());

    let busy = RwSignal::new(false);
    let navigate = StoredValue::new(use_navigate());
    // Captured at setup for the undo closure, which outlives this row.
    let toast_state = use_context::<ToastState>();

    // Carry-over context: a row whose focus_date is strictly before today was
    // committed to My Day on a previous day and never finished.  Such tasks
    // now stay in the Today zone (sticky My Day) rather than dropping to the
    // backlog, so surface the "carried from May 2" hint in either zone.
    // Only a task that is carried: one that still asks for attention. A
    // waiting task focused on an earlier day sits in the backlog (S5a), and
    // so does a task of a parked or closed project (S6a); "keep on today?"
    // is not a question to ask of either.
    let carryover_from: Option<Date> = focus
        .filter(|&d| d < today)
        .filter(|_| task.asks_for_attention(project_state));
    // Why an open task is not carried over or listed as overdue.
    let quiet_project = project_state.filter(|s| !s.asks_for_attention());

    // ── Mutations ─────────────────────────────────────────────────────

    let patch_focus = move |new_focus: Option<Date>, success_msg: &'static str| {
        patch_task(
            task_id,
            UpdateTaskRequest {
                focus_date: Some(new_focus),
                ..Default::default()
            },
            PatchOpts {
                busy: Some(busy),
                ok_toast: Some(success_msg),
                refresh: Some(refresh),
                ..Default::default()
            },
            |_| {},
        );
    };

    let on_toggle_done = move |ev: web_sys::MouseEvent| {
        toggle_done(
            task_id,
            status_sig.get_untracked(),
            focus,
            project_state,
            Some(RowSignals {
                status: status_sig,
                busy,
            }),
            TaskCtx {
                today,
                refresh,
                toast_state,
            },
            Some(&ev),
        );
    };

    let on_delete = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        delete_with_undo(
            task_id,
            Some(busy),
            TaskCtx {
                today,
                refresh,
                toast_state,
            },
            || {},
        );
    };

    let on_pencil = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        // Opens on the saved values (an abandoned edit of priority or due
        // date used to survive).
        saved_task.with_value(|t| session.open(t));
    };

    let on_save = move |req: UpdateTaskRequest| {
        let prev_title = title_sig.get_untracked();
        title_sig.set(req.title.clone().unwrap_or_default());
        patch_task(
            task_id,
            req,
            PatchOpts {
                busy: Some(busy),
                ok_toast: Some("Saved"),
                err_prefix: "Save failed",
                refresh: Some(refresh),
            },
            // Roll back the optimistic title if the save failed.
            move |ok| {
                if !ok {
                    title_sig.set(prev_title);
                }
            },
        );
    };
    // ── Row click → focus + navigate to parent ───────────────────────
    let on_row_click = move |ev: web_sys::MouseEvent| {
        // Don't navigate while editing — clicks inside the edit form
        // would otherwise jump the user away mid-typing.
        if editing_id_sig.get_untracked() == Some(task_id) {
            return;
        }
        // A link in the title (an address, a person, #445) is its own
        // click: the row must not also take the reader to the project.
        if crate::components::task_row_scaffold::on_a_link(&ev) {
            return;
        }
        // Mouse and keyboard share one focus cursor — clicking a row
        // moves the keyboard focus to it as well.
        if let Some(f) = focused_ctx {
            f.0.set(Some(task_id));
        }
        if !parent_reachable {
            return;
        }
        let target = crate::components::task_common::task_href(task_id.0, node_id.0);
        navigate.get_value()(&target, Default::default());
    };

    // ── Drag (desktop only — touch never fires HTML5 dragstart) ──────
    let on_dragstart = move |ev: web_sys::DragEvent| {
        if let Some(dt) = ev.data_transfer() {
            dt.set_effect_allowed("move");
            let _ = dt.set_data("text/plain", &task_id.0.to_string());
        }
    };

    // ── Render ────────────────────────────────────────────────────────

    let zone_accent = match zone {
        KanbanZone::Today => "border-l-2 border-amber-400",
        KanbanZone::Backlog => "border-l-2 border-stone-200 dark:border-stone-700",
    };

    // Static class string (no move closure) — keeps Tailwind from
    // re-evaluating the class list on every status change, which was
    // leaving transient hover/border artifacts when the cursor swept the
    // list quickly.  Dynamic state lives in the inline `style=move ||`
    // (opacity for done tasks, focus ring for keyboard cursor) where
    // Leptos diffs cleanly.
    let row_class = format!(
        "group flex items-start gap-2 py-2 px-3 rounded-r-lg \
         hover:bg-stone-50 dark:hover:bg-stone-800/50 \
         cursor-pointer {zone_accent}"
    );
    view! {
        <div
            draggable="true"
            on:dragstart=on_dragstart
            on:click=on_row_click
            class=row_class
            style=move || {
                let mut s = String::new();
                if status_done(&status_sig.get()) { s.push_str("opacity:0.5;"); }
                if is_focused() {
                    // Inner amber ring; sits inside the row so it
                    // doesn't add layout (no offset) and reads as
                    // "the keyboard is here" without competing with
                    // the zone's left-border accent.
                    s.push_str("box-shadow:inset 0 0 0 2px #f59e0b;background-color:rgba(245,158,11,0.04);");
                }
                s
            }
            data-task-id=task_id.0.to_string()
            title=row_title
        >
            // Checkbox — toggles Open ↔ Done
            <TaskCheckbox
                done=Signal::derive(move || status_done(&status_sig.get()))
                on_toggle=on_toggle_done
            />

            // Body — title first, supporting meta below, OR inline edit form
            <div class="flex-1 min-w-0">
                {move || if is_editing() {
                    // ── Inline edit form (shared TaskEditor, #132) ───
                    let draft = saved_task.with_value(|t| session.draft(t));
                    view! {
                        <div class="mt-1">
                            <TaskEditor
                                draft=draft
                                task_id=task_id
                                node_id=node_id
                                blocked_by=blocked_by
                                due=due
                                on_save=on_save
                                close=Callback::new(move |()| editing_id_sig.set(None))
                                reopen=std::sync::Arc::new(move || {
                                    editing_id_sig.try_set(Some(task_id));
                                })
                                names=names
                            />
                        </div>
                    }.into_any()
                } else {
                    // ── Display: title first, meta second ────────────
                    // Geometry comes from the shared TaskRowBody scaffold;
                    // this branch only supplies the content.
                    let parent_disp = parent.clone();
                    let title_line = view! {
                        {priority_dot_view(&priority)}
                        <span class=TITLE_CLASS
                              style=move || if status_done(&status_sig.get()) {
                                  "text-decoration:line-through;"
                              } else { "" }
                        >{move || crate::mention::title_view(&title_sig.get(), &names.get())}</span>
                    }
                    .into_any();
                    let meta_line = view! {
                        // Parent-node chip — amber, matching the zone
                        // accent / priority dots / focus flash.
                        <span class="inline-flex items-center gap-1 min-w-0">
                            <span class=chip_icon_class aria-hidden="true"
                                  style="font-size:13px;">{node_icon}</span>
                            <span class=chip_text_class>
                                {parent_disp}
                            </span>
                        </span>
                        {due.map(|d| {
                            let overdue = common::task::is_overdue(
                                &status_sig.get_untracked(),
                                Some(d),
                                today,
                            );
                            due_badge_view(d, overdue)
                        })}
                        // Waiting or Cancelled, said in words (S5a).
                        {move || state_badge_view(&status_sig.get())}
                        // Who it waits on, while it still waits (#455).
                        {move || (status_sig.get() == common::task::TaskStatus::Waiting)
                            .then(|| waiting.with_value(|w| w.as_ref().map(|w| waiting_badge_view(w, today))))
                            .flatten()}
                        // Asks for a decision (#467), while it is Open.
                        {move || (status_sig.get() == common::task::TaskStatus::Open)
                            .then(|| decision.map(|d| decision_badge_view(d, today)))
                            .flatten()}
                        // Still waits for another task (S5d). Not on a
                        // finished one.
                        {move || {
                            common::task_dependency::is_blocked(&status_sig.get(), blocked_by.get())
                                .then(|| blocked_badge_view(blocked_by.get()))
                        }}
                        // Its project is parked or closed (S6a).
                        {quiet_project.map(quiet_project_badge_view)}
                        // Carryover badge: the date IS the question; ✓
                        // keeps it on today. "No" is the existing ✕
                        // (remove from today) in the action cluster.
                        {carryover_from.map(|d| {
                                let label = d.strf("%b %-d").to_string();
                                let title_attr = format!("Was focused on {label} — keep with ✓, or remove with ✕");
                                view! {
                                    <span class="inline-flex items-center gap-1 pl-1.5 pr-0.5 rounded-full \
                                                 bg-amber-100 dark:bg-amber-950/50 \
                                                 text-amber-700 dark:text-amber-400 flex-shrink-0"
                                          data-testid="carryover-prompt"
                                          title=title_attr>
                                        "carried " {label}
                                        <button
                                            type="button"
                                            class="material-symbols-outlined rounded-full \
                                                   hover:bg-amber-200 dark:hover:bg-amber-900 \
                                                   transition-colors cursor-pointer \
                                                   disabled:opacity-50"
                                            style="font-size:14px;padding:1px;"
                                            prop:disabled=move || busy.get()
                                            aria-label="Keep on today"
                                            title="Keep on today (re-stamps the focus date)"
                                            on:click=move |ev: web_sys::MouseEvent| {
                                                ev.stop_propagation();
                                                patch_focus(Some(today), "Kept for today");
                                            }
                                        >"check"</button>
                                    </span>
                                }
                            })}
                    }
                    .into_any();
                    view! { <TaskRowBody title_line=title_line meta_line=meta_line/> }
                        .into_any()
                }}
            </div>

            // Actions — always visible, never trigger row navigation. Except
            // at phone width while the row is being edited: beside them the
            // editor was about 150px wide, too narrow for its pickers, and
            // the editor has its own Save and Cancel.
            <div class=move || if is_editing() {
                "hidden sm:flex items-center gap-0.5 flex-shrink-0"
            } else {
                "flex items-center gap-0.5 flex-shrink-0"
            }>
                {match zone {
                    KanbanZone::Today => view! {
                        <button
                            type="button"
                            class="p-1 rounded text-amber-500 hover:text-amber-700 \
                                   hover:bg-amber-50 dark:hover:bg-amber-950/40 \
                                   transition-colors cursor-pointer disabled:opacity-50"
                            prop:disabled=move || busy.get()
                            on:click=move |ev: web_sys::MouseEvent| {
                                ev.stop_propagation();
                                patch_focus(None, "Removed from today");
                            }
                            title="Remove from today (back to backlog)"
                        >
                            <span aria-hidden="true" class="material-symbols-outlined" style="font-size:16px;">"close"</span>
                        </button>
                    }.into_any(),
                    KanbanZone::Backlog => view! {
                        <button
                            type="button"
                            class="p-1 rounded text-stone-400 hover:text-amber-600 \
                                   hover:bg-amber-50 dark:hover:bg-amber-950/40 \
                                   transition-colors cursor-pointer disabled:opacity-50"
                            prop:disabled=move || busy.get()
                            on:click=move |ev: web_sys::MouseEvent| {
                                ev.stop_propagation();
                                patch_focus(Some(today), "Added to today");
                            }
                            title="Add to today"
                        >
                            <span aria-hidden="true" class="material-symbols-outlined" style="font-size:16px;">"wb_sunny"</span>
                        </button>
                    }.into_any(),
                }}
                <CopyTaskButton title=title_sig/>
                <button
                    type="button"
                    class="p-1 rounded text-stone-300 dark:text-stone-600 \
                           hover:text-stone-700 dark:hover:text-stone-200 \
                           transition-colors cursor-pointer"
                    on:click=on_pencil
                    title="Edit task"
                >
                    <span aria-hidden="true" class="material-symbols-outlined" style="font-size:16px;">"edit"</span>
                </button>
                <button
                    type="button"
                    class="p-1 rounded text-stone-300 dark:text-stone-600 \
                           hover:text-red-500 transition-colors cursor-pointer \
                           disabled:opacity-50"
                    prop:disabled=move || busy.get()
                    on:click=on_delete
                    title="Delete task"
                >
                    <span aria-hidden="true" class="material-symbols-outlined" style="font-size:16px;">"delete"</span>
                </button>
            </div>
        </div>
    }
}
