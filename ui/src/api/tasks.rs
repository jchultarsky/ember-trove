use common::when::Date;
use common::{
    id::{NodeId, TaskId},
    task::{
        CreateTaskRequest, ListedTask, MyDayTask, ProjectDashboardEntry, ReorderTaskEntry,
        ReorderTasksRequest, Task, UpdateTaskRequest,
    },
    task_dependency::{AddDependencyRequest, TaskDependencies, TaskLink},
    task_waiting::{Waiting, WaitingInput},
};

use super::{delete_empty, delete_json, get_json, patch_json, post_json, put_empty};
use crate::error::UiError;

/// A node's tasks, each with how many tasks it still waits for (S5d).
pub async fn fetch_tasks(node_id: NodeId) -> Result<Vec<ListedTask>, UiError> {
    get_json(&format!("/nodes/{node_id}/tasks")).await
}

// ── Who a Waiting task waits on (#455) ──────────────────────────────────

/// Who the task waits on and since when, as this reader may be told.
pub async fn fetch_task_waiting(task_id: TaskId) -> Result<Option<Waiting>, UiError> {
    get_json(&format!("/tasks/{task_id}/waiting")).await
}

/// Set who the task waits on (one of the reader's own, or nobody) and
/// since when. Answers what the reader is told now.
pub async fn set_task_waiting(
    task_id: TaskId,
    input: &WaitingInput,
) -> Result<Option<Waiting>, UiError> {
    super::put_json(&format!("/tasks/{task_id}/waiting"), input)
        .await
        .inspect(|_| crate::usage::did(common::usage::Action::WaitingOnSet))
}

// ── Dependencies (S5d) ──────────────────────────────────────────────────

/// The tasks `task_id` waits for, the tasks that wait for it, and whether
/// the reader may change them.
pub async fn fetch_task_dependencies(task_id: TaskId) -> Result<TaskDependencies, UiError> {
    get_json(&format!("/tasks/{task_id}/dependencies")).await
}

/// Make `task_id` wait for `depends_on`. Answers the fresh lists.
pub async fn add_task_dependency(
    task_id: TaskId,
    depends_on: TaskId,
) -> Result<TaskDependencies, UiError> {
    post_json(
        &format!("/tasks/{task_id}/dependencies"),
        &AddDependencyRequest { depends_on },
    )
    .await
}

/// Stop `task_id` waiting for `other`. Answers the fresh lists.
pub async fn remove_task_dependency(
    task_id: TaskId,
    other: TaskId,
) -> Result<TaskDependencies, UiError> {
    delete_json(&format!("/tasks/{task_id}/dependencies/{other}")).await
}

/// Remove every prerequisite of `task_id` that the reader isn't shown (one
/// in the trash, or on a node they can't view). Answers the fresh lists.
pub async fn remove_task_dependencies_not_shown(
    task_id: TaskId,
) -> Result<TaskDependencies, UiError> {
    delete_json(&format!("/tasks/{task_id}/dependencies/not-shown")).await
}

/// What the dependency picker offers for `q` (nothing typed: the nearest
/// tasks, the same Project's first).
pub async fn dependency_candidates(task_id: TaskId, q: &str) -> Result<Vec<TaskLink>, UiError> {
    // In a body, never in a URL (2026-12-03).
    super::post_json(
        &format!("/tasks/{task_id}/dependencies/candidates"),
        &serde_json::json!({ "q": q.trim() }),
    )
    .await
}

/// Backlog feed for the My Day Kanban — every open task across every node,
/// joined with parent node title, sorted due_date NULLS LAST then priority
/// then created_at.  See `TaskRepo::list_open_for_owner`.
pub async fn list_open_tasks() -> Result<Vec<MyDayTask>, UiError> {
    get_json("/tasks/all").await
}

pub async fn create_task(node_id: NodeId, req: &CreateTaskRequest) -> Result<Task, UiError> {
    post_json(&format!("/nodes/{node_id}/tasks"), req)
        .await
        .inspect(|_| crate::usage::did(common::usage::Action::TaskAdded))
}

pub async fn update_task(task_id: TaskId, req: &UpdateTaskRequest) -> Result<Task, UiError> {
    // A change of state carries the reader's own day: a task that becomes
    // Waiting is stamped with it (#455).
    let mut req = req.clone();
    if req.status.is_some() && req.today.is_none() {
        req.today = Some(crate::components::format_helpers::local_today());
    }
    let req = &req;
    let saved: Task = patch_json(&format!("/tasks/{task_id}"), req).await?;
    // One reading with the API's count of a token's update.
    for action in common::usage::Action::of_task_update(req) {
        crate::usage::did(action);
    }
    Ok(saved)
}

pub async fn delete_task(task_id: TaskId) -> Result<(), UiError> {
    delete_empty(&format!("/tasks/{task_id}")).await
}

/// `POST /api/tasks/:id/restore` — un-delete a soft-deleted task (undo toast).
pub async fn restore_task(task_id: TaskId) -> Result<Task, UiError> {
    post_json(&format!("/tasks/{task_id}/restore"), &serde_json::json!({})).await
}

pub async fn reorder_tasks(entries: &[(TaskId, i32)]) -> Result<(), UiError> {
    let req = ReorderTasksRequest {
        tasks: entries
            .iter()
            .map(|(id, order)| ReorderTaskEntry {
                id: *id,
                sort_order: *order,
            })
            .collect(),
    };
    put_empty("/tasks/reorder", &req).await
}

/// The dashboard's cards. `today` is the reader's own day (S12b): a
/// card's next milestone is read from it, and the server never guesses
/// one. A date, not typed text, so it may ride in the query string.
pub async fn fetch_project_dashboard(today: Date) -> Result<Vec<ProjectDashboardEntry>, UiError> {
    get_json(&format!("/dashboard/projects?today={today}")).await
}

pub async fn fetch_my_day(date: Date) -> Result<Vec<MyDayTask>, UiError> {
    get_json(&format!("/my-day?date={date}")).await
}

/// How many of the reader's tasks were completed on `day`, by their own
/// clock: from its midnight to the next one.
pub async fn fetch_done_count(day: Date) -> Result<u32, UiError> {
    use crate::components::format_helpers::place_in_time;
    let from = place_in_time(day, None);
    let to = place_in_time(day.next_day().unwrap_or(day), None);
    let done: common::task::DoneCount =
        get_json(&format!("/tasks/done-count?from={from}&to={to}")).await?;
    Ok(done.count)
}

pub async fn fetch_calendar_tasks(year: i32, month: u32) -> Result<Vec<MyDayTask>, UiError> {
    get_json(&format!("/calendar?year={year}&month={month}")).await
}
