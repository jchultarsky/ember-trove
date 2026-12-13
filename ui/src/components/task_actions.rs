//! Shared task mutations — the one implementation behind every task list.
//!
//! My Day (`task_row.rs` + the `Space` shortcut in `my_day_view.rs`), the
//! node task panel (`task_panel.rs`), and the former Inbox used to
//! carry their own copy of the done-toggle. The copies drifted: two compared
//! against the string `"done"` (so a Cancelled task behaved three different
//! ways) and two had no in-flight guard (a double-click raced two PATCHes).
//! New task surfaces call [`toggle_done`] instead of hand-rolling the PATCH.
//!
//! The same goes for deleting ([`delete_with_undo`], five former copies, only
//! two of which guarded against a double-click) and the row ☀ action
//! ([`toggle_my_day`], two former copies).

#[allow(unused_imports)]
use common::when::{Date, Strf};
use std::sync::Arc;

use common::id::TaskId;
use common::task::{Task, TaskStatus, UpdateTaskRequest, done_toggle, task_edit_request};
use leptos::prelude::*;

use crate::components::task_common::undo_restore_task;
use crate::components::toast::{ToastLevel, ToastState, push_toast, push_undo_toast};

/// A rendered row's optimistic state. List-level callers that have no row
/// signals (keyboard shortcuts) pass `None` and rely on the refetch.
#[derive(Clone, Copy)]
pub struct RowSignals {
    /// Flipped immediately; rolled back if the PATCH fails.
    pub status: RwSignal<TaskStatus>,
    /// In-flight guard shared with the row's other mutations.
    pub busy: RwSignal<bool>,
}

/// The list-level context every task action needs. All `Copy`, captured at
/// component setup: Undo actions run after the row may have unmounted,
/// outside any reactive owner.
#[derive(Clone, Copy)]
pub struct TaskCtx {
    /// The viewer's local date (`format_helpers::local_today`).
    pub today: Date,
    /// Bumped after every successful write so the list refetches.
    pub refresh: RwSignal<u32>,
    pub toast_state: Option<ToastState>,
}

/// Toggle a task between done and open ([`common::task::done_toggle`]).
///
/// `status` / `focus_date` are what the caller sees; `spark` is the click
/// that triggered it (the checkbox), used for the completion spark —
/// keyboard paths pass `None`. A completion offers an Undo toast that
/// reverts status (and a carried-over `focus_date`).
pub fn toggle_done(
    task_id: TaskId,
    status: TaskStatus,
    focus_date: Option<Date>,
    // The state of the task's Project (S6a): a task of a parked or closed
    // project was not carried into Today, so completing it stamps nothing.
    project: Option<common::project_state::ProjectState>,
    row: Option<RowSignals>,
    ctx: TaskCtx,
    spark: Option<&web_sys::MouseEvent>,
) {
    if row.is_some_and(|r| r.busy.get_untracked()) {
        return;
    }
    let toggle = done_toggle(&status, focus_date, ctx.today, project);
    let completes = toggle.completes();
    if completes && let Some(ev) = spark {
        crate::spark::strike_spark(ev);
    }
    if let Some(r) = row {
        r.status.set(toggle.next.clone());
        r.busy.set(true);
    }
    let revert = toggle.revert;
    wasm_bindgen_futures::spawn_local(async move {
        let result = crate::api::update_task(task_id, &toggle.request).await;
        if let Some(r) = row {
            r.busy.set(false);
        }
        match result {
            Ok(_) => {
                ctx.refresh.update(|n| *n += 1);
                if completes {
                    push_undo_toast("Task completed", undo_toggle(task_id, revert, ctx));
                }
            }
            Err(e) => {
                // Roll back the optimistic flip — the server still has the
                // old status, so the checkbox must not lie.
                if let Some(r) = row {
                    r.status.set(status);
                }
                push_toast(ToastLevel::Error, format!("Couldn't update: {e}"));
            }
        }
    });
}

/// The Undo action for a completion: PATCH the revert and refetch.
///
/// Owner-independent (see `ToastAction`): captures only the id, the revert
/// request, and `Copy` context, so it stays valid after the row unmounts.
fn undo_toggle(
    task_id: TaskId,
    revert: UpdateTaskRequest,
    ctx: TaskCtx,
) -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(move || {
        let req = revert.clone();
        wasm_bindgen_futures::spawn_local(async move {
            match crate::api::update_task(task_id, &req).await {
                Ok(_) => ctx.refresh.update(|n| *n += 1),
                Err(e) => {
                    if let Some(ts) = ctx.toast_state {
                        ts.push(ToastLevel::Error, format!("Undo failed: {e}"));
                    }
                }
            }
        });
    })
}

/// The first requests of a bulk action go out unpaced, within the API's
/// burst; past them, each waits this long. The limiter allows a burst of
/// 100, then one request per 100 ms.
const PACE_AFTER: usize = 80;
const PACE_MS: u32 = 110;

/// How long to wait before a job that makes `cost` requests, when `sent`
/// requests have gone out so far. A job whose last request would fall
/// past the unpaced burst waits for every request it makes.
fn pace_wait_ms(sent: usize, cost: usize) -> u32 {
    if sent + cost > PACE_AFTER {
        PACE_MS.saturating_mul(u32::try_from(cost).unwrap_or(u32::MAX))
    } else {
        0
    }
}

/// Calls `call` for each id, one at a time, paced so a long bulk action
/// (a delete, its Undo, Data health's "Convert all") slows down instead
/// of failing halfway with 429s. Returns the ids it succeeded on and how
/// many failed.
pub(crate) async fn paced<I, F, Fut, T, E>(ids: Vec<I>, call: F) -> (Vec<I>, usize)
where
    I: Copy,
    F: Fn(I) -> Fut,
    Fut: std::future::Future<Output = Result<T, E>>,
{
    paced_by(ids, |_| 1, call).await
}

/// [`paced`], for jobs that are not one request each: `cost` says how
/// many requests a job makes, and the pace is kept per request (Data
/// health's "Fix all": making a home is two).
pub(crate) async fn paced_by<I, C, F, Fut, T, E>(ids: Vec<I>, cost: C, call: F) -> (Vec<I>, usize)
where
    I: Copy,
    C: Fn(I) -> usize,
    F: Fn(I) -> Fut,
    Fut: std::future::Future<Output = Result<T, E>>,
{
    let mut ok = Vec::with_capacity(ids.len());
    let mut failed = 0usize;
    let mut sent = 0usize;
    for id in ids {
        let requests = cost(id).max(1);
        let wait = pace_wait_ms(sent, requests);
        if wait > 0 {
            gloo_timers::future::TimeoutFuture::new(wait).await;
        }
        sent = sent.saturating_add(requests);
        match call(id).await {
            Ok(_) => ok.push(id),
            Err(_) => failed += 1,
        }
    }
    (ok, failed)
}

fn tasks_noun(n: usize) -> &'static str {
    if n == 1 { "task" } else { "tasks" }
}

/// Soft-delete many tasks and offer one Undo that restores them all: the
/// Tasks panel's "Delete all completed" and Data health's "Delete
/// finished". `adjective` names them in the toast ("completed",
/// "finished"). `refresh` is bumped after the deletes and after an Undo;
/// it's an app-root signal, so the Undo still works once the page is gone
/// (`ToastAction` must not hold page-owned state).
pub fn delete_tasks_with_undo(
    ids: Vec<TaskId>,
    adjective: &'static str,
    refresh: RwSignal<u32>,
    toast_state: Option<ToastState>,
) {
    wasm_bindgen_futures::spawn_local(async move {
        let (deleted, failed) = paced(ids, crate::api::delete_task).await;
        if failed > 0 {
            push_toast(
                ToastLevel::Error,
                format!("Couldn't delete {failed} {}", tasks_noun(failed)),
            );
        }
        // Refetch regardless: some deletes may have landed before a failure.
        refresh.try_update(|n| *n += 1);
        if deleted.is_empty() {
            return;
        }
        let n = deleted.len();
        let undo = Arc::new(move || {
            let deleted = deleted.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let (_, restore_failed) = paced(deleted, crate::api::restore_task).await;
                refresh.try_update(|n| *n += 1);
                if restore_failed > 0
                    && let Some(ts) = toast_state
                {
                    ts.push(
                        ToastLevel::Error,
                        format!("Couldn't restore {restore_failed} of them"),
                    );
                }
            });
        });
        push_undo_toast(format!("Deleted {n} {adjective} {}", tasks_noun(n)), undo);
    });
}

/// Soft-delete a task and offer Undo (which restores it).
///
/// `busy` is the row's in-flight guard, if it has one (a second click while a
/// delete is in flight is ignored). `on_deleted` runs after a successful
/// delete, for caller bookkeeping.
pub fn delete_with_undo(
    task_id: TaskId,
    busy: Option<RwSignal<bool>>,
    ctx: TaskCtx,
    on_deleted: impl FnOnce() + 'static,
) {
    if busy.is_some_and(|b| b.get_untracked()) {
        return;
    }
    if let Some(b) = busy {
        b.set(true);
    }
    wasm_bindgen_futures::spawn_local(async move {
        let result = crate::api::delete_task(task_id).await;
        if let Some(b) = busy {
            b.set(false);
        }
        match result {
            Ok(_) => {
                ctx.refresh.update(|n| *n += 1);
                push_undo_toast(
                    "Task deleted",
                    undo_restore_task(task_id, ctx.refresh, ctx.toast_state),
                );
                on_deleted();
            }
            Err(e) => push_toast(ToastLevel::Error, format!("Delete failed: {e}")),
        }
    });
}

/// The row ☀ action: commit the task to today's My Day, or take it out.
/// `in_my_day` flips immediately and rolls back if the PATCH fails.
pub fn toggle_my_day(task_id: TaskId, in_my_day: RwSignal<bool>, ctx: TaskCtx) {
    let currently = in_my_day.get_untracked();
    in_my_day.set(!currently);
    let req = UpdateTaskRequest {
        focus_date: Some((!currently).then_some(ctx.today)),
        ..Default::default()
    };
    patch_task(
        task_id,
        req,
        PatchOpts {
            refresh: Some(ctx.refresh),
            ..Default::default()
        },
        move |ok| {
            if !ok {
                in_my_day.set(currently);
            }
        },
    );
}

/// How a task PATCH reports back (see [`patch_task`]).
#[derive(Clone, Copy, Default)]
pub struct PatchOpts {
    /// The row's in-flight guard, if it has one: a second action while a
    /// PATCH is in flight is ignored.
    pub busy: Option<RwSignal<bool>>,
    /// Success toast; `None` = silent (the refetched list is the feedback).
    pub ok_toast: Option<&'static str>,
    /// Error toast prefix ("Save failed", "Couldn't attach to node");
    /// empty = "Couldn't update".
    pub err_prefix: &'static str,
    /// List to refetch on success; `None` when the caller manages its own
    /// view.
    pub refresh: Option<RwSignal<u32>>,
}

/// One task PATCH with the shared guard / toast / refetch behaviour. Every
/// list's ad-hoc copy (eight of them) differed: only two had a busy guard,
/// and the error wording varied. `on_done(ok)` runs after the response, for
/// rollback (`false`) or caller bookkeeping (`true`).
pub fn patch_task(
    task_id: TaskId,
    req: UpdateTaskRequest,
    opts: PatchOpts,
    on_done: impl FnOnce(bool) + 'static,
) {
    if opts.busy.is_some_and(|b| b.get_untracked()) {
        return;
    }
    if let Some(b) = opts.busy {
        b.set(true);
    }
    wasm_bindgen_futures::spawn_local(async move {
        let result = crate::api::update_task(task_id, &req).await;
        if let Some(b) = opts.busy {
            b.set(false);
        }
        match result {
            Ok(_) => {
                if let Some(msg) = opts.ok_toast {
                    push_toast(ToastLevel::Success, msg);
                }
                if let Some(r) = opts.refresh {
                    r.update(|n| *n += 1);
                }
                on_done(true);
            }
            Err(e) => {
                let prefix = if opts.err_prefix.is_empty() {
                    "Couldn't update"
                } else {
                    opts.err_prefix
                };
                push_toast(ToastLevel::Error, format!("{prefix}: {e}"));
                on_done(false);
            }
        }
    });
}

/// An inline task editor's form state (title / priority / due / state),
/// shared by every task list. Each list keeps its own markup
/// (task-row contract); this owns the values: seeding from the task, `reset`
/// on Cancel (it used to reset only the title, so abandoned
/// priority/due edits came back on reopen) and building the PATCH
/// (`common::task::task_edit_request`).
#[derive(Clone, Copy)]
pub struct TaskEditDraft {
    pub title: RwSignal<String>,
    pub priority: RwSignal<String>,
    pub due: RwSignal<String>,
    /// The state the picker shows, as its wire string (S5a).
    pub status: RwSignal<String>,
    /// The "Decision needed" switch (#467). Like the state, the flag also
    /// changes outside the editor (the Review's sweep, another tab), so it
    /// is compared with the task's own (`base_decision`), never with what
    /// Save last sent.
    pub decision: RwSignal<bool>,
    base_decision: StoredValue<bool>,
    saved: StoredValue<[String; 3]>,
    /// The task's own state, as the list last showed it. Unlike the three
    /// fields above, the state also changes outside the editor (the
    /// checkbox, another tab), so this is never "what Save last sent": it
    /// moves only when the task does ([`TaskEditDraft::follow`]). A state
    /// is sent when the picker differs from it, so a Save that failed is
    /// sent again on the retry.
    base_status: StoredValue<String>,
    /// The state the last Save sent, if it sent one. Once the task has
    /// moved, a pick that was already sent is history, not a choice
    /// (`common::task::rebased_state`).
    sent_status: StoredValue<Option<String>>,
    /// Values sent by Save and not yet seen back from the server (a failed
    /// Save leaves them here, so reopening keeps them).
    pending: StoredValue<bool>,
}

impl TaskEditDraft {
    /// The editor's three text fields for `task` as saved.
    fn values_of(task: &Task) -> [String; 3] {
        [
            task.title.clone(),
            task.priority.as_str().to_string(),
            task.due_date
                .map(|d| d.strf("%Y-%m-%d").to_string())
                .unwrap_or_default(),
        ]
    }

    /// Whether the task is Waiting as saved (#455): the editor then says
    /// who it waits on. A pick in the state picker is not saved yet.
    pub fn is_waiting(&self) -> bool {
        self.base_status
            .try_with_value(|s| s == TaskStatus::Waiting.as_str())
            .unwrap_or(false)
    }

    /// Whether the editor offers the state picker: for a task that is not
    /// done. A done task is reopened with its checkbox.
    pub fn picks_state(&self) -> bool {
        self.base_status
            .try_with_value(|s| s != TaskStatus::Done.as_str())
            .unwrap_or(false)
    }

    pub fn from_task(task: &Task) -> Self {
        let saved = Self::values_of(task);
        let status = task.status.as_str().to_string();
        let flagged = task.decision_since.is_some();
        Self {
            title: RwSignal::new(saved[0].clone()),
            priority: RwSignal::new(saved[1].clone()),
            due: RwSignal::new(saved[2].clone()),
            status: RwSignal::new(status.clone()),
            decision: RwSignal::new(flagged),
            base_decision: StoredValue::new(flagged),
            saved: StoredValue::new(saved),
            base_status: StoredValue::new(status),
            sent_status: StoredValue::new(None),
            pending: StoredValue::new(false),
        }
    }

    /// Take `task`'s state as the list shows it now. A draft outlives list
    /// refetches (`EditSession`), and the task may have been ticked,
    /// unticked or saved meanwhile: a picker its person hasn't touched
    /// follows the task, and so does a pick that was already sent or that
    /// has no picker left to show it; only a choice still waiting to be
    /// saved stays (`common::task::rebased_state`). The session calls this
    /// whenever it hands the draft to an editor.
    pub fn follow(&self, task: &Task) {
        // The flag: an untouched switch follows the task; a pick still
        // waiting to be saved stays.
        let flagged = task.decision_since.is_some();
        if let Some(base) = self.base_decision.try_get_value()
            && base != flagged
        {
            if self.decision.try_get_untracked() == Some(base) {
                self.decision.try_set(flagged);
            }
            self.base_decision.try_set_value(flagged);
        }
        let now = task.status.as_str();
        let Some(base) = self.base_status.try_get_value() else {
            return;
        };
        if base == now {
            return;
        }
        let sent = self.sent_status.try_get_value().flatten();
        if let Some(picked) = self.status.try_get_untracked() {
            let next = common::task::rebased_state(&picked, &base, now, sent.as_deref());
            if next != picked {
                self.status.try_set(next);
            }
        }
        self.base_status.try_set_value(now.to_string());
        // What was sent was sent against the old state.
        self.sent_status.try_set_value(None);
    }

    /// Discard edits: every field back to the last saved values, and the
    /// state back to the task's own.
    pub fn reset(&self) {
        let [t, p, d] = self.saved.get_value();
        self.title.set(t);
        self.priority.set(p);
        self.due.set(d);
        self.status.set(self.base_status.get_value());
        self.decision.set(self.base_decision.get_value());
    }

    /// Whether the editor offers the "Decision needed" switch (#467): only
    /// while the state the draft would save is Open.
    pub fn picks_decision(&self) -> bool {
        self.status
            .try_get()
            .is_some_and(|s| s == TaskStatus::Open.as_str())
    }

    /// Escape: discard like Cancel, but if anything was changed offer
    /// "Edit discarded · Undo", which puts the typed values back and calls
    /// `reopen` to show the editor again (#123: a stray Escape used to throw
    /// the edit away silently). The explicit Cancel button stays `reset`.
    pub fn discard_with_undo(self, reopen: impl Fn() + Send + Sync + 'static) {
        let typed = [
            self.title.get_untracked(),
            self.priority.get_untracked(),
            self.due.get_untracked(),
        ];
        let picked = self.status.get_untracked();
        let flag = self.decision.get_untracked();
        let dirty = typed != self.saved.get_value()
            || picked != self.base_status.get_value()
            || flag != self.base_decision.get_value();
        self.reset();
        if !dirty {
            return;
        }
        push_undo_toast(
            "Edit discarded",
            Arc::new(move || {
                let [t, p, d] = typed.clone();
                // `try_`: the row may have been refetched away meanwhile.
                self.title.try_set(t);
                self.priority.try_set(p);
                self.due.try_set(d);
                self.status.try_set(picked.clone());
                self.decision.try_set(flag);
                reopen();
            }),
        );
    }

    /// Whether reopening `task`'s editor should keep this draft rather than
    /// start again from `task`: it has unsaved changes, or a Save sent
    /// values the server hasn't shown back (a failed Save). Call
    /// [`TaskEditDraft::follow`] first: a state the task took on its own is
    /// not an unsaved change.
    pub fn worth_keeping(&self, task: &Task) -> bool {
        let typed = [
            self.title.try_get_untracked(),
            self.priority.try_get_untracked(),
            self.due.try_get_untracked(),
        ];
        let Some(typed) = typed.into_iter().collect::<Option<Vec<String>>>() else {
            return false;
        };
        let differs = |other: &[String; 3]| typed.iter().zip(other).any(|(t, o)| t != o);
        let dirty = self.saved.try_with_value(|s| differs(s)).unwrap_or(false);
        let unconfirmed =
            self.pending.try_get_value().unwrap_or(false) && differs(&Self::values_of(task));
        // A state picked and not yet the task's: unsaved, or a failed Save.
        let state_picked = self.status.try_get_untracked() != self.base_status.try_get_value();
        let flag_picked = self.decision.try_get_untracked() != self.base_decision.try_get_value();
        dirty || unconfirmed || state_picked || flag_picked
    }

    /// Free the draft's signals (`EditSession` replacing it with another).
    pub fn dispose(self) {
        self.title.dispose();
        self.priority.dispose();
        self.due.dispose();
        self.status.dispose();
        self.decision.dispose();
        self.base_decision.dispose();
        self.saved.dispose();
        self.base_status.dispose();
        self.sent_status.dispose();
        self.pending.dispose();
    }

    /// The PATCH for the current values (`None` = blank title, don't save),
    /// and remember the three text fields as saved so a later Cancel keeps
    /// them.
    pub fn take_request(&self) -> Option<UpdateTaskRequest> {
        let vals = [
            self.title.get_untracked(),
            self.priority.get_untracked(),
            self.due.get_untracked(),
        ];
        // The state goes only when it differs from the task's own: saving a
        // new title must not re-send a state, and a state whose Save failed
        // must go again (`base_status` moves only when the task does).
        let status = common::task::changed_state(
            &self.status.get_untracked(),
            &self.base_status.get_value(),
        );
        // The flag likewise, and never `true` for a state that can't hold
        // it (`common::task::changed_decision`).
        let state_after = status.clone().unwrap_or_else(|| {
            TaskStatus::parse(&self.base_status.get_value()).unwrap_or(TaskStatus::Open)
        });
        let decision = common::task::changed_decision(
            self.decision.get_untracked(),
            self.base_decision.get_value(),
            &state_after,
        );
        let req = task_edit_request(&vals[0], &vals[1], &vals[2], status, decision)?;
        self.saved.set_value(vals);
        self.sent_status
            .set_value(req.status.as_ref().map(|s| s.as_str().to_string()));
        self.pending.set_value(true);
        Some(req)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bulk_action_is_paced_by_request_not_by_job() {
        // Within the burst: no wait.
        assert_eq!(pace_wait_ms(0, 1), 0);
        assert_eq!(pace_wait_ms(PACE_AFTER - 1, 1), 0);
        // Past it: one request's wait for a one-request job, as before.
        assert_eq!(pace_wait_ms(PACE_AFTER, 1), PACE_MS);
        assert_eq!(pace_wait_ms(500, 1), PACE_MS);
        // A two-request job waits for both, and from the job whose second
        // request would be the first past the burst.
        assert_eq!(pace_wait_ms(PACE_AFTER - 2, 2), 0);
        assert_eq!(pace_wait_ms(PACE_AFTER - 1, 2), 2 * PACE_MS);
        assert_eq!(pace_wait_ms(PACE_AFTER, 2), 2 * PACE_MS);
        // The pace is slower than the limiter's refill (one per 100 ms).
        const { assert!(PACE_MS > 100 && PACE_AFTER < 100) };
    }
}
