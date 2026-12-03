use common::{
    id::SearchPresetId,
    search::{CreateSearchPresetRequest, SearchPreset, SearchResponse},
};

use super::{delete_empty, get_json, post_json};
use crate::error::UiError;

/// Search nodes.
///
/// - `status`: optional status filter (`Some("published")` etc.)
/// - `node_type`: optional node-type filter (`Some("article")` etc.)
/// - `tag_ids`: zero or more tag UUIDs to filter by
/// - `tag_op`: `"or"` (default) or `"and"` — how to combine multiple tags
/// - `sort`: optional sort order (`"relevance"`, `"updated_desc"`, `"updated_asc"`,
///   `"title_asc"`, `"title_desc"`)
/// - `updated_after` / `updated_before`: optional date bounds in `YYYY-MM-DD` format
#[allow(clippy::too_many_arguments)]
pub async fn search_nodes(
    q: &str,
    fuzzy: bool,
    status: Option<&str>,
    node_type: Option<&str>,
    tag_ids: &[uuid::Uuid],
    tag_op: &str,
    sort: Option<&str>,
    updated_after: Option<&str>,
    updated_before: Option<&str>,
    page: u32,
    per_page: u32,
) -> Result<SearchResponse, UiError> {
    // The typed text goes in a body, never in a URL: a query string
    // reaches the proxy's error log and the browser's history (2026-12-03).
    let tag_ids = (!tag_ids.is_empty()).then(|| {
        tag_ids
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",")
    });
    let body = serde_json::json!({
        "q": q,
        "fuzzy": fuzzy,
        "page": page,
        "per_page": per_page,
        "status": status,
        "node_type": node_type,
        "tag_ids": tag_ids,
        "tag_op": tag_ids.as_ref().map(|_| tag_op),
        "sort": sort,
        "updated_after": updated_after,
        "updated_before": updated_before,
    });
    post_json("/search", &body).await
}

/// Lightweight wrapper for the node picker — returns up to 8 results for `q`.
/// Returns an empty list when `q` is blank (callers should skip the call in
/// that case anyway, but this is a safe fallback).
pub async fn node_picker_search(q: &str) -> Result<Vec<common::search::SearchResult>, UiError> {
    if q.trim().is_empty() {
        return Ok(vec![]);
    }
    search_nodes(
        q,
        false,
        None,
        None,
        &[],
        "or",
        Some("title_asc"),
        None,
        None,
        1,
        8,
    )
    .await
    .map(|r| r.results)
}

// ── Search presets ─────────────────────────────────────────────────────────────

pub async fn fetch_search_presets() -> Result<Vec<SearchPreset>, UiError> {
    get_json("/search-presets").await
}

pub async fn create_search_preset(
    req: &CreateSearchPresetRequest,
) -> Result<SearchPreset, UiError> {
    post_json("/search-presets", req).await
}

pub async fn delete_search_preset(id: SearchPresetId) -> Result<(), UiError> {
    delete_empty(&format!("/search-presets/{id}")).await
}

/// Title lookup for the node pickers (`GET /nodes/lookup`): nodes whose
/// title contains `q`, exact > prefix > other. Unlike [`node_picker_search`]
/// (full-text, kept for the command palette) it matches partial words and
/// never body text.
/// `only_type` keeps the hits to one node kind, server-side (#216: the
/// task pickers offer only Projects).
pub async fn lookup_nodes(
    q: &str,
    only_type: Option<&'static str>,
) -> Result<Vec<common::node::NodeLookupHit>, UiError> {
    if q.trim().is_empty() {
        return Ok(vec![]);
    }
    // In a body, never in a URL (2026-12-03).
    post_json(
        "/nodes/lookup",
        &serde_json::json!({ "q": q, "limit": 8, "node_type": only_type }),
    )
    .await
}
