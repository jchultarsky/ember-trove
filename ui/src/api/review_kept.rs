//! `/review/kept-tasks`: "Keep undated" in the weekly review's sweep
//! (#467).

use common::{id::TaskId, review::KeptTask};

use super::{get_json, put_action_json};
use crate::error::UiError;

/// The tasks the caller kept undated, and when.
pub async fn fetch_kept_tasks() -> Result<Vec<KeptTask>, UiError> {
    get_json("/review/kept-tasks").await
}

/// Keep one of the caller's own tasks out of the sweep for four weeks.
/// Answers the caller's keeps as they are now.
pub async fn keep_task_undated(id: TaskId) -> Result<Vec<KeptTask>, UiError> {
    put_action_json(&format!("/review/kept-tasks/{id}")).await
}
