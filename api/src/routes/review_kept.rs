//! `/review/kept-tasks`: "Keep undated" in the weekly review's sweep of
//! open tasks with no date (#467; owner decision of 2026-12-13).
//!
//! SECURITY: the caller's own rows and tasks only (`claims.sub`, no admin
//! bypass). A foreign, hidden, trashed or missing task is the same 404,
//! naming no id. No token may call these routes (`common::api_token::
//! ROUTES` lists none). Dating a task or flagging it is the existing
//! `PATCH /tasks/{id}`, with its own rights check.

use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    routing::{get, put},
};
use common::{auth::AuthClaims, id::TaskId, review::KeptTask};
use uuid::Uuid;

use crate::{error::ApiError, state::AppState};

/// Mounts under `/review/kept-tasks`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_kept))
        .route("/{task_id}", put(keep_undated))
}

/// GET /review/kept-tasks: the tasks the caller kept undated, and when.
async fn list_kept(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<Vec<KeptTask>>, ApiError> {
    Ok(Json(state.review_kept.list(&claims.sub).await?))
}

/// PUT /review/kept-tasks/{task_id}: keep one of the caller's own tasks
/// out of the sweep for `KEEP_UNDATED_DAYS`. Answers the caller's keeps.
async fn keep_undated(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(task_id): Path<Uuid>,
) -> Result<Json<Vec<KeptTask>>, ApiError> {
    if !state.review_kept.keep(&claims.sub, TaskId(task_id)).await? {
        return Err(ApiError::NotFound("task not found".to_string()));
    }
    Ok(Json(state.review_kept.list(&claims.sub).await?))
}
