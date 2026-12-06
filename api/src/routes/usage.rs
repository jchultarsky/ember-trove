//! Anonymous usage counters (`common::usage`).
//!
//! `POST /usage`: any signed-in person's browser adds a batch to today's
//! counts. The caller is not recorded. Unknown names are dropped, not
//! refused, so a tab from another release keeps working; the body is capped
//! at `MAX_BODY_BYTES`.
//!
//! `GET /admin/usage?days=N`: the totals, for an admin.

use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Query, State},
    http::StatusCode,
    routing::{get, post},
};
use common::{
    auth::AuthClaims,
    usage::{MAX_BODY_BYTES, UsageBatch, UsageReport, report_days, tally},
};
use serde::Deserialize;

use crate::{auth::permissions::require_admin, error::ApiError, state::AppState};

/// Mounts under `/usage`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", post(record))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
}

/// Mounts under `/admin/usage`.
pub fn admin_router() -> Router<AppState> {
    Router::new().route("/", get(report))
}

/// POST /usage — add a batch to today's counts. 204 whatever it held.
async fn record(
    State(state): State<AppState>,
    Json(batch): Json<UsageBatch>,
) -> Result<StatusCode, ApiError> {
    let folded = tally(&batch);
    if !folded.is_empty() {
        state.usage.record(&folded).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
struct ReportQuery {
    days: Option<i32>,
}

/// GET /admin/usage — the totals of the last `days` days (90 by default).
async fn report(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Query(q): Query<ReportQuery>,
) -> Result<Json<UsageReport>, ApiError> {
    require_admin(&claims)?;
    Ok(Json(state.usage.report(report_days(q.days)).await?))
}
