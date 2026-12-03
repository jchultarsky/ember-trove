use axum::{Extension, Json, Router, extract::State, routing::get};
use common::{
    auth::AuthClaims,
    search::{SearchQuery, SearchResponse},
};

use crate::{auth::permissions::subject_scope, error::ApiError, state::AppState};

pub fn router() -> Router<AppState> {
    // POST carries the typed text in a body: a query string reaches the
    // proxy's error log and the browser's history (2026-12-03). The GET
    // stays for tabs opened before 3.43.
    Router::new().route("/", get(search).post(search_posted))
}

async fn search_posted(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(query): Json<SearchQuery>,
) -> Result<Json<SearchResponse>, ApiError> {
    run(&state, &claims, &query).await
}

async fn search(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    axum::extract::Query(query): axum::extract::Query<SearchQuery>,
) -> Result<Json<SearchResponse>, ApiError> {
    run(&state, &claims, &query).await
}

async fn run(
    state: &AppState,
    claims: &AuthClaims,
    query: &SearchQuery,
) -> Result<Json<SearchResponse>, ApiError> {
    // SECURITY: scope results to the caller's own content. Admins (subject =
    // None) search across all owners; everyone else is restricted to their sub.
    let subject = subject_scope(claims);
    let response = state.search.search(query, subject).await?;
    Ok(Json(response))
}
