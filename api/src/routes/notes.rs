use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, patch, post},
};
use chrono::{DateTime, NaiveDate, Utc};
use common::{
    auth::AuthClaims,
    id::{NodeId, NoteId},
    note::{
        CreateFeedNoteRequest, CreateNoteRequest, FeedNote, Note, NoteFeedParams, NoteSort,
        ReaderNote, SavedNote, UpdateNoteRequest,
    },
};
use garde::Validate;
use uuid::Uuid;

use crate::{
    auth::permissions::{is_admin, require_editor, require_viewer, subject_scope},
    error::ApiError,
    repo::note::{NoteActor, NoteFeedFilter},
    state::AppState,
};

/// Mounts under `/nodes/:node_id/notes`
pub fn node_note_router() -> Router<AppState> {
    Router::new().route("/", get(list_notes).post(create_note))
}

/// Mounts under `/notes`
pub fn note_router() -> Router<AppState> {
    Router::new()
        .route("/", post(create_note_on_node))
        .route("/feed", get(note_feed).post(note_feed_posted))
        .route("/{note_id}", patch(update_note).delete(delete_note))
        .route("/{note_id}/restore", post(restore_note))
}

/// The caller, as the note repo's rights rules read them
/// (`repo::note::author_may_write`).
fn actor(claims: &AuthClaims) -> NoteActor<'_> {
    NoteActor {
        subject: &claims.sub,
        admin: is_admin(claims),
    }
}

// ── Handlers ───────────────────────────────────────────────────────────────────

/// GET /nodes/:id/notes — list all notes for a node, newest first, each
/// with what the caller may do to it (`may_edit`, `may_remove`: the write
/// routes' own rules, so the page offers a button only where it works).
async fn list_notes(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(node_id): Path<Uuid>,
) -> Result<Json<Vec<ReaderNote>>, ApiError> {
    require_viewer(state.permissions.as_ref(), &claims, NodeId(node_id)).await?;
    let mut notes = state
        .notes
        .list_for_node(NodeId(node_id), actor(&claims))
        .await?;
    name_mentions(&state, &claims, notes.iter_mut()).await?;
    Ok(Json(notes))
}

/// Fill in the people each note mentions, as the caller may know them
/// (S9). SECURITY: called after the route's own check that the caller
/// may read these notes, and always for the caller in person.
async fn name_mentions<'a>(
    state: &AppState,
    claims: &AuthClaims,
    notes: impl Iterator<Item = &'a mut ReaderNote>,
) -> Result<(), ApiError> {
    let notes: Vec<&mut ReaderNote> = notes.collect();
    // Each with the ids its own text holds (see `MentionRepo::for_node`).
    let asked: Vec<(NoteId, Vec<common::id::PersonId>)> = notes
        .iter()
        .map(|n| (n.note.id, common::mention::mentioned_ids(&n.note.body)))
        .collect();
    let mut named = state.mentions.for_notes(&asked, &claims.sub).await?;
    for note in notes {
        note.mentions = named.remove(&note.note.id).unwrap_or_default();
    }
    Ok(())
}

/// A note just written, with the people it mentions as its writer may
/// know them.
async fn saved(state: &AppState, claims: &AuthClaims, note: Note) -> Result<SavedNote, ApiError> {
    let mentions = state
        .mentions
        .for_notes(
            &[(note.id, common::mention::mentioned_ids(&note.body))],
            &claims.sub,
        )
        .await?
        .remove(&note.id)
        .unwrap_or_default();
    Ok(SavedNote { note, mentions })
}

/// POST /nodes/:id/notes — create a note.
async fn create_note(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(node_id): Path<Uuid>,
    Json(req): Json<CreateNoteRequest>,
) -> Result<(StatusCode, Json<SavedNote>), ApiError> {
    require_editor(state.permissions.as_ref(), &claims, NodeId(node_id)).await?;
    req.validate()
        .map_err(|e| ApiError::Validation(e.to_string()))?;

    let note = state
        .notes
        .create(NodeId(node_id), &claims.sub, req)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(saved(&state, &claims, note).await?),
    ))
}

/// POST /notes — the Notes page's compose box: a note on the node named in
/// the body, which needs editor rights on it. Every note has a node (§9.2);
/// a request without one is refused (422) — quick thoughts are captures
/// (`/captures`, #234).
async fn create_note_on_node(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(req): Json<CreateFeedNoteRequest>,
) -> Result<(StatusCode, Json<SavedNote>), ApiError> {
    require_editor(state.permissions.as_ref(), &claims, req.node_id).await?;
    req.validate()
        .map_err(|e| ApiError::Validation(e.to_string()))?;
    let note = state
        .notes
        .create(req.node_id, &claims.sub, req.note)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(saved(&state, &claims, note).await?),
    ))
}

/// PATCH /notes/:note_id — edit an existing note: its author only, while
/// they can still write on its node.
async fn update_note(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(note_id): Path<Uuid>,
    Json(req): Json<UpdateNoteRequest>,
) -> Result<Json<SavedNote>, ApiError> {
    req.validate()
        .map_err(|e| ApiError::Validation(e.to_string()))?;

    let note = state
        .notes
        .update(NoteId(note_id), actor(&claims), req)
        .await?;
    Ok(Json(saved(&state, &claims, note).await?))
}

/// DELETE /notes/:note_id — delete a note: its author while they can still
/// write on its node, or an owner of the node.
async fn delete_note(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(note_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    state.notes.delete(NoteId(note_id), actor(&claims)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// POST /notes/:note_id/restore — un-delete a soft-deleted note (delete's
/// authorization). Backs the undo toast.
async fn restore_note(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(note_id): Path<Uuid>,
) -> Result<Json<SavedNote>, ApiError> {
    let note = state.notes.restore(NoteId(note_id), actor(&claims)).await?;
    Ok(Json(saved(&state, &claims, note).await?))
}

/// GET /notes/feed — notes with node titles, filtered + sorted per query params
/// (node_id, from, to, q, sort). Admins see all owners' notes. Kept for
/// tabs opened before 3.43; the app now posts.
async fn note_feed(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    axum::extract::Query(params): axum::extract::Query<NoteFeedParams>,
) -> Result<Json<Vec<FeedNote>>, ApiError> {
    feed_for(&state, &claims, params).await
}

/// POST /notes/feed — the same feed, with the filter (and its typed text)
/// in the body: a query string reaches the proxy's error log and the
/// browser's history (2026-12-03).
async fn note_feed_posted(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(params): Json<NoteFeedParams>,
) -> Result<Json<Vec<FeedNote>>, ApiError> {
    feed_for(&state, &claims, params).await
}

async fn feed_for(
    state: &AppState,
    claims: &AuthClaims,
    params: NoteFeedParams,
) -> Result<Json<Vec<FeedNote>>, ApiError> {
    let owner_id = subject_scope(claims);

    // Bound the feed query (was unbounded — a full-table scan, and the admin
    // path returns every owner's notes). Generous cap avoids truncating a
    // realistic personal feed; true "load more" pagination is a UI follow-up.
    let per_page = i64::from(params.per_page.unwrap_or(200).clamp(1, 1000));

    let filter = NoteFeedFilter {
        node_id: params
            .node_id
            .as_deref()
            .and_then(|s| Uuid::parse_str(s).ok())
            .map(NodeId),
        from: params.from.as_deref().and_then(parse_date_start),
        to: params.to.as_deref().and_then(parse_date_end),
        q: params.q.filter(|s| !s.trim().is_empty()),
        sort: NoteSort::from_param(params.sort.as_deref()),
        limit: per_page,
        offset: i64::from(params.page.unwrap_or(1).max(1) - 1) * per_page,
    };

    let mut feed = state.notes.feed(owner_id, actor(claims), &filter).await?;
    // The feed is what the caller may read; the names are for the caller
    // in person, an admin included (S9).
    name_mentions(state, claims, feed.iter_mut().map(|f| &mut f.note)).await?;
    Ok(Json(feed))
}

/// Parse a `YYYY-MM-DD` date as the inclusive start-of-day (UTC).
fn parse_date_start(s: &str) -> Option<DateTime<Utc>> {
    let d = NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
    d.and_hms_opt(0, 0, 0).map(|dt| dt.and_utc())
}

/// Parse a `YYYY-MM-DD` date as the exclusive end bound = start of the next day
/// (UTC), so the upper bound is inclusive of the whole given day.
fn parse_date_end(s: &str) -> Option<DateTime<Utc>> {
    let d = NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?.succ_opt()?;
    d.and_hms_opt(0, 0, 0).map(|dt| dt.and_utc())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_start_is_midnight_utc() {
        assert_eq!(
            parse_date_start("2026-05-30").map(|d| d.to_rfc3339()),
            Some("2026-05-30T00:00:00+00:00".to_string())
        );
    }

    #[test]
    fn date_end_is_next_day_midnight() {
        assert_eq!(
            parse_date_end("2026-05-30").map(|d| d.to_rfc3339()),
            Some("2026-05-31T00:00:00+00:00".to_string())
        );
    }

    #[test]
    fn invalid_dates_return_none() {
        assert!(parse_date_start("nonsense").is_none());
        assert!(parse_date_end("2026-13-99").is_none());
    }

    #[test]
    fn sort_param_parsing() {
        assert_eq!(NoteSort::from_param(Some("oldest")), NoteSort::Oldest);
        assert_eq!(NoteSort::from_param(Some("updated")), NoteSort::Updated);
        assert_eq!(NoteSort::from_param(Some("newest")), NoteSort::Newest);
        assert_eq!(NoteSort::from_param(None), NoteSort::Newest);
        assert_eq!(NoteSort::from_param(Some("garbage")), NoteSort::Newest);
    }
}
