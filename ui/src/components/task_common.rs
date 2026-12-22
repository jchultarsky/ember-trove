//! Shared task helpers — pure functions used by `task_panel`, `my_day_view`,
//! Data health, and the reusable `TaskRowInner` component.
//!
//! Centralises status / priority parsing, formatting, and
//! comparison so that every task-related view speaks the same language.

use common::when::Date;
use std::sync::Arc;

use common::id::TaskId;
use common::task::{Task, TaskPriority, TaskStatus};
use leptos::prelude::*;

use crate::components::toast::{ToastLevel, ToastState};

// ── Undo (soft delete) ──────────────────────────────────────────────────────

/// Build the "Undo" action for a deleted task: restores it server-side and
/// bumps `refresh` so the list refetches.
///
/// Owner-independent by design (see `ToastAction`): captures only Copy values
/// (id, app-root signals, `ToastState`), so it stays valid after the deleting
/// row has unmounted.
pub fn undo_restore_task(
    task_id: TaskId,
    refresh: RwSignal<u32>,
    toast_state: Option<ToastState>,
) -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(move || {
        wasm_bindgen_futures::spawn_local(async move {
            match crate::api::restore_task(task_id).await {
                Ok(_) => refresh.update(|n| *n += 1),
                Err(e) => {
                    if let Some(ts) = toast_state {
                        ts.push(ToastLevel::Error, format!("Undo failed: {e}"));
                    }
                }
            }
        });
    })
}

// ── Status ──────────────────────────────────────────────────────────────────

/// Where a task opens: on its node's page, where `?task=` scrolls to and
/// highlights it. Every task has one (S5c, #335).
pub fn task_href(task: uuid::Uuid, node: uuid::Uuid) -> String {
    format!("/nodes/{node}?task={task}")
}

/// Returns `true` for terminal statuses (Done, Cancelled).
pub fn status_done(s: &TaskStatus) -> bool {
    s.is_terminal()
}

/// The badge of a task that is on someone or something else (S5a, #314).
/// Cool, not warm: warm colour means urgency here, and a waiting task asks
/// nothing of its person for now.
pub const WAITING_TONE: &str = "bg-sky-100 dark:bg-sky-900/30 text-sky-700 dark:text-sky-300";

// ── Priority ────────────────────────────────────────────────────────────────

/// Parse a priority from a form value; anything unknown is Medium.
pub fn parse_priority(s: &str) -> TaskPriority {
    TaskPriority::parse(s).unwrap_or(TaskPriority::Medium)
}

/// Raw hex colour string for a priority level (e.g. `"#dc2626"`).
pub fn priority_color_hex(p: &TaskPriority) -> &'static str {
    match p {
        TaskPriority::High => "#dc2626",
        TaskPriority::Medium => "#d97706",
        TaskPriority::Low => "#6b7280",
    }
}

// ── Node type ───────────────────────────────────────────────────────────────

// ── My Day predicate ────────────────────────────────────────────────────────

/// Returns `true` when the task is currently visible in today's My Day list.
///
/// Mirrors the server's carry-forward rule in `list_my_day`: a task shows up
/// in My Day when it is focused on `today` exactly, or on an earlier day
/// while it still asks for attention (open, and its project not parked or
/// closed; S6a). `project` is the state of the task's Project. This keeps
/// the node-detail lightbulb in sync with what actually appears in My Day.
pub fn is_in_my_day(
    task: &Task,
    today: Date,
    project: Option<common::project_state::ProjectState>,
) -> bool {
    // The rule lives in `common` (#281, 3.5).
    task.in_my_day(today, project)
}

// ── Backlog partitioning ────────────────────────────────────────────────────

// ── Sorting ─────────────────────────────────────────────────────────────────

/// Sort tasks by `sort_order` first, then `created_at` as a tiebreak.
/// Used by TaskPanel (node-scoped task list).
pub fn sort_tasks_by_order(tasks: &mut [common::task::ListedTask]) {
    tasks.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then_with(|| a.created_at.cmp(&b.created_at))
    });
}
