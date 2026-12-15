//! The debrief after a call (#457): `POST /api/nodes/{node_id}/debrief`.
//!
//! SECURITY:
//! - Order of checks: the request alone (422, before any lookup); editor
//!   rights on the node (403, as every node write); the kind (a Project,
//!   422); the event named, through `events::reach` and on this node (a
//!   hidden event, or one on another node, is the same 404 as a missing
//!   one); then one transaction.
//! - No new rule of sight: each write keeps its own. The note and the
//!   tasks are the caller's; a party is the caller's own, matched by id and
//!   caller in its insert (another account's is a 404 and rolls the whole
//!   debrief back); the Brief carries its version (412).
//! - An API token with `events:write` may write one (#487, owner decision
//!   2026-12-15), within `common::api_token::debrief_refusal`: its call is
//!   named, no Brief, and tasks only with `tasks:write`. That check reads
//!   the scopes and the request alone, before any lookup. Its note is
//!   marked as a token's.
//! - The text is user content: never logged. A refusal names a field and
//!   a limit, never a value.

use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::post,
};
use common::{
    api_token::{DebriefRefusal, debrief_refusal},
    auth::AuthClaims,
    debrief::{Call, DebriefRequest, DebriefSaved, plan},
    id::NodeId,
    ontology::Capability,
    webhook::EVENT_TASK_CREATED,
};
use uuid::Uuid;

use crate::{
    auth::{
        api_token::TokenCaller,
        permissions::{missing, require_editor},
    },
    error::ApiError,
    repo::activity::ActivityActor,
    routes::{capability::require_capability, events::reach},
    state::AppState,
    webhook_dispatch::dispatch_task_event,
};

const EVENT: &str = "event";

/// `/api/nodes/{node_id}/debrief`
pub fn node_router() -> Router<AppState> {
    Router::new().route("/", post(debrief))
}

async fn debrief(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<TokenCaller>>,
    Path(node_id): Path<Uuid>,
    Json(req): Json<DebriefRequest>,
) -> Result<(StatusCode, Json<DebriefSaved>), ApiError> {
    let node = NodeId(node_id);
    // 1. The request alone: nothing about the node is looked at yet.
    if let Some(Extension(token)) = &caller {
        match debrief_refusal(&token.scopes, &req) {
            Some(r @ DebriefRefusal::Tasks) => {
                return Err(ApiError::Forbidden(r.says().to_string()));
            }
            Some(r) => return Err(ApiError::Validation(r.says().to_string())),
            None => {}
        }
    }
    plan(&req, None).map_err(|e| ApiError::Validation(e.to_string()))?;
    // 2. Rights, then 3. the kind.
    require_editor(state.permissions.as_ref(), &claims, node).await?;
    require_capability(&state, node, Capability::Tasks).await?;
    if req.brief.is_some() {
        require_capability(&state, node, Capability::Brief).await?;
    }
    // 4. The call, seen by the caller and on this node.
    let stored = match req.event_id {
        Some(id) => {
            let (stored, _) = reach(&state, &claims, id).await?;
            if stored.event.node_id != Some(node) {
                return Err(missing(EVENT));
            }
            Some(stored)
        }
        None => None,
    };
    let call = stored.as_ref().map(|s| Call {
        id: s.event.id,
        title: &s.event.title,
        on_day: s.event.on_day,
    });
    let planned = plan(&req, call).map_err(|e| ApiError::Validation(e.to_string()))?;
    let made = state
        .debriefs
        .record(
            node,
            &ActivityActor::from_claims(&claims),
            planned,
            caller.map(|Extension(t)| t.via()).as_ref(),
        )
        .await?;
    // A task made here is told as any task made: to its author's hooks,
    // while they can see the Project.
    for task in made.we_owe.iter().chain(&made.they_owe) {
        dispatch_task_event(
            state.webhooks.clone(),
            state.nodes.clone(),
            EVENT_TASK_CREATED,
            node,
            &claims.sub,
            &task.owner_id,
        );
    }
    Ok((
        StatusCode::CREATED,
        Json(DebriefSaved {
            note: made.note.map(|n| n.id),
            we_owe: made.we_owe.iter().map(|t| t.id).collect(),
            they_owe: made.they_owe.iter().map(|t| t.id).collect(),
            brief: made.brief.is_some(),
        }),
    ))
}
