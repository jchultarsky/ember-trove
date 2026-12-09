//! `/dashboard/quiet`: the review of quiet projects (#443, readiness
//! slice 1; owner decisions of 2026-12-08).
//!
//! SECURITY: the caller's own projects only (`claims.sub`, no admin
//! bypass); a project shared with them is never listed and never kept. A
//! foreign or missing id is the same 404. No token may call these routes
//! (`common::api_token::ROUTES` lists none). Parking itself is the
//! existing `PUT /nodes/{id}/project-state`, with its own rights check.

use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    routing::{get, put},
};
use common::{
    auth::AuthClaims,
    id::NodeId,
    quiet::{QuietReview, review},
    when::Timestamp,
};
use uuid::Uuid;

use crate::{error::ApiError, state::AppState};

/// Mounts under `/dashboard/quiet`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_quiet))
        .route("/{node_id}/keep", put(keep_active))
}

async fn read(state: &AppState, owner: &str) -> Result<QuietReview, ApiError> {
    let candidates = state.quiet.candidates(owner).await?;
    Ok(review(candidates, Timestamp::now()))
}

/// GET /dashboard/quiet: the caller's own active projects nobody has
/// touched for `QUIET_AFTER_DAYS`, the longest quiet first.
async fn list_quiet(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<QuietReview>, ApiError> {
    Ok(Json(read(&state, &claims.sub).await?))
}

/// PUT /dashboard/quiet/{node_id}/keep: keep one of the caller's own
/// projects active; it leaves the review until it has been quiet for
/// another period. Answers the review.
async fn keep_active(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(node_id): Path<Uuid>,
) -> Result<Json<QuietReview>, ApiError> {
    if !state.quiet.keep(&claims.sub, NodeId(node_id)).await? {
        return Err(ApiError::NotFound("project not found".to_string()));
    }
    Ok(Json(read(&state, &claims.sub).await?))
}
