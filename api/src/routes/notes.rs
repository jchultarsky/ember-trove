use axum::{
    Extension, Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, patch, post},
};
use common::when::Timestamp;
use common::{
    auth::AuthClaims,
    id::{NodeId, NoteId},
    note::{
        CreateFeedNoteRequest, CreateNoteRequest, FeedNote, Note, NoteFeedParams, NoteSort,
        NoteTrash, ReaderNote, SavedNote, UpdateNoteRequest,
    },
};
use garde::Validate;
use uuid::Uuid;

use crate::{
    auth::api_token::TokenCaller,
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
        .route("/feed", post(note_feed))
        .route("/trash", get(note_trash))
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
    for n in &mut notes {
        n.note.for_reader(&claims.sub);
    }
    Ok(Json(notes))
}

/// A note's date as sent, checked against the server's clock
/// (`common::note::date_refusal`). From the request alone.
fn check_date(dated_at: Option<Timestamp>) -> Result<(), ApiError> {
    match dated_at.and_then(|at| common::note::date_refusal(at, Timestamp::now())) {
        Some(why) => Err(ApiError::Validation(why.to_string())),
        None => Ok(()),
    }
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
async fn saved(
    state: &AppState,
    claims: &AuthClaims,
    mut note: Note,
) -> Result<SavedNote, ApiError> {
    // A node's owner may restore someone else's note: the token's name is
    // still the author's alone.
    note.for_reader(&claims.sub);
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

/// POST /nodes/:id/notes — create a note. Made with a token
/// (`notes:write`, #412 stage 2), the note is marked with it.
async fn create_note(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<TokenCaller>>,
    Path(node_id): Path<Uuid>,
    Json(req): Json<CreateNoteRequest>,
) -> Result<(StatusCode, Json<SavedNote>), ApiError> {
    require_editor(state.permissions.as_ref(), &claims, NodeId(node_id)).await?;
    req.validate()
        .map_err(|e| ApiError::Validation(e.to_string()))?;
    check_date(req.dated_at)?;

    let via = caller.map(|Extension(c)| c.via());
    let note = state
        .notes
        .create_via(NodeId(node_id), &claims.sub, req, via.as_ref())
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
    caller: Option<Extension<TokenCaller>>,
    Json(req): Json<CreateFeedNoteRequest>,
) -> Result<(StatusCode, Json<SavedNote>), ApiError> {
    require_editor(state.permissions.as_ref(), &claims, req.node_id).await?;
    req.validate()
        .map_err(|e| ApiError::Validation(e.to_string()))?;
    check_date(req.note.dated_at)?;
    let via = caller.map(|Extension(c)| c.via());
    let note = state
        .notes
        .create_via(req.node_id, &claims.sub, req.note, via.as_ref())
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(saved(&state, &claims, note).await?),
    ))
}

/// The body of `PATCH /notes/:note_id` as it arrived: whether a colour
/// and a version were sent decides a token's edit
/// (`common::api_token::note_edit_refusal`), and [`UpdateNoteRequest`]
/// can't say (its colour has a default).
#[derive(serde::Deserialize)]
struct UpdateNoteBody {
    body: String,
    #[serde(default)]
    color: Option<String>,
    /// Sent as null is not the same as not sent: null takes the note's
    /// date back to when it was written.
    #[serde(default, deserialize_with = "common::task::deser_double_opt")]
    dated_at: Option<Option<Timestamp>>,
    #[serde(default)]
    expected_updated_at: Option<common::when::Timestamp>,
}

/// PATCH /notes/:note_id — edit an existing note: its author only, while
/// they can still write on its node.
///
/// With a token (`notes:edit`, #520): the words and the date, of a note
/// typed in the app or not, at the version read. The mark becomes this
/// token's. A session's edit is as it was, and reads no version.
async fn update_note(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<TokenCaller>>,
    Path(note_id): Path<Uuid>,
    Json(sent): Json<UpdateNoteBody>,
) -> Result<Json<SavedNote>, ApiError> {
    // From the request alone, before anything is looked up.
    if caller.is_some()
        && let Some(why) = common::api_token::note_edit_refusal(
            sent.color.is_some(),
            sent.expected_updated_at.is_some(),
        )
    {
        return Err(ApiError::Validation(why.to_string()));
    }
    let req = UpdateNoteRequest {
        body: sent.body,
        color: sent
            .color
            .unwrap_or_else(|| common::note::DEFAULT_NOTE_COLOR.to_string()),
        dated_at: sent.dated_at,
    };
    req.validate()
        .map_err(|e| ApiError::Validation(e.to_string()))?;
    check_date(req.dated_at.flatten())?;

    let note = match (caller, sent.expected_updated_at) {
        (Some(Extension(token)), Some(expected)) => {
            state
                .notes
                .correct(
                    NoteId(note_id),
                    actor(&claims),
                    &req.body,
                    req.dated_at,
                    expected,
                    &token.via(),
                )
                .await?
        }
        // A token with no version was refused above.
        _ => {
            state
                .notes
                .update(NoteId(note_id), actor(&claims), req)
                .await?
        }
    };
    Ok(Json(saved(&state, &claims, note).await?))
}

/// The version a token's delete was decided at. In the query: a DELETE's
/// body is dropped by some clients and proxies, and an instant is no typed
/// text.
#[derive(serde::Deserialize)]
struct DeleteNoteParams {
    #[serde(default)]
    expected_updated_at: Option<Timestamp>,
}

/// DELETE /notes/:note_id — delete a note: its author while they can still
/// write on its node, or an owner of the node.
///
/// With a token (`notes:delete`): the same notes, typed in the app or
/// not, at the version read (owner decision, 2026-12-23). A session's
/// delete is as it was, and reads no version.
async fn delete_note(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<TokenCaller>>,
    Path(note_id): Path<Uuid>,
    Query(sent): Query<DeleteNoteParams>,
) -> Result<StatusCode, ApiError> {
    let id = NoteId(note_id);
    let log = super::nodes::state_actor(&claims, caller.is_some());
    if caller.is_none() {
        state.notes.delete(id, actor(&claims), &log).await?;
        return Ok(StatusCode::NO_CONTENT);
    }
    // From the request alone, before anything is looked up.
    let Some(expected) = sent.expected_updated_at else {
        return Err(ApiError::Validation(
            common::api_token::NOTE_DELETE_NEEDS_VERSION.to_string(),
        ));
    };
    state
        .notes
        .delete_at(id, actor(&claims), expected, &log)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// POST /notes/:note_id/restore — un-delete a soft-deleted note (delete's
/// authorization). Backs the undo toast and the trash page.
async fn restore_note(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(note_id): Path<Uuid>,
) -> Result<Json<SavedNote>, ApiError> {
    let log = super::nodes::state_actor(&claims, false);
    let note = state
        .notes
        .restore(NoteId(note_id), actor(&claims), &log)
        .await?;
    Ok(Json(saved(&state, &claims, note).await?))
}

/// GET /notes/trash — the caller's own deleted notes that they could still
/// restore, the last deleted first (2026-12-23). SECURITY: their own, an
/// admin's too; and closed to every token (not in `api_token::ROUTES`), as
/// the restore is.
async fn note_trash(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<NoteTrash>, ApiError> {
    let mut trash = state.notes.trash(actor(&claims)).await?;
    for n in &mut trash.notes {
        n.note.for_reader(&claims.sub);
    }
    Ok(Json(trash))
}

/// POST /notes/feed — notes with node titles, filtered and sorted
/// (node_id, from, to, q, sort). Admins see all owners' notes. The filter
/// (and its typed text) is in the body: a query string reaches the
/// proxy's error log and the browser's history (2026-12-03).
async fn note_feed(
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
    for f in &mut feed {
        f.note.note.for_reader(&claims.sub);
    }
    Ok(Json(feed))
}

/// The feed's lower bound, included: an instant (RFC 3339), or the start of
/// a `YYYY-MM-DD` day in UTC. The page sends instants, because only the
/// browser knows when its reader's day starts.
fn parse_date_start(s: &str) -> Option<Timestamp> {
    Timestamp::parse(s).or_else(|| common::when::parse_date(s).map(Timestamp::start_of))
}

/// The feed's upper bound, not included: an instant as it is, or the end of
/// a `YYYY-MM-DD` day in UTC, so the whole of that day is in.
fn parse_date_end(s: &str) -> Option<Timestamp> {
    Timestamp::parse(s).or_else(|| {
        common::when::parse_date(s)?
            .next_day()
            .map(Timestamp::start_of)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_start_is_midnight_utc() {
        assert_eq!(
            parse_date_start("2026-05-30").map(|d| d.rfc3339()),
            Some("2026-05-30T00:00:00Z".to_string())
        );
    }

    #[test]
    fn date_end_is_next_day_midnight() {
        assert_eq!(
            parse_date_end("2026-05-30").map(|d| d.rfc3339()),
            Some("2026-05-31T00:00:00Z".to_string())
        );
    }

    /// A reader in New York asks for their 22 December: it ends at 05:00
    /// UTC on the 23rd, and is not stretched by another day.
    #[test]
    fn an_instant_is_taken_as_it_is() {
        for parse in [parse_date_start, parse_date_end] {
            assert_eq!(
                parse("2026-12-23T00:00:00-05:00").map(|d| d.rfc3339()),
                Some("2026-12-23T05:00:00Z".to_string())
            );
        }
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
