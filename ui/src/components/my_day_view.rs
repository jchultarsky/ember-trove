//! My Day — two-zone vertical Kanban (v2.6.0+) with keyboard triage (v2.7.0).
//!
//! Top zone:  tasks with `focus_date` set and on-or-before today — "what I'm
//!            doing today".  Sticky: once committed to My Day a task stays
//!            here until completed or removed; it never auto-drops at midnight.
//! Bottom:    every open task with no `focus_date` (or a future one) — the
//!            "everything else" backlog.
//!
//! ## Mouse + touch
//!
//! Tap the ☀ "Add to today" button (in backlog) or × "Remove from today"
//! button (in today) on any row.  Drag the row body across the divider
//! (desktop only — touch never fires HTML5 dragstart).  Both paths run
//! the same `PATCH /api/tasks/:id`.
//!
//! ## Keyboard (v2.7.0)
//!
//! Global keydown handler attached while this view is mounted.  Skipped
//! when an `<input>`, `<textarea>`, `<select>`, `[contenteditable]`, or
//! a `<button>` has focus, so typing in the inline edit form, or
//! tabbing to action buttons, never triggers a shortcut.
//!
//!   `j` / `↓`   focus next row (across both zones, in display order)
//!   `k` / `↑`   focus previous row
//!   `Enter`     open the focused task in its parent node
//!   `Space`     toggle done on the focused task
//!   `t`         toggle the focused task between Today and Backlog
//!   `e`         open inline edit on the focused task
//!   `d`         delete the focused task
//!
//! `s` (snooze) is intentionally absent — `focus_date` is binary in this
//! model (today | None), so "snooze" is the same gesture as "remove from
//! today" (the `t` toggle from the Today zone).
//!
//! ## Carry-over
//!
//! Tasks committed to a previous day that aren't done stay in the Today
//! zone (sticky My Day) with a small "carried from May 2" badge (rendered
//! by `KanbanTaskRow`) so the user sees how long they've lingered.  They
//! leave My Day only when completed or tapped/dragged back to the backlog.

use common::id::TaskId;
use common::task::{MyDayTask, UpdateTaskRequest};
#[allow(unused_imports)]
use common::when::{Date, Strf};
use leptos::wasm_bindgen::JsCast;
use leptos::{ev, prelude::*};
use leptos_router::hooks::use_navigate;

use crate::app::TaskRefresh;
use crate::components::load_error::LoadError;
use crate::components::page_header::PageHeader;
use crate::components::task_actions::{
    PatchOpts, TaskCtx, delete_with_undo, patch_task, toggle_done,
};
use crate::components::task_common::status_done;
use crate::components::task_row::{
    EditingTaskId, FocusedTaskId, KanbanTaskRow, KanbanZone, TaskEditorHeights,
};
use crate::components::toast::ToastState;

#[component]
pub fn MyDayView() -> impl IntoView {
    let task_refresh = expect_context::<TaskRefresh>().0;
    // Captured at setup for the undo closure, which outlives the deleted row.
    let toast_state = use_context::<ToastState>();

    let today = crate::components::format_helpers::local_today();
    let date_label = today.strf("%A, %B %-d").to_string();

    // Two parallel resources — server already filters status, so the
    // client just bins by focus_date.
    let today_tasks = LocalResource::new(move || {
        let _ = task_refresh.get();
        async move { crate::api::fetch_my_day(today).await }
    });
    let all_open = LocalResource::new(move || {
        let _ = task_refresh.get();
        async move { crate::api::list_open_tasks().await }
    });

    // ── Keyboard cursor + edit cursor (provided to all KanbanTaskRow's) ─
    let focused_id: RwSignal<Option<TaskId>> = RwSignal::new(None);
    let editing_id: RwSignal<Option<TaskId>> = RwSignal::new(None);
    provide_context(FocusedTaskId(focused_id));
    provide_context(EditingTaskId(editing_id));
    // The open editor's draft belongs to the view, not the row (#250).
    crate::components::task_row::EditSession::provide(editing_id);
    let session = expect_context::<crate::components::task_row::EditSession>();

    // Saved inline-editor heights for the rows.
    TaskEditorHeights::provide();

    // ── Flat task list in display order — fed to the keyboard handler.
    // Today zone first, backlog second.  Updated whenever either
    // resource changes.  Stored in a separate signal (vs derived from
    // resources every keypress) so the keydown handler can read it
    // untracked without touching the reactive graph.
    // Overdue section fold state — expanded by default, session-local.
    let show_overdue = RwSignal::new(true);
    // The fold of tasks on parked or closed projects (#478): closed by
    // default (owner decision, 2026-12-14), session-local.
    let show_set_aside = RwSignal::new(false);

    let flat_tasks: RwSignal<Vec<MyDayTask>> = RwSignal::new(Vec::new());
    Effect::new(move |_| {
        let today_raw = today_tasks.get().and_then(|r| r.ok()).unwrap_or_default();
        let all_raw = all_open.get().and_then(|r| r.ok()).unwrap_or_default();
        // Decisions first (#467): pinned there and in no other zone.
        let decisions: Vec<MyDayTask> = all_raw
            .iter()
            .filter(|t| t.asks_for_decision())
            .cloned()
            .collect();
        let pinned = |t: &MyDayTask| decisions.iter().any(|d| d.task.id == t.task.id);
        // One rule decides both zones (`MyDayTask::in_my_day`): the two
        // feeds are fetched apart, and a zone that trusted its own feed
        // could show a task the other zone shows too, or neither does.
        let today_zone: Vec<MyDayTask> = today_raw
            .into_iter()
            .filter(|t| t.in_my_day(today) && !pinned(t))
            .collect();
        let backlog_zone: Vec<MyDayTask> = all_raw
            .into_iter()
            // Everything still to do that isn't in today's zone. Not "no
            // focus date": a waiting task focused on an earlier day is
            // here, not carried over and not lost (S5a).
            .filter(|t| !t.in_my_day(today) && !pinned(t))
            .collect();
        // Mirror the display order: today → overdue (only while the section
        // is expanded — j/k must not focus hidden rows) → upcoming.
        let (overdue, upcoming) =
            crate::components::task_common::partition_overdue(backlog_zone, today);
        // Set aside (#478): only in j/k's order while their fold is open.
        let (set_aside, upcoming): (Vec<MyDayTask>, Vec<MyDayTask>) =
            upcoming.into_iter().partition(MyDayTask::set_aside);
        let mut flat = decisions.clone();
        flat.extend(today_zone);
        if show_overdue.get() {
            flat.extend(overdue);
        }
        flat.extend(upcoming);
        if show_set_aside.get() {
            flat.extend(set_aside);
        }
        // Drop the focus cursor if it now points at a task that
        // disappeared (deleted, completed, etc.) — k/j start from the
        // top next time.
        if let Some(fid) = focused_id.get_untracked()
            && !flat.iter().any(|t| t.task.id == fid)
        {
            focused_id.set(None);
        }
        flat_tasks.set(flat);
    });

    let navigate = StoredValue::new(use_navigate());

    // ── Window keydown handler ─────────────────────────────────────────
    // The returned handle must be removed explicitly on cleanup: dropping
    // it does NOT detach the listener (v2.21.0 regression hunt — a zombie
    // listener from an unmounted MyDayView reads disposed signals on the
    // next keypress, panics, and poisons all WASM event dispatch).
    let key_handle = window_event_listener(ev::keydown, move |ev| {
        // Modifier keys are reserved for app-level shortcuts (Cmd-K
        // arrives in v2.8.0) — never consume them here.
        if ev.ctrl_key() || ev.meta_key() || ev.alt_key() {
            return;
        }

        // Skip when typing — input, textarea, select, button, or anything
        // contenteditable (so e.g. Enter on a focused tap-button doesn't also
        // trigger the row Enter shortcut). Shared guard: crate::keyboard.
        if crate::keyboard::active_element_is_editable() {
            return;
        }
        // Nor while a task's editor is open: it has its own keys, and
        // focus can sit on something in it that isn't a field (a link,
        // or nothing at all after a control is removed). `d` must not
        // delete the cursor's task from there.
        if editing_id.get_untracked().is_some() {
            return;
        }

        let flat = flat_tasks.get_untracked();
        if flat.is_empty() {
            return;
        }
        let cur_idx = focused_id
            .get_untracked()
            .and_then(|id| flat.iter().position(|t| t.task.id == id));

        match ev.key().as_str() {
            "j" | "ArrowDown" => {
                ev.prevent_default();
                let next = cur_idx.map_or(0, |i| (i + 1).min(flat.len() - 1));
                let id = flat[next].task.id;
                focused_id.set(Some(id));
                scroll_focused_into_view(id);
            }
            "k" | "ArrowUp" => {
                ev.prevent_default();
                let next = cur_idx.map_or(0, |i| i.saturating_sub(1));
                let id = flat[next].task.id;
                focused_id.set(Some(id));
                scroll_focused_into_view(id);
            }
            "Enter" => {
                // A focused link (the Agenda's) is the browser's to follow.
                if crate::keyboard::active_element_is_link() {
                    return;
                }
                let Some(idx) = cur_idx else {
                    return;
                };
                ev.prevent_default();
                let mdt = &flat[idx];
                let target =
                    crate::components::task_common::task_href(mdt.task.id.0, mdt.task.node_id.0);
                navigate.get_value()(&target, Default::default());
            }
            " " => {
                let Some(idx) = cur_idx else {
                    return;
                };
                ev.prevent_default();
                let mdt = &flat[idx];
                // Same path as the row checkbox (no row signals: the
                // refetch re-renders the row; no click, so no spark).
                toggle_done(
                    mdt.task.id,
                    mdt.task.status.clone(),
                    mdt.task.focus_date,
                    mdt.project_state,
                    None,
                    TaskCtx {
                        today,
                        refresh: task_refresh,
                        toast_state,
                    },
                    None,
                );
            }
            "t" => {
                let Some(idx) = cur_idx else {
                    return;
                };
                ev.prevent_default();
                let mdt = &flat[idx];
                // Same rule as the Today zone (focus_date on or before today):
                // `t` on a carried-over row used to re-stamp it instead of
                // removing it, contradicting the row's × button.
                let in_today = mdt.in_my_day(today);
                let new_focus = if in_today { None } else { Some(today) };
                let msg = if in_today {
                    "Removed from today"
                } else {
                    "Added to today"
                };
                patch_task(
                    mdt.task.id,
                    UpdateTaskRequest {
                        focus_date: Some(new_focus),
                        ..Default::default()
                    },
                    PatchOpts {
                        ok_toast: Some(msg),
                        refresh: Some(task_refresh),
                        ..Default::default()
                    },
                    |_| {},
                );
            }
            "e" => {
                let Some(idx) = cur_idx else {
                    return;
                };
                ev.prevent_default();
                // Opens on the saved values, like the pencil.
                session.open(&flat[idx].task);
            }
            "d" => {
                let Some(idx) = cur_idx else {
                    return;
                };
                ev.prevent_default();
                delete_with_undo(
                    flat[idx].task.id,
                    None,
                    TaskCtx {
                        today,
                        refresh: task_refresh,
                        toast_state,
                    },
                    || {},
                );
            }
            _ => {}
        }
    });
    on_cleanup(move || key_handle.remove());

    view! {
        <div class="flex flex-col h-full">

            // ── Header ──────────────────────────────────────────────────
            <PageHeader
                icon="wb_sunny"
                title="My Day"
                subtitle=view! {
                    {date_label}
                    // Keyboard/drag hints are desktop-only noise on a phone
                    <span class="hidden md:inline">
                        " · drag, tap ☀/×, or use j/k + Enter/Space/t/e/d (press ? for the full list)"
                    </span>
                }.into_any()
            >
                // X / Y done counter for today
                {move || {
                    let tasks = today_tasks.get()
                        .and_then(|r| r.ok())
                        .unwrap_or_default();
                    let total = tasks.len();
                    if total == 0 { return None; }
                    let done = tasks.iter()
                        .filter(|t| status_done(&t.task.status))
                        .count();
                    // Hearth meter: the lit flame overlay brightens with the
                    // done fraction (0 done = unlit outline). Text stays the
                    // exact "X / Y done" the e2e suite may match.
                    let lit = if done == 0 {
                        0.0
                    } else {
                        0.15 + 0.85 * (done as f64 / total as f64)
                    };
                    Some(view! {
                        <span class="flex items-center gap-2 flex-shrink-0">
                            <span class="text-xs text-stone-400 dark:text-stone-500">
                                {format!("{done} / {total} done")}
                            </span>
                            <span class="relative w-[22px] h-[26px]" aria-hidden="true">
                                <svg viewBox="0 0 32 36" width="22" height="26" class="absolute inset-0">
                                    <path
                                        d="M16 2 C12 9, 6 13, 6 21 C6 28, 10 33 16 33 C22 33, 26 28, 26 21 C26 13, 20 9, 16 2Z"
                                        style="fill:none;stroke:#a8a29e;stroke-width:1.6"
                                        opacity="0.6"
                                    />
                                </svg>
                                <svg
                                    viewBox="0 0 32 36" width="22" height="26"
                                    class="absolute inset-0 hearth-lit"
                                    style=format!("opacity:{lit:.2};")
                                >
                                    <defs>
                                        <linearGradient id="hearth-fill" x1="0" y1="1" x2="0" y2="0">
                                            <stop offset="0%" stop-color="#f59e0b"/>
                                            <stop offset="60%" stop-color="#ef4444"/>
                                            <stop offset="100%" stop-color="#f97316"/>
                                        </linearGradient>
                                    </defs>
                                    <path
                                        d="M16 2 C12 9, 6 13, 6 21 C6 28, 10 33 16 33 C22 33, 26 28, 26 21 C26 13, 20 9, 16 2Z"
                                        fill="url(#hearth-fill)"
                                    />
                                    <path
                                        d="M16 13 C14 17, 11 19, 11 24 C11 28, 13 30.5, 16 30.5 C19 30.5, 21 28, 21 24 C21 19, 18 17, 16 13Z"
                                        fill="#fbbf24" opacity="0.9"
                                    />
                                </svg>
                            </span>
                        </span>
                    })
                }}
            </PageHeader>

            // ── Two-zone scroll surface ─────────────────────────────────
            <div class="flex-1 overflow-auto p-4 md:p-6 space-y-6">

                // The Agenda (#453; tasks due, #467): today's and the next two working
                // days' events, each one click from its prep sheet. Not
                // there while loading or when there is nothing.
                <crate::components::agenda::AgendaStrip tasks=all_open />

                // Decisions (#467): Open tasks that ask their person for a
                // decision, whatever their date, on a Project that asks for
                // attention. From the backlog's read; not there while it
                // loads, when it failed (the backlog says so) or when
                // there are none.
                {move || {
                    let decisions: Vec<MyDayTask> = all_open
                        .get()
                        .and_then(Result::ok)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(MyDayTask::asks_for_decision)
                        .collect();
                    (!decisions.is_empty()).then(|| {
                        let n = decisions.len();
                        view! {
                            <KanbanZoneRow
                                title="Decisions"
                                subtitle=format!("{n} waiting on you \u{b7} until you decide or clear the mark")
                                zone=KanbanZone::Backlog
                                empty_msg=""
                                tasks=decisions
                                today=today
                                refresh=task_refresh
                                accent_class="bg-white dark:bg-stone-900 border-stone-300 dark:border-stone-600"
                                decisions=true
                            />
                        }
                    })
                }}

                // Top zone: focus_date == today
                <Transition fallback=move || view! {
                    <crate::components::skeleton::SkeletonList rows=3 />
                }>
                    {move || {
                        // A failed load is not an empty day (#281, 1.7).
                        let raw = match today_tasks.get() {
                            Some(Err(_)) => return view! {
                                <LoadError
                                    what="today\u{2019}s tasks"
                                    on_retry=Callback::new(move |()| task_refresh.update(|n| *n += 1))
                                />
                            }.into_any(),
                            other => other.and_then(Result::ok).unwrap_or_default(),
                        };
                        // A task pinned under Decisions is there alone, once
                        // the read that pins it has answered (#467).
                        let pinned: Vec<TaskId> = all_open
                            .get()
                            .and_then(Result::ok)
                            .unwrap_or_default()
                            .into_iter()
                            .filter(MyDayTask::asks_for_decision)
                            .map(|t| t.task.id)
                            .collect();
                        let scoped: Vec<MyDayTask> = raw.into_iter()
                            .filter(|t| t.in_my_day(today) && !pinned.contains(&t.task.id))
                            .collect();
                        view! {
                            <KanbanZoneRow
                                title="Today"
                                subtitle="Tasks you're focused on today"
                                zone=KanbanZone::Today
                                empty_msg="Nothing on today's list — drag or tap ☀ on a backlog task below."
                                tasks=scoped
                                today=today
                                refresh=task_refresh
                                accent_class="bg-amber-50/30 dark:bg-amber-950/10 border-amber-200 dark:border-amber-900/40"
                            />
                        }.into_any()
                    }}
                </Transition>

                <div class="border-t border-dashed border-stone-300 dark:border-stone-700"></div>

                // Bottom zone: every open task NOT focused on today
                <Transition fallback=move || view! {
                    <crate::components::skeleton::SkeletonList rows=8 />
                }>
                    {move || {
                        let raw = match all_open.get() {
                            Some(Err(_)) => return view! {
                                <LoadError
                                    what="your backlog"
                                    on_retry=Callback::new(move |()| task_refresh.update(|n| *n += 1))
                                />
                            }.into_any(),
                            other => other.and_then(Result::ok).unwrap_or_default(),
                        };
                        let scoped: Vec<MyDayTask> = raw.into_iter()
                            .filter(|t| !t.in_my_day(today) && !t.asks_for_decision())
                            .collect();
                        // Overdue tasks get their own foldable section instead
                        // of mixing into (and topping) the backlog — visible by
                        // default, but collapsible so they never become a
                        // pinned guilt pile (2026-06-09 review).
                        let (overdue, upcoming) =
                            crate::components::task_common::partition_overdue(scoped, today);
                        // Tasks of parked or closed projects go to a closed
                        // fold under the Backlog (#478; the rule is
                        // `MyDayTask::set_aside`). Overdue already leaves
                        // them out (`in_overdue_zone`).
                        let (set_aside, upcoming): (Vec<MyDayTask>, Vec<MyDayTask>) =
                            upcoming.into_iter().partition(MyDayTask::set_aside);
                        let set_aside_words = common::task::set_aside_words(&set_aside);
                        let overdue_count = overdue.len();
                        let count = upcoming.len();
                        let subtitle = if count == 0 {
                            "Your backlog is empty.".to_string()
                        } else {
                            format!("{count} open · sorted by deadline first, then priority")
                        };
                        view! {
                            {(overdue_count > 0).then(|| view! {
                                <div data-testid="overdue-section">
                                    <button
                                        class="flex items-center gap-1.5 mb-2 text-xs font-semibold
                                               uppercase tracking-wide text-red-600 dark:text-red-400
                                               hover:opacity-80 transition-opacity cursor-pointer"
                                        on:click=move |_| show_overdue.update(|v| *v = !*v)
                                    >
                                        <span class="material-symbols-outlined" style="font-size:14px;">
                                            {move || if show_overdue.get() { "expand_more" } else { "chevron_right" }}
                                        </span>
                                        {format!("Overdue · {overdue_count}")}
                                    </button>
                                    {move || show_overdue.get().then(|| view! {
                                        <KanbanZoneRow
                                            title="Overdue"
                                            subtitle="Past their deadline — reschedule, do, or drop"
                                            zone=KanbanZone::Backlog
                                            empty_msg=""
                                            tasks=overdue.clone()
                                            today=today
                                            refresh=task_refresh
                                            accent_class="bg-red-50/30 dark:bg-red-950/10 border-red-200 dark:border-red-900/40"
                                        />
                                    })}
                                </div>
                            })}
                            <KanbanZoneRow
                                title="Backlog"
                                subtitle=subtitle
                                zone=KanbanZone::Backlog
                                empty_msg="No open tasks elsewhere across your Projects."
                                tasks=upcoming
                                today=today
                                refresh=task_refresh
                                accent_class="bg-stone-50/40 dark:bg-stone-900/30 border-stone-200 dark:border-stone-700"
                            />
                            {(!set_aside.is_empty()).then(|| view! {
                                <div data-testid="set-aside-section" class="mt-2">
                                    <button
                                        type="button"
                                        data-testid="set-aside-toggle"
                                        class="flex items-center gap-1.5 mb-2 text-xs font-semibold
                                               text-stone-500 dark:text-stone-400
                                               hover:text-stone-700 dark:hover:text-stone-200
                                               transition-colors cursor-pointer"
                                        aria-expanded=move || if show_set_aside.get() { "true" } else { "false" }
                                        on:click=move |_| show_set_aside.update(|v| *v = !*v)
                                    >
                                        <span aria-hidden="true" class="material-symbols-outlined" style="font-size:14px;">
                                            {move || if show_set_aside.get() { "expand_more" } else { "chevron_right" }}
                                        </span>
                                        {set_aside_words}
                                    </button>
                                    {move || show_set_aside.get().then(|| view! {
                                        <KanbanZoneRow
                                            title="Parked projects"
                                            subtitle="Back in the Backlog when their project is active again"
                                            zone=KanbanZone::Backlog
                                            empty_msg=""
                                            tasks=set_aside.clone()
                                            today=today
                                            refresh=task_refresh
                                            accent_class="bg-stone-50/20 dark:bg-stone-900/20 border-stone-200 dark:border-stone-700"
                                        />
                                    })}
                                </div>
                            })}
                        }.into_any()
                    }}
                </Transition>
            </div>
        </div>
    }
}

// ── KanbanZoneRow ────────────────────────────────────────────────────────────
//
// A single zone (Today or Backlog) — header + task list + drop-target wiring.

#[component]
fn KanbanZoneRow(
    title: &'static str,
    #[prop(into)] subtitle: String,
    zone: KanbanZone,
    empty_msg: &'static str,
    tasks: Vec<MyDayTask>,
    today: Date,
    refresh: RwSignal<u32>,
    accent_class: &'static str,
    /// The Decisions zone (#467): nothing is dropped on it (the flag is
    /// set in the editor), and each row keeps the swap button of the zone
    /// it would be in by its focus day.
    #[prop(optional)]
    decisions: bool,
) -> impl IntoView {
    let drag_over = RwSignal::new(false);

    // Drop handler — pulls the task id from dataTransfer and PATCHes
    // focus_date to match this zone.  Same code path as the per-row tap
    // buttons so behaviour is identical.
    let on_drop = move |ev: web_sys::DragEvent| {
        ev.prevent_default();
        drag_over.set(false);
        if decisions {
            return;
        }
        let Some(dt) = ev.data_transfer() else {
            return;
        };
        let Ok(raw) = dt.get_data("text/plain") else {
            return;
        };
        let Ok(uuid) = raw.parse::<uuid::Uuid>() else {
            return;
        };
        let task_id = TaskId(uuid);
        let new_focus = match zone {
            KanbanZone::Today => Some(today),
            KanbanZone::Backlog => None,
        };
        let success_msg = match zone {
            KanbanZone::Today => "Added to today",
            KanbanZone::Backlog => "Removed from today",
        };
        let req = UpdateTaskRequest {
            focus_date: Some(new_focus),
            ..Default::default()
        };
        patch_task(
            task_id,
            req,
            PatchOpts {
                ok_toast: Some(success_msg),
                err_prefix: "Drop failed",
                refresh: Some(refresh),
                ..Default::default()
            },
            |_| {},
        );
    };

    view! {
        <section
            class=move || format!(
                "rounded-lg border p-3 transition-colors {accent_class} {}",
                if drag_over.get() { "ring-2 ring-amber-400 ring-offset-1" } else { "" }
            )
            on:dragover=move |ev| {
                if decisions {
                    return;
                }
                ev.prevent_default();
                if let Some(dt) = ev.data_transfer() {
                    dt.set_drop_effect("move");
                }
                drag_over.set(true);
            }
            on:dragleave=move |_| drag_over.set(false)
            on:drop=on_drop
            data-testid=format!("zone-{}", title.to_lowercase())
        >
            <div class="flex items-center gap-2 mb-2">
                <span class="font-display text-[15px] font-semibold text-stone-800 dark:text-stone-200">
                    {title}
                </span>
                <span class="text-xs text-stone-500 dark:text-stone-400">
                    " · " {subtitle}
                </span>
            </div>
            {if tasks.is_empty() {
                view! {
                    <p class="text-sm text-stone-400 dark:text-stone-500 italic px-3 py-2">
                        {empty_msg}
                    </p>
                }.into_any()
            } else {
                view! {
                    <div class="divide-y divide-stone-100 dark:divide-stone-800">
                        {tasks.into_iter().map(|MyDayTask { task, node_title, project_state, blocked_by, mentions, waiting }| {
                            let zone = if decisions {
                                if task.in_my_day(today, project_state) {
                                    KanbanZone::Today
                                } else {
                                    KanbanZone::Backlog
                                }
                            } else {
                                zone
                            };
                            view! {
                                <KanbanTaskRow
                                    task=task
                                    node_title=node_title
                                    project_state=project_state
                                    blocked_by=blocked_by
                                    today=today
                                    zone=zone
                                    refresh=refresh
                                    mentions=mentions
                                    waiting=waiting
                                />
                            }
                        }).collect_view()}
                    </div>
                }.into_any()
            }}
        </section>
    }
}

// ── helpers ─────────────────────────────────────────────────────────────────

/// Scroll the row matching `task_id` into view (no flash — the focus
/// ring is the visual anchor).  Called after j/k navigation.
fn scroll_focused_into_view(task_id: TaskId) {
    let Some(win) = web_sys::window() else {
        return;
    };
    let Some(doc) = win.document() else {
        return;
    };
    let selector = format!("[data-task-id=\"{}\"]", task_id.0);
    let Ok(Some(el)) = doc.query_selector(&selector) else {
        return;
    };
    let Ok(html_el) = el.dyn_into::<web_sys::HtmlElement>() else {
        return;
    };
    let opts = web_sys::ScrollIntoViewOptions::new();
    opts.set_behavior(web_sys::ScrollBehavior::Smooth);
    opts.set_block(web_sys::ScrollLogicalPosition::Nearest);
    html_el.scroll_into_view_with_scroll_into_view_options(&opts);
}
