//! `/recent`: the caller's Recent list (#422; owner decision of 2026-12-06).
//!
//! SECURITY: always the caller's own list (`claims.sub`, no admin bypass for
//! whose it is); a node is recorded only after `require_viewer`, and the
//! list answers only nodes the caller may open now (`subject_scope`). No
//! token may call these routes (`common::api_token::ROUTES` lists none).

use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    routing::{get, post, put},
};
use common::{
    auth::AuthClaims,
    id::NodeId,
    recent::{RecentNode, SeedRecent},
};
use uuid::Uuid;

use crate::{
    auth::permissions::{require_viewer, subject_scope},
    error::ApiError,
    state::AppState,
};

/// Mounts under `/recent`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_recent))
        .route("/seed", post(seed_recent))
        .route("/{node_id}", put(record_recent))
}

/// GET /recent: the newest entries the caller can still open, with each
/// node's current title.
async fn list_recent(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<Vec<RecentNode>>, ApiError> {
    Ok(Json(
        state
            .recent
            .list(&claims.sub, subject_scope(&claims))
            .await?,
    ))
}

/// PUT /recent/{node_id}: the caller opened this node. The rights check is
/// the node page's own (`require_viewer`), so nothing about a node the
/// caller can't open is learned or written.
async fn record_recent(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(node_id): Path<Uuid>,
) -> Result<Json<Vec<RecentNode>>, ApiError> {
    let node = NodeId(node_id);
    require_viewer(state.permissions.as_ref(), &claims, node).await?;
    Ok(Json(
        state
            .recent
            .record(&claims.sub, node, subject_scope(&claims))
            .await?,
    ))
}

/// POST /recent/seed: a browser's old list, sent once. The ids go behind
/// the account's entries and never move one; a node the caller can't open
/// is skipped in the statement itself.
async fn seed_recent(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(req): Json<SeedRecent>,
) -> Result<Json<Vec<RecentNode>>, ApiError> {
    let ids = req
        .checked()
        .map_err(|e| ApiError::Validation(e.to_string()))?;
    Ok(Json(
        state
            .recent
            .seed(&claims.sub, ids, subject_scope(&claims))
            .await?,
    ))
}
