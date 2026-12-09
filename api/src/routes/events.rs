//! `/events` and `/nodes/{id}/events` (S11a, #379; ONTOLOGY §10, §11).
//!
//! SECURITY: an event has one of two rules of sight, by whether it is on
//! a node (owner decision, 2026-11-30).
//! - **On a node** it follows the node: read by whoever can view the
//!   node, written by its editors, an admin included as for a task.
//! - **On no node** it is its author's alone. `claims.sub` is compared;
//!   the admin role is never asked.
//!
//! To anyone else an event reads exactly like a missing one, on every
//! route ([`reach`]). The order of every write is: what the request
//! alone can be refused for; then the event and the caller's rights on
//! it; then the destination node (rights before its kind); then the move
//! rule (`common::event::move_needs`); then the repo, whose statement
//! matches what these checks saw (`Seen`).
//!
//! Nothing about an event goes to History's log, a webhook or the
//! activity log.

use axum::{
    Extension, Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::get,
};
use common::when::Date;
use common::{
    auth::AuthClaims,
    event::{
        EventInput, EventList, EventPerson, EventUpdate, ListedEvent, MAX_WINDOW_DAYS, MoveNeeds,
        NOT_YOURS_TO_DETACH, NOT_YOURS_TO_MOVE, NodeOf, WRONG_KIND, kind_holds_events, may_detach,
        move_needs, normalize,
    },
    id::{EventId, NodeId, PersonId},
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    auth::permissions::{
        can_view, is_admin, missing, or_missing_row, require_editor, require_resource_owner,
        require_viewer,
    },
    error::ApiError,
    repo::event::{NodeFacts, Seen, StoredEvent},
    state::AppState,
};

const EVENT: &str = "event";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_events).post(create_event))
        .route(
            "/{id}",
            get(get_event).put(update_event).delete(delete_event),
        )
        .route(
            "/{id}/people/{person_id}",
            axum::routing::put(add_person).delete(remove_person),
        )
        .route(
            "/{id}/no-debrief-needed",
            axum::routing::put(mark_no_debrief).delete(unmark_no_debrief),
        )
}

/// `GET /events?from=&to=`: days, both included. Nothing typed is in a
/// query string; a day is not text a person wrote.
#[derive(Debug, Deserialize)]
struct Window {
    from: Date,
    to: Date,
}

/// The event, for a caller who may see it; for anyone else the same 404
/// as an id that doesn't exist. With it, whether the caller may change
/// it.
pub(crate) async fn reach(
    state: &AppState,
    claims: &AuthClaims,
    id: EventId,
) -> Result<(StoredEvent, bool), ApiError> {
    let stored = state.events.get(id).await.map_err(or_missing_row(EVENT))?;
    let may_edit = match stored.event.node_id {
        // SECURITY: no admin bypass. Only its author reaches it.
        None => {
            if stored.event.owner_id != claims.sub {
                return Err(missing(EVENT));
            }
            true
        }
        Some(node) => {
            if !can_view(state.permissions.as_ref(), claims, node).await? {
                return Err(missing(EVENT));
            }
            match require_editor(state.permissions.as_ref(), claims, node).await {
                Ok(()) => true,
                Err(ApiError::Forbidden(_)) => false,
                Err(e) => return Err(e),
            }
        }
    };
    Ok((stored, may_edit))
}

/// What the rights check saw, for the statement that writes.
fn seen<'a>(stored: &StoredEvent, claims: &'a AuthClaims) -> Seen<'a> {
    Seen {
        node: stored.event.node_id,
        private_to: stored.event.node_id.is_none().then_some(&*claims.sub),
    }
}

/// The caller may put an event on `node`: an editor of it, and it is a
/// Project or an Area. Rights first, so the kind's 422 tells a stranger
/// nothing.
pub(crate) async fn destination(
    state: &AppState,
    claims: &AuthClaims,
    node: NodeId,
) -> Result<NodeFacts, ApiError> {
    require_editor(state.permissions.as_ref(), claims, node).await?;
    let facts = state.events.node_facts(node).await?;
    if !kind_holds_events(&facts.kind) {
        return Err(ApiError::Validation(WRONG_KIND.to_string()));
    }
    Ok(facts)
}

fn clean(input: EventInput) -> Result<EventInput, ApiError> {
    normalize(input).map_err(|e| ApiError::Validation(e.to_string()))
}

/// GET /events — the caller's calendar between two days: their own
/// events on no node, and those on nodes they own or were given. Bound
/// to the person: an admin's is not widened.
async fn list_events(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Query(window): Query<Window>,
) -> Result<Json<EventList>, ApiError> {
    let days = (window.to - window.from).whole_days();
    if !(0..=MAX_WINDOW_DAYS).contains(&days) {
        return Err(ApiError::Validation(format!(
            "the days asked for must be in order and at most {MAX_WINDOW_DAYS} apart"
        )));
    }
    Ok(Json(
        state
            .events
            .list(&claims.sub, window.from, window.to)
            .await?,
    ))
}

/// GET /nodes/{id}/events — a node's events, for whoever may view it.
pub(crate) async fn list_for_node(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(node_id): Path<Uuid>,
) -> Result<Json<EventList>, ApiError> {
    let node = NodeId(node_id);
    require_viewer(state.permissions.as_ref(), &claims, node).await?;
    Ok(Json(
        state
            .events
            .list_for_node(node, &claims.sub, is_admin(&claims))
            .await?,
    ))
}

/// POST /events — a new event, on a node the caller edits or on none.
async fn create_event(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(input): Json<EventInput>,
) -> Result<(StatusCode, Json<ListedEvent>), ApiError> {
    let input = clean(input)?;
    let (node_title, node_kind) = match input.node_id {
        Some(node) => {
            let facts = destination(&state, &claims, node).await?;
            (Some(facts.title), Some(facts.kind))
        }
        None => (None, None),
    };
    let event = state.events.create(&claims.sub, &input).await?;
    Ok((
        StatusCode::CREATED,
        Json(ListedEvent {
            event,
            node_title,
            node_kind,
            may_edit: true,
            // A new event names nobody yet, and nothing debriefs it.
            people: Vec::new(),
            debriefed: false,
            no_debrief_needed: false,
        }),
    ))
}

/// GET /events/{id}
async fn get_event(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<ListedEvent>, ApiError> {
    let (stored, may_edit) = reach(&state, &claims, EventId(id)).await?;
    // The caller's own people on it, and nobody else's.
    let people = state.events.people_of(EventId(id), &claims.sub).await?;
    let (debriefed, no_debrief_needed) = state.events.review_of(EventId(id), &claims.sub).await?;
    Ok(Json(ListedEvent {
        event: stored.event,
        node_title: stored.node_title,
        node_kind: stored.node_kind,
        may_edit,
        people,
        debriefed,
        no_debrief_needed,
    }))
}

/// PUT /events/{id} — the whole event, its node included, at the version
/// it was read.
async fn update_event(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Json(update): Json<EventUpdate>,
) -> Result<Json<ListedEvent>, ApiError> {
    let input = clean(update.event)?;
    let (stored, may_edit) = reach(&state, &claims, EventId(id)).await?;
    if !may_edit {
        // A viewer of its node: they see it, so this is a plain 403.
        return Err(ApiError::Forbidden("insufficient permission".to_string()));
    }
    let from = stored.event.node_id;
    let (node_title, node_kind) = if input.node_id == from {
        // Staying where it is: a node whose kind changed since keeps its
        // events editable (the tasks' exemption).
        (stored.node_title.clone(), stored.node_kind.clone())
    } else {
        let to = match input.node_id {
            Some(node) => Some((node, destination(&state, &claims, node).await?)),
            None => None,
        };
        let leaving = from.zip(stored.node_owner.as_deref());
        match move_needs(
            leaving.map(|(id, owner)| NodeOf { id, owner }),
            to.as_ref().map(|(id, facts)| NodeOf {
                id: *id,
                owner: &facts.owner,
            }),
        ) {
            MoveNeeds::Nothing => {}
            MoveNeeds::OwnerOfTheNodeItLeaves => {
                let owner = leaving.map_or("", |(_, owner)| owner);
                require_resource_owner(&claims, owner)
                    .map_err(|_| ApiError::Forbidden(NOT_YOURS_TO_MOVE.to_string()))?;
            }
            // SECURITY: no admin bypass. It becomes private to its
            // author, so only that author, on their own node.
            MoveNeeds::AuthorWhoOwnsTheNode => {
                let owner = leaving.map_or("", |(_, owner)| owner);
                if !may_detach(&claims.sub, &stored.event.owner_id, owner) {
                    return Err(ApiError::Forbidden(NOT_YOURS_TO_DETACH.to_string()));
                }
            }
        }
        match to {
            Some((_, facts)) => (Some(facts.title), Some(facts.kind)),
            None => (None, None),
        }
    };
    let event = state
        .events
        .update(
            EventId(id),
            seen(&stored, &claims),
            &input,
            update.expected_updated_at,
        )
        .await
        .map_err(or_missing_row(EVENT))?;
    let people = state.events.people_of(EventId(id), &claims.sub).await?;
    let (debriefed, no_debrief_needed) = state.events.review_of(EventId(id), &claims.sub).await?;
    Ok(Json(ListedEvent {
        event,
        node_title,
        node_kind,
        may_edit: true,
        people,
        debriefed,
        no_debrief_needed,
    }))
}

/// PUT /events/{id}/people/{person_id} — name one of the caller's own
/// People on an event they can see. Answers their people on it.
///
/// SECURITY: the event first (`reach`: a hidden one is a missing one),
/// then the person, who must be the caller's own. Seeing the event is
/// enough: a viewer of a shared node names their own people on its
/// events, for themself alone. No admin bypass on either half: the
/// rows are bound to `claims.sub`.
async fn add_person(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path((id, person_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<Vec<EventPerson>>, ApiError> {
    reach(&state, &claims, EventId(id)).await?;
    Ok(Json(
        state
            .events
            .add_person(EventId(id), PersonId(person_id), &claims.sub)
            .await?,
    ))
}

/// DELETE /events/{id}/people/{person_id} — take one of the caller's own
/// People off an event. A person the caller does not name there is the
/// same 404 as a person who doesn't exist.
async fn remove_person(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path((id, person_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<Vec<EventPerson>>, ApiError> {
    reach(&state, &claims, EventId(id)).await?;
    Ok(Json(
        state
            .events
            .remove_person(EventId(id), PersonId(person_id), &claims.sub)
            .await?,
    ))
}

/// PUT /events/{id}/no-debrief-needed — the caller says this call needs
/// no debrief (#460, D4): the weekly review stops asking them. Their mark
/// alone; nobody else's review changes.
///
/// SECURITY: `reach` first, so a hidden event is a missing one. Seeing
/// it is enough: the mark is the reader's own screen state.
async fn mark_no_debrief(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    reach(&state, &claims, EventId(id)).await?;
    state
        .events
        .set_no_debrief_needed(EventId(id), &claims.sub, true)
        .await
        .map_err(or_missing_row(EVENT))?;
    Ok(StatusCode::NO_CONTENT)
}

/// DELETE /events/{id}/no-debrief-needed — take the caller's mark off.
async fn unmark_no_debrief(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    reach(&state, &claims, EventId(id)).await?;
    state
        .events
        .set_no_debrief_needed(EventId(id), &claims.sub, false)
        .await
        .map_err(or_missing_row(EVENT))?;
    Ok(StatusCode::NO_CONTENT)
}

/// DELETE /events/{id}
async fn delete_event(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let (stored, may_edit) = reach(&state, &claims, EventId(id)).await?;
    if !may_edit {
        // `reach` let them see it, so this is a plain 403.
        return Err(ApiError::Forbidden("insufficient permission".to_string()));
    }
    state
        .events
        .delete(EventId(id), seen(&stored, &claims))
        .await
        .map_err(or_missing_row(EVENT))?;
    Ok(StatusCode::NO_CONTENT)
}
