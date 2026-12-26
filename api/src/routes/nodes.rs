use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Multipart, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::IntoResponse,
    routing::{delete, get, post},
};
use bytes::Bytes;
#[allow(unused_imports)]
use common::when::{Duration, Strf, Timestamp};
use common::{
    activity::{ActivityAction, ActivityEntry},
    attachment::Attachment,
    auth::AuthClaims,
    blockers::NodeBlockers,
    cascade::CascadePlan,
    edge::{EdgeType, EdgeWithTitles, Home, HomeNode, LinksCleared, NodeHome, SetHomeRequest},
    id::{NodeId, NodeVersionId, PermissionId, TagId},
    node::{
        CreateNodeRequest, DELETION_PREVIEW_MAX_NODES, Node, NodeDeletionPreview, NodeListParams,
        NodeListResponse, NodeLookupHit, NodeLookupParams, NodeTitleEntry, ProjectStatusCount,
        UpdateNodeRequest, ViewedNode,
    },
    node_version::{NEEDS_THROUGH, NodeVersion, VersionsDeleted},
    ontology::{Capability, allows, edge_kind_violation},
    permission::{GrantPermissionRequest, InviteRequest, Permission, PermissionRole},
    project_state::{DeclareProjectState, ProjectState, label_disagrees},
    project_status,
    tag::Tag,
    webhook::{EVENT_NODE_CREATED, EVENT_NODE_DELETED, EVENT_NODE_UPDATED},
};
use garde::Validate;
use serde_json::json;
use uuid::Uuid;

use crate::{
    auth::permissions::{
        guard_canonical_owner, is_admin, or_missing, or_missing_row, require_editor, require_owner,
        require_resource_owner, require_viewer, subject_scope,
    },
    error::ApiError,
    notify::maybe_notify_invite,
    repo::{activity::ActivityActor, node_version::Which},
    routes::capability::{refuse_unless, require_capability},
    state::AppState,
    webhook_dispatch::dispatch,
};
use common::wikilink::parse_wikilink_titles;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_nodes).post(create_node))
        .route("/titles", get(list_titles))
        .route("/lookup", post(lookup_titles))
        .route("/resolve-titles", post(resolve_titles))
        .route("/project-statuses", get(project_statuses))
        .route("/deletion-preview", get(deletion_preview))
        .route("/slug/{slug}", get(get_node_by_slug))
        .route("/{id}", get(get_node).put(update_node).delete(delete_node))
        .route("/{id}/neighbors", get(neighbors))
        .route("/{id}/backlinks", get(backlinks))
        .route("/{id}/edges", get(list_edges_for_node))
        .route("/{id}/blockers", get(list_blockers))
        .route("/{id}/edges/not-shown", delete(clear_links_not_shown))
        .route("/{id}/home", get(get_home).put(set_home))
        .route("/{id}/tags", get(list_tags_for_node))
        .route("/{id}/tags/{tag_id}", post(attach_tag).delete(detach_tag))
        .route(
            "/{id}/attachments",
            get(list_attachments)
                .post(upload_attachment)
                .layer(DefaultBodyLimit::max(common::attachment::MAX_BYTES)),
        )
        .route(
            "/{id}/permissions",
            get(list_permissions).post(grant_permission),
        )
        .route("/{id}/permissions/{perm_id}", delete(revoke_permission))
        .route("/{id}/invite", post(invite))
        .route("/{id}/export", get(export_node))
        .route("/{id}/activity", get(list_activity))
        .route("/{id}/events", get(crate::routes::events::list_for_node))
        .route(
            "/{id}/versions",
            get(list_versions).delete(delete_old_versions),
        )
        .route("/{id}/versions/{version_id}", delete(delete_version))
        .route("/{id}/versions/{version_id}/restore", post(restore_version))
        .route("/{id}/duplicate", post(duplicate_node))
        .route("/{id}/pin", axum::routing::put(set_pin))
        .route(
            "/{id}/project-state",
            axum::routing::put(declare_project_state),
        )
        .route("/{id}/project-state/cascade", get(cascade_preview))
}

#[derive(serde::Deserialize)]
struct SetPinRequest {
    pinned: bool,
}

/// `PUT /api/nodes/:id/pin` — toggle the pinned flag.  Used by the
/// v2.9.0 dashboard pin button.  Only the node owner / admin / editor
/// can set pin state.
async fn set_pin(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Json(req): Json<SetPinRequest>,
) -> Result<Json<Node>, ApiError> {
    require_editor(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    let node = state.nodes.set_pinned(NodeId(id), req.pinned).await?;
    Ok(Json(node))
}

/// `PUT /api/nodes/:id/project-state`: declare a Project's state (S6a;
/// ONTOLOGY §4.1): active, parked, complete or cancelled. The body names
/// the state, never "toggle", so a request sent twice says the same thing.
///
/// Its own route, not a field of `PUT /nodes/:id`: an autosave can then
/// never restamp the declaration, and the cascade's confirmation rides on
/// it.
///
/// **The cascade** (S6b). Closing a project closes what is under it. A
/// change to complete or cancelled that would close a sub-Project or
/// cancel a task needs `confirm`, the token of the plan the caller was
/// shown (`GET …/project-state/cascade`); without it, or when what is
/// under the project has changed since, the answer is **412** and nothing
/// is written. There is no way to close a project around its cascade.
/// A change back to active or parked is refused (**422**) while the
/// project's home is a closed Project the caller can view (S6c).
///
/// SECURITY: an editor of the node, checked first; only then the kind
/// (§3.2, 422) and anything about what is under it (412), so no answer
/// tells a stranger about a node. The repo acts for the caller's own
/// account: the cascade closes only where they hold a grant of their own,
/// and the admin role opens this route and nothing below it. It writes
/// History in the same transaction and removes the caller's **own** Focus
/// entries on what closed. Nothing about Focus is logged, sent to a
/// webhook or returned.
async fn declare_project_state(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<crate::auth::api_token::TokenCaller>>,
    Path(id): Path<Uuid>,
    Json(req): Json<DeclareProjectState>,
) -> Result<Json<Node>, ApiError> {
    let id = NodeId(id);
    let token = caller.map(|Extension(c)| c);
    // A token's close needs `projects:close` (#465). Decided from its
    // scopes and the state asked for alone, before the node is looked at,
    // so the refusal says nothing about the node.
    if let Some(t) = &token
        && let Some(why) = common::api_token::state_change_refusal(&t.scopes, req.state)
    {
        return Err(ApiError::Forbidden(why.to_string()));
    }
    require_editor(state.permissions.as_ref(), &claims, id).await?;
    require_capability(&state, id, Capability::ProjectStatus).await?;
    let actor = state_actor(&claims, token.is_some());
    let outcome = if token.is_some() && req.state.is_terminal() && req.confirm.is_none() {
        token_close(&state, &claims, id, req.state, &actor).await?
    } else {
        state
            .nodes
            .set_project_state(
                id,
                req.state,
                req.confirm.as_deref(),
                &actor,
                is_admin(&claims),
            )
            .await?
    };
    let node = outcome.node;
    // Usage: a token's park is counted as the app counts its own.
    if token.is_some()
        && let Some(action) = common::usage::Action::of_project_state(req.state)
    {
        state.count_token_action(action);
    }
    // After the commit. A project whose state changed is updated, told to
    // its own owner's hooks (the master only when it was written: a
    // repeat of a declared state is no update). A project whose tasks
    // were cancelled has had tasks updated, told to those tasks' owners'
    // hooks, as every task event is: only to an owner who can still see
    // the project (`dispatch_task_event`). One event per project and owner,
    // not per task: the payload names the node, not the task.
    if outcome.wrote {
        dispatch(
            state.webhooks.clone(),
            EVENT_NODE_UPDATED,
            Some(node.id),
            &claims.sub,
            &node.owner_id,
        );
    }
    for touched in &outcome.closed {
        dispatch(
            state.webhooks.clone(),
            EVENT_NODE_UPDATED,
            Some(touched.id),
            &claims.sub,
            &touched.owner_id,
        );
    }
    for touched in &outcome.cancelled_on {
        crate::webhook_dispatch::dispatch_task_event(
            state.webhooks.clone(),
            state.nodes.clone(),
            common::webhook::EVENT_TASK_UPDATED,
            touched.id,
            &claims.sub,
            &touched.owner_id,
        );
    }
    Ok(Json(node))
}

/// Who declared a state, as History says it: the caller, and "via an API
/// token" on every entry the write makes (the master, each closed
/// sub-Project, the cascade's entries) when a token made it (#465). Never
/// the token's name: every viewer of a node reads its History.
pub(crate) fn state_actor(claims: &AuthClaims, via_token: bool) -> ActivityActor {
    let mut actor = ActivityActor::from_claims(claims);
    if via_token && let Some(meta) = actor.metadata.as_object_mut() {
        meta.insert("via_token".to_string(), json!(true));
    }
    actor
}

/// A token's close: the cascade with no confirmation step (#465, owner
/// decision 2026-12-13). The route confirms the plan the server itself
/// reads, so the repo keeps its one rule (a close that closes something
/// carries the token of the plan as it is under the locks). A plan that
/// changed between the read and the write (412) is read once more; a
/// second change is the caller's 412.
///
/// A repeat of a closed state stays a no-op, as for anyone who sends no
/// confirmation: the plan of a project already in that state is the
/// catch-up, which a token asks for only with `confirm`.
async fn token_close(
    state: &AppState,
    claims: &AuthClaims,
    id: NodeId,
    target: ProjectState,
    actor: &ActivityActor,
) -> Result<crate::repo::node::StateOutcome, ApiError> {
    let mut tries = 0;
    loop {
        tries += 1;
        let plan = state.nodes.cascade_preview(id, target, &claims.sub).await?;
        let confirm = (!plan.is_catch_up()).then_some(plan.token.as_str());
        match state
            .nodes
            .set_project_state(id, target, confirm, actor, is_admin(claims))
            .await
        {
            Err(common::error::EmberTroveError::PreconditionFailed(_)) if tries < 2 => {}
            other => return Ok(other?),
        }
    }
}

#[derive(Debug, serde::Deserialize)]
struct CascadeParams {
    /// The terminal state the caller means to declare.
    state: ProjectState,
}

/// `GET /api/nodes/:id/project-state/cascade?state=complete|cancelled`:
/// what declaring that state on this Project would close (S6b; §4.1,
/// "confirmation first"): the sub-Projects, the tasks, and the
/// sub-Projects that stay open because the caller can't edit them. Its
/// `token` is what the PUT takes as `confirm`.
///
/// SECURITY: the same gate as the PUT (an editor, then the kind). The plan
/// is computed for the caller's **own** account, an admin's included: it
/// names a node only if that account can view it and never counts one it
/// can't (§14).
async fn cascade_preview(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Query(params): Query<CascadeParams>,
) -> Result<Json<CascadePlan>, ApiError> {
    let id = NodeId(id);
    require_editor(state.permissions.as_ref(), &claims, id).await?;
    require_capability(&state, id, Capability::ProjectStatus).await?;
    if !params.state.is_terminal() {
        return Err(ApiError::Validation(
            "only complete and cancelled close what is under a project".to_string(),
        ));
    }
    let plan = state
        .nodes
        .cascade_preview(id, params.state, &claims.sub)
        .await?;
    Ok(Json(plan))
}

/// Show History entries to one reader (S6b). A `cascade_closed` entry
/// refers to other nodes by id (the sub-Projects it closed, the master it
/// came from); each becomes a title only if `claims` may view that node,
/// and is left out otherwise, without a count (§14). An entry that then
/// has nothing to show this reader is left out whole
/// (`common::cascade::presented`). Every route that sends activity
/// metadata out goes through this; `entry` finds the entry in whatever
/// the route lists.
pub(crate) async fn present_for<T>(
    state: &AppState,
    claims: &AuthClaims,
    mut entries: Vec<T>,
    entry: fn(&mut T) -> &mut ActivityEntry,
) -> Result<Vec<T>, ApiError> {
    let mut ids: Vec<Uuid> = Vec::new();
    for item in &mut entries {
        let e = entry(item);
        if e.action == ActivityAction::CascadeClosed {
            ids.extend(common::cascade::referenced_nodes(&e.metadata));
        }
    }
    // Every cascade entry is presented, also one that names no other node:
    // its task list is cut to what one entry sends. Only the lookup is
    // skipped when there is nothing to look up.
    let titles = if ids.is_empty() {
        std::collections::BTreeMap::new()
    } else {
        state
            .nodes
            .visible_titles(&ids, subject_scope(claims))
            .await?
    };
    entries.retain_mut(|item| {
        let e = entry(item);
        if e.action != ActivityAction::CascadeClosed {
            return true;
        }
        match common::cascade::presented(&e.metadata, &titles) {
            Some(shown) => {
                e.metadata = shown;
                true
            }
            None => false,
        }
    });
    Ok(entries)
}

// ── Node list ────────────────────────────────────────────────────────────────

async fn list_nodes(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Query(mut params): Query<NodeListParams>,
) -> Result<Json<NodeListResponse>, ApiError> {
    // Enforce private-by-default: only show nodes the caller owns or has a
    // permission row for.  The client-supplied owner_id filter is ignored.
    // Admins bypass the permission filter and can see all nodes.
    params.owner_id = None;
    if !is_admin(&claims) {
        params.subject_id = Some(claims.sub.clone());
    }

    let page = params.page.unwrap_or(1).max(1);
    let per_page = params.per_page.unwrap_or(50).min(200);
    let (nodes, total) = state.nodes.list(params).await?;
    // `has_more` was computed as `page*per_page + nodes.len() < total`, which
    // double-counts the current page (returns false on page=1 of 57 with
    // per_page=50, which hid 7 nodes from the graph view when it still paged
    // through this route). Correct check: are there any rows beyond what's
    // been seen so far?
    let seen = (page as u64 - 1) * (per_page as u64) + (nodes.len() as u64);
    let has_more = seen < total;

    Ok(Json(NodeListResponse {
        nodes,
        total,
        page,
        per_page,
        has_more,
    }))
}

// ── Title list (used for wiki-link autocomplete) ─────────────────────────────

async fn list_titles(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<Vec<NodeTitleEntry>>, ApiError> {
    // Admins see every title (bypass).  Non-admins only see titles of
    // nodes they own or have been explicitly granted a permission on —
    // otherwise wiki-link autocomplete would enumerate every node in the
    // system, including nodes never shared with the caller.
    let subject = subject_scope(&claims);
    let titles = state.nodes.list_titles(subject).await?;
    Ok(Json(titles))
}

// ── Title lookup (node pickers) ──────────────────────────────────────────────

/// Upper bounds for `POST /nodes/lookup`: a picker shows a handful of rows,
/// and the query is a title fragment, not a document.
const LOOKUP_DEFAULT_LIMIT: u32 = 8;
const LOOKUP_MAX_LIMIT: u32 = 20;
const LOOKUP_MAX_QUERY_CHARS: usize = 200;

/// `POST /nodes/lookup {q, limit, node_type}` — title matches for the node
/// pickers. Same visibility as `/nodes/titles` (own + shared; admins
/// everything). The typed text is in the body: a query string reaches the
/// proxy's error log (2026-12-03).
async fn lookup_titles(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(params): Json<NodeLookupParams>,
) -> Result<Json<Vec<NodeLookupHit>>, ApiError> {
    lookup_for(&state, &claims, params).await
}

async fn lookup_for(
    state: &AppState,
    claims: &AuthClaims,
    params: NodeLookupParams,
) -> Result<Json<Vec<NodeLookupHit>>, ApiError> {
    let q = params.q.trim();
    if q.chars().count() > LOOKUP_MAX_QUERY_CHARS {
        return Err(ApiError::Validation("query too long".to_string()));
    }
    let limit = params
        .limit
        .unwrap_or(LOOKUP_DEFAULT_LIMIT)
        .clamp(1, LOOKUP_MAX_LIMIT);
    let hits = state
        .nodes
        .lookup_titles(
            subject_scope(claims),
            q,
            i64::from(limit),
            params.node_type.as_ref(),
        )
        .await?;
    Ok(Json(hits))
}

// ── Wiki-link resolution (render-time) ──────────────────────────────────────

/// At most this many titles per request; a body rarely links more, and the
/// UI batches beyond it.
const RESOLVE_MAX_TITLES: usize = 100;
const RESOLVE_MAX_TITLE_CHARS: usize = 300;

#[derive(Debug, serde::Deserialize)]
struct ResolveTitlesBody {
    titles: Vec<String>,
}

/// `POST /nodes/resolve-titles {"titles": ["A","b"]}` → `{ "a": id, "b": id }`
/// (keys lowercased; unmatched titles absent). Lets a node page resolve
/// just the `[[links]]` its body contains instead of downloading every
/// title (#134). The titles are in the body: a query string reaches the
/// proxy's error log (2026-12-03).
///
/// SECURITY: resolves among nodes visible to the CALLER only (their own
/// first, then ones shared with them) via `find_ids_by_titles`, the same
/// rule as wiki-link edge sync since v2.31.1 — never another owner's
/// private node. Bounded: ≤100 titles of ≤300 chars.
async fn resolve_titles(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(body): Json<ResolveTitlesBody>,
) -> Result<Json<std::collections::HashMap<String, NodeId>>, ApiError> {
    resolve_for(&state, &claims, body.titles).await
}

async fn resolve_for(
    state: &AppState,
    claims: &AuthClaims,
    titles: Vec<String>,
) -> Result<Json<std::collections::HashMap<String, NodeId>>, ApiError> {
    if titles.len() > RESOLVE_MAX_TITLES {
        return Err(ApiError::Validation(format!(
            "at most {RESOLVE_MAX_TITLES} titles per request"
        )));
    }
    let mut lowered: Vec<String> = Vec::with_capacity(titles.len());
    for t in titles {
        let t = t.trim().to_lowercase();
        if t.chars().count() > RESOLVE_MAX_TITLE_CHARS {
            return Err(ApiError::Validation("title too long".to_string()));
        }
        if !t.is_empty() && !lowered.contains(&t) {
            lowered.push(t);
        }
    }
    if lowered.is_empty() {
        return Ok(Json(std::collections::HashMap::new()));
    }
    let map = state
        .nodes
        .find_ids_by_titles(&claims.sub, &lowered)
        .await?;
    Ok(Json(map))
}

// ── Project status (#143) ────────────────────────────────────────────────────

/// `GET /nodes/project-statuses` — the statuses the caller already uses on
/// their projects, most-used first: the status picker's suggestions.
///
/// SECURITY: the caller's OWN nodes only — not nodes shared with them, and
/// not everyone's for the admin. A status is free text ("Acquisition:
/// Physna") and mustn't leak across owners.
async fn project_statuses(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<Vec<ProjectStatusCount>>, ApiError> {
    Ok(Json(state.nodes.project_status_counts(&claims.sub).await?))
}

fn status_error(e: project_status::StatusError) -> ApiError {
    ApiError::Validation(e.to_string())
}

/// A new node's project status. A given one is validated (blank = none).
/// Otherwise a project takes the status token from its starting body (a
/// template's `## Status` section, moved out so there's one copy), or
/// starts as "Active", which is what the old scaffold said. Other types
/// get none, and a status given for one is refused (§3.2, #216); a blank
/// one is no status, so it passes.
pub(crate) fn initial_project_status(req: &mut CreateNodeRequest) -> Result<(), ApiError> {
    if let Some(given) = req.project_status.take() {
        req.project_status = project_status::normalize(&given).map_err(status_error)?;
        if req.project_status.is_some() {
            refuse_unless(&req.node_type, Capability::ProjectStatus)?;
        }
        return Ok(());
    }
    if !allows(&req.node_type, Capability::ProjectStatus) {
        return Ok(());
    }
    match req
        .body
        .as_deref()
        .and_then(project_status::split_from_body)
    {
        Some(split) => {
            req.body = Some(split.body);
            req.project_status = Some(split.status);
        }
        None => req.project_status = Some(project_status::DEFAULT.to_string()),
    }
    Ok(())
}

// ── Node CRUD ────────────────────────────────────────────────────────────────

async fn create_node(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<crate::auth::api_token::TokenCaller>>,
    Json(mut req): Json<CreateNodeRequest>,
) -> Result<(StatusCode, Json<Node>), ApiError> {
    req.validate()
        .map_err(|e| ApiError::Validation(e.to_string()))?;
    initial_project_status(&mut req)?;

    let template_id = req.template_id;
    let node = state.nodes.create(&claims.sub, req).await?;

    // Auto-grant Owner permission for the creator so that require_role()
    // checks work immediately from the first request.
    let owner_req = GrantPermissionRequest {
        subject_id: claims.sub.clone(),
        role: PermissionRole::Owner,
    };
    state
        .permissions
        .grant(node.id, &claims.sub, owner_req)
        .await
        .map_err(|e| ApiError::Internal(format!("auto-grant owner permission failed: {e}")))?;

    // A node a token made (`nodes:create`) says so in its Activity.
    node_created(&state, &claims, &node, template_id, caller.is_some()).await?;
    Ok((StatusCode::CREATED, Json(node)))
}

/// What follows a new node (`create_node`, a converted capture #234): its
/// wiki links, the `Created` entry and the webhook. The entry and webhook
/// go out even if the links fail; that error is returned last.
pub(crate) async fn node_created(
    state: &AppState,
    claims: &AuthClaims,
    node: &Node,
    template_id: Option<common::id::TemplateId>,
    via_token: bool,
) -> Result<(), ApiError> {
    let linked = sync_wikilinks(
        state,
        node.id,
        &node.owner_id,
        node.body.as_deref().unwrap_or(""),
    )
    .await;
    let (action, mut meta) = if let Some(tid) = template_id {
        (
            ActivityAction::CreatedFromTemplate,
            json!({ "title": node.title, "template_id": tid }),
        )
    } else {
        (ActivityAction::Created, json!({ "title": node.title }))
    };
    with_initial_status(&mut meta, node.project_status.as_deref());
    if via_token {
        meta["via_token"] = json!(true);
    }
    log_activity(state, node.id, claims, action, meta).await;
    // Creating a node puts it on its creator's Recent list (#422). A failure
    // costs the list an entry, never the creation.
    if let Err(e) = state
        .recent
        .record(&claims.sub, node.id, subject_scope(claims))
        .await
    {
        tracing::warn!(node = %node.id, error = %e, "recent list not updated");
    }
    dispatch(
        state.webhooks.clone(),
        EVENT_NODE_CREATED,
        Some(node.id),
        &claims.sub,
        &node.owner_id,
    );
    linked
}

async fn get_node(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<ViewedNode>, ApiError> {
    require_viewer(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    let mut node = state.nodes.get(NodeId(id)).await?;
    // Its link count, as the node list gives it (#507): it read 0 here
    // whatever links the node had. SECURITY: counted as the reader, so a
    // link to a node they can't see is not counted.
    node.edge_count = state
        .nodes
        .link_count(node.id, subject_scope(&claims))
        .await?;
    // How many of its own dependencies are not met (S7b), for the page's
    // "Blocked" chip. SECURITY: counted as the reader, so a dependency
    // on a node they can't see is not counted (§14).
    let blocked_by = state
        .nodes
        .blocked_by_for_nodes(&[node.id], subject_scope(&claims))
        .await?
        .into_iter()
        .find(|(id, _)| *id == node.id)
        .map_or(0, |(_, n)| n);
    // Whether the caller may write on it: the check every write makes.
    // Only a 403 means "no"; any other error propagates.
    let may_edit = match require_editor(state.permissions.as_ref(), &claims, node.id).await {
        Ok(()) => true,
        Err(ApiError::Forbidden(_)) => false,
        Err(e) => return Err(e),
    };
    // Links of its own that neither the caller nor the node's owner can
    // see the other end of (#349). SECURITY: told only to someone who may
    // edit the node (they may clear them); a viewer is told nothing, and
    // the repo isn't asked.
    let links_not_shown = if may_edit {
        state
            .edges
            .not_shown(node.id, subject_scope(&claims))
            .await?
    } else {
        0
    };
    // The people the body mentions (S9). SECURITY: read after the check
    // above, and for the caller in person, an admin included: a name is
    // given only with text its reader may read, and only while the
    // person's owner can still open this node.
    // The ids its tokens hold go with it: an id that is an alias (of a
    // person merged into another, S8c) is answered only for a text that
    // holds it.
    let in_text = common::mention::mentioned_ids(node.body.as_deref().unwrap_or_default());
    let mentions = state
        .mentions
        .for_node(node.id, &claims.sub, &in_text)
        .await?;
    Ok(Json(ViewedNode {
        node,
        blocked_by,
        links_not_shown,
        mentions,
        may_edit,
    }))
}

async fn get_node_by_slug(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(slug): Path<String>,
) -> Result<Json<Node>, ApiError> {
    // Resolve slug → id first so we can check permissions.
    // A slug is not an id the caller was given: one that belongs to a node
    // they can't view answers like one that belongs to none.
    let node = state
        .nodes
        .get_by_slug(&slug)
        .await
        .map_err(or_missing_row("node"))?;
    or_missing(
        require_viewer(state.permissions.as_ref(), &claims, node.id).await,
        false,
        "node",
    )?;
    Ok(Json(node))
}

/// How long after an `Edited` activity entry further edits by the same user
/// are coalesced into it instead of logged again. Editor autosave PATCHes
/// every few seconds of idle time; one "Edited" line per editing session is
/// what the dashboard recap should show. (2026-06-10)
/// Shared with the Project Brief's in-place window (#282).
const EDIT_ACTIVITY_COALESCE_MINUTES: i64 = common::activity::EDIT_COALESCE_MINUTES;

/// Whether a body snapshot should be recorded in `node_versions`.
///
/// Skips the insert when the new body is identical to the latest stored
/// version — title/status-only saves and autosave repeats would otherwise
/// pile up duplicate rows.
fn version_snapshot_needed(latest_body: Option<&str>, new_body: &str) -> bool {
    latest_body != Some(new_body)
}

/// Records a snapshot of `body`, unless it is identical to the latest
/// stored version (autosave repeats, title-only saves, restoring the
/// newest version). Awaited by the caller, never spawned: a detached write
/// can land after the next save's and put the history out of order
/// (2026-06-10 for saves; #281, 1.12 for restores). A failure is logged and
/// never fails the save that already happened.
async fn snapshot_body(
    versions: &dyn crate::repo::node_version::NodeVersionRepo,
    node_id: NodeId,
    body: &str,
    created_by: &str,
    via: Option<&common::note::ViaToken>,
) {
    let latest_body = match versions.list(node_id, 1, 0).await {
        Ok(found) => found.into_iter().next().map(|v| v.body),
        Err(e) => {
            tracing::warn!("latest version lookup failed (non-fatal): {e}");
            None
        }
    };
    if version_snapshot_needed(latest_body.as_deref(), body)
        && let Err(e) = versions.record_via(node_id, body, created_by, via).await
    {
        tracing::warn!("node version snapshot failed (non-fatal): {e}");
    }
}

/// Whether an `Edited` activity entry should be logged, or coalesced into
/// `latest`, the node's last *Edited* entry (same subject, still inside the
/// coalescing window).
fn edit_activity_needed(latest: Option<&ActivityEntry>, subject: &str, now: Timestamp) -> bool {
    let Some(e) = latest else { return true };
    e.subject_id != subject
        || now - e.created_at >= Duration::minutes(EDIT_ACTIVITY_COALESCE_MINUTES)
}

/// History starts at creation (#208): a node created with a project status
/// records it on its `created` entry, so the first `status_changed` has a
/// visible "from".
fn with_initial_status(meta: &mut serde_json::Value, status: Option<&str>) {
    if let (Some(obj), Some(s)) = (meta.as_object_mut(), status) {
        obj.insert("project_status".to_string(), json!(s));
    }
}

/// The status a duplicate of `src` starts with: a copy never carries a
/// status its kind may not have (§3.2, #216), even when the original does.
/// Nor one that reads as a state the copy doesn't have (S6a): a copy is a
/// new, active project, so a copied "Done" would be untrue from the start
/// (and Data health would list it at once). Such a label becomes the
/// default one.
fn copied_status(src: &Node) -> Option<String> {
    let label = src
        .project_status
        .clone()
        .filter(|_| allows(&src.node_type, Capability::ProjectStatus))?;
    if label_disagrees(Some(&label), ProjectState::Active).is_some() {
        return Some(project_status::DEFAULT.to_string());
    }
    Some(label)
}

/// Whether an update changes only what History records by itself, the
/// project status or the lifecycle (draft, published, archived), and
/// nothing an "Edited" line is for: what the status chip and a bare
/// publish or archive send.
fn is_history_only(req: &UpdateNodeRequest) -> bool {
    (req.project_status.is_some() || req.status.is_some())
        && req.title.is_none()
        && req.body.is_none()
        && req.metadata.is_none()
}

/// `PUT /nodes/{id}`'s body: the update, and `project_state`, read only to
/// refuse it (#465). A field of its own here, not on `UpdateNodeRequest`,
/// which the app builds in many places and never sends it in.
#[derive(serde::Deserialize)]
struct UpdateNodeBody {
    #[serde(flatten)]
    req: UpdateNodeRequest,
    #[serde(default)]
    project_state: Option<serde_json::Value>,
}

async fn update_node(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<crate::auth::api_token::TokenCaller>>,
    Path(id): Path<Uuid>,
    Json(body): Json<UpdateNodeBody>,
) -> Result<Json<Node>, ApiError> {
    // A save that tries to set the state is refused (#465), from the
    // request alone; it used to be dropped without a word.
    if body.project_state.is_some() {
        return Err(ApiError::Validation(
            common::project_state::SET_ON_ITS_OWN_ROUTE.to_string(),
        ));
    }
    let mut req = body.req;
    req.validate()
        .map_err(|e| ApiError::Validation(e.to_string()))?;
    // A token (`nodes:write`, #412 stage 3) changes the body, and the
    // title with `nodes:rename` (#517) and draft or published with
    // `nodes:publish`, at the version it read. Decided
    // from its scopes and the request alone, so the refusal says nothing
    // about the node.
    let token = caller.map(|Extension(c)| c);
    if let Some(t) = &token {
        if let Some(why) = common::api_token::rename_refusal(&t.scopes, &req) {
            return Err(ApiError::Forbidden(why.to_string()));
        }
        if let Some(why) = common::api_token::publish_refusal(&t.scopes, &req) {
            return Err(ApiError::Forbidden(why.to_string()));
        }
        if let Some(why) = common::api_token::body_save_refusal(&req) {
            return Err(ApiError::Validation(why.to_string()));
        }
    }
    let via = token.as_ref().map(crate::auth::api_token::TokenCaller::via);
    // A token's save that carries no body only renames or publishes: no
    // version and no "Edited" line, the `renamed` or `lifecycle_changed`
    // line says it.
    let token_body = via.is_some() && req.body.is_some();
    // A set project status is validated; blank means clear (#143).
    if let Some(Some(raw)) = &req.project_status {
        req.project_status = Some(project_status::normalize(raw).map_err(status_error)?);
    }
    require_editor(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    // §3.2 (#216): only a Project's status may be *set*. Clearing is always
    // allowed (it's the Data health fix), and saves that leave the status
    // alone (every autosave) pay no extra lookup.
    if matches!(req.project_status, Some(Some(_))) {
        require_capability(&state, NodeId(id), Capability::ProjectStatus).await?;
    }
    let history_only = is_history_only(&req);
    if token_body {
        // The body as it stands goes to Versions before a token changes
        // it, so the owner can always put it back (nothing is written when
        // the latest version already holds it).
        let before = state.nodes.get(NodeId(id)).await?;
        snapshot_body(
            state.node_versions.as_ref(),
            NodeId(id),
            before.body.as_deref().unwrap_or(""),
            &claims.sub,
            None,
        )
        .await;
    }
    // The actor says "via an API token" for a token, so the line the repo
    // writes for a token's rename, in the save's own transaction, does too.
    let node = state
        .nodes
        .update(NodeId(id), req, &state_actor(&claims, via.is_some()))
        .await?;
    sync_wikilinks(
        &state,
        node.id,
        &node.owner_id,
        node.body.as_deref().unwrap_or(""),
    )
    .await?;
    if via.is_none() || token_body {
        snapshot_body(
            state.node_versions.as_ref(),
            node.id,
            node.body.as_deref().unwrap_or(""),
            &claims.sub,
            via.as_ref(),
        )
        .await;
    }
    // A save that only changes the status label or the lifecycle is in
    // History as `status_changed` / `lifecycle_changed`, when it changed
    // anything; an "Edited" line beside it would say it twice (#208, S6d).
    // Otherwise coalesce rapid consecutive edits by the same user into one
    // entry so autosave doesn't flood the dashboard recap. The window is
    // measured from the last *Edited* entry, so a status change in between
    // doesn't split an editing session.
    // A token's save is never folded into the owner's own editing session:
    // the audit trail says, each time, that a token made it.
    let log_edit = if via.is_some() {
        token_body
    } else {
        !history_only
            && match state
                .activity
                .latest_of(node.id, ActivityAction::Edited)
                .await
            {
                // An edit after a token's is the person's own: never folded
                // into the token's line.
                Ok(latest) => {
                    latest
                        .as_ref()
                        .is_some_and(|e| common::activity::made_with_token(&e.metadata))
                        || edit_activity_needed(latest.as_ref(), &claims.sub, Timestamp::now())
                }
                Err(e) => {
                    tracing::warn!("latest activity lookup failed (non-fatal): {e}");
                    true
                }
            }
    };
    if log_edit {
        log_activity(
            &state,
            node.id,
            &claims,
            ActivityAction::Edited,
            if via.is_some() {
                json!({ "title": node.title, "via_token": true })
            } else {
                json!({ "title": node.title })
            },
        )
        .await;
    }
    dispatch(
        state.webhooks.clone(),
        EVENT_NODE_UPDATED,
        Some(node.id),
        &claims.sub,
        &node.owner_id,
    );
    Ok(Json(node))
}

async fn delete_node(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    require_owner(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    // Capture the owner before deletion: the webhook fan-out needs it to
    // scope delivery to their endpoints.
    //
    // No activity entry (#208): the log is per node and cascades with it,
    // so a "deleted" row written after the delete always failed its FK and
    // only produced a warning.
    let existing = state.nodes.get(NodeId(id)).await.ok();
    state.nodes.delete(NodeId(id)).await?;
    // The delete queued the node's files; remove them from storage now.
    state.drain_object_deletions();
    if let Some(owner_id) = existing.map(|n| n.owner_id) {
        dispatch(
            state.webhooks.clone(),
            EVENT_NODE_DELETED,
            Some(NodeId(id)),
            &claims.sub,
            &owner_id,
        );
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, serde::Deserialize)]
struct DeletionPreviewParams {
    /// Node ids separated by commas (`Query` can't take a repeated param).
    ids: String,
}

/// `GET /nodes/deletion-preview?ids=a,b` — what deleting these nodes would
/// destroy with them: tasks, notes and files, and how many of the tasks and
/// notes are other accounts' (owner decision, 2026-11-09, #281). The UI
/// shows it in the delete confirmation.
///
/// SECURITY: each node passes the same check as `DELETE /nodes/:id`
/// before anything is counted. A node the caller may not delete is left
/// out, exactly like one that doesn't exist, so the answer can't be used to
/// probe for a node or to size someone else's. Counts only.
///
/// It also carries the warning's count (S7a; ONTOLOGY §6.3): how many
/// links from live nodes still use these as a source. Only links from
/// nodes the caller can see are counted (§14).
async fn deletion_preview(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Query(params): Query<DeletionPreviewParams>,
) -> Result<Json<NodeDeletionPreview>, ApiError> {
    let mut ids: Vec<Uuid> = Vec::new();
    for part in params.ids.split(',').map(str::trim) {
        if part.is_empty() {
            continue;
        }
        let id = Uuid::parse_str(part).map_err(|_| {
            ApiError::Validation("ids must be node ids separated by commas".to_string())
        })?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.len() > DELETION_PREVIEW_MAX_NODES {
        return Err(ApiError::Validation(format!(
            "at most {DELETION_PREVIEW_MAX_NODES} nodes per request"
        )));
    }
    let mut mine: Vec<NodeId> = Vec::with_capacity(ids.len());
    for id in ids {
        match require_owner(state.permissions.as_ref(), &claims, NodeId(id)).await {
            Ok(()) => mine.push(NodeId(id)),
            // Only a 403 means "not yours"; any other error is a failure.
            Err(ApiError::Forbidden(_)) => {}
            Err(e) => return Err(e),
        }
    }
    if mine.is_empty() {
        return Ok(Json(NodeDeletionPreview::default()));
    }
    // `mine`, not the ids as sent: a link from a node that will stay
    // (one the caller may not delete) is still a link left behind.
    Ok(Json(
        state
            .nodes
            .deletion_preview(&mine, &claims.sub, subject_scope(&claims))
            .await?,
    ))
}

async fn neighbors(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<Node>>, ApiError> {
    require_viewer(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    let nodes = state
        .nodes
        .neighbors(NodeId(id), subject_scope(&claims))
        .await?;
    Ok(Json(nodes))
}

async fn backlinks(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<Node>>, ApiError> {
    require_viewer(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    let nodes = state
        .nodes
        .backlinks(NodeId(id), subject_scope(&claims))
        .await?;
    Ok(Json(nodes))
}

// ── Phase 4: Edges & Tags ────────────────────────────────────────────────────

async fn list_edges_for_node(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<EdgeWithTitles>>, ApiError> {
    require_viewer(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    let edges = state
        .edges
        .list_for_node_with_titles(NodeId(id), subject_scope(&claims))
        .await?;
    Ok(Json(edges))
}

/// GET /nodes/{id}/blockers — what the node's unmet dependencies wait
/// for in turn (S7b, §6.4): the chain beyond its own "Depends on" list.
/// Display only: nothing is prevented or changed.
///
/// SECURITY: the same rights as the links (`require_viewer`, with its
/// one answer for a hidden and a missing node), and read as the caller:
/// the chain holds only links they could open on each node's own page.
async fn list_blockers(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<NodeBlockers>, ApiError> {
    require_viewer(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    let blockers = state
        .edges
        .blockers(NodeId(id), subject_scope(&claims))
        .await?;
    Ok(Json(blockers))
}

/// DELETE /nodes/{id}/edges/not-shown — remove the node's links that
/// neither the caller nor the node's owner can see the other end of
/// (#349, §14). The node's editors are told how many there are
/// (`ViewedNode::links_not_shown`) and take them all out here: the rule
/// a task's prerequisites not shown have.
///
/// SECURITY: edit rights first, before anything is read, so a node the
/// caller can't edit and one that doesn't exist answer alike. The remove
/// is made as the caller and applies the rule itself. Nothing is written
/// to History (it would tell the node's viewers the count) and no
/// webhook is sent; the server's log gets the node and the count.
async fn clear_links_not_shown(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<LinksCleared>, ApiError> {
    let node = NodeId(id);
    require_editor(state.permissions.as_ref(), &claims, node).await?;
    let viewer = subject_scope(&claims);
    let removed = state.edges.remove_not_shown(node, viewer).await?;
    let links_not_shown = state.edges.not_shown(node, viewer).await?;
    tracing::info!(node = %id, removed, "links not shown to their node's editors were removed");
    Ok(Json(LinksCleared {
        removed,
        links_not_shown,
    }))
}

/// GET /nodes/{id}/home — the node's one home (#228, §6.1).
///
/// A home the caller can't see is never named (§14). Its editors are told
/// one exists, with its link id and nothing else, so they can free the
/// slot (owner decision): a new home would be refused anyway. A viewer
/// isn't told.
async fn get_home(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<NodeHome>, ApiError> {
    let child = NodeId(id);
    require_viewer(state.permissions.as_ref(), &claims, child).await?;
    Ok(Json(home_for(&state, &claims, child).await?))
}

/// What the caller may know of `child`'s home (see [`get_home`]).
async fn home_for(
    state: &AppState,
    claims: &AuthClaims,
    child: NodeId,
) -> Result<NodeHome, ApiError> {
    let Some(edge) = state.edges.home_of(child).await? else {
        return Ok(NodeHome { home: None });
    };
    let may = |r: Result<(), ApiError>| match r {
        Ok(()) => Ok(true),
        Err(ApiError::Forbidden(_)) => Ok(false),
        Err(e) => Err(e),
    };
    if may(require_viewer(state.permissions.as_ref(), claims, edge.source_id).await)? {
        let parent = state.nodes.get(edge.source_id).await?;
        return Ok(NodeHome {
            home: Some(Home {
                edge_id: edge.id,
                node: Some(HomeNode {
                    id: parent.id,
                    title: parent.title,
                    node_type: parent.node_type,
                }),
            }),
        });
    }
    let editor = may(require_editor(state.permissions.as_ref(), claims, child).await)?;
    Ok(NodeHome {
        home: editor.then_some(Home {
            edge_id: edge.id,
            node: None,
        }),
    })
}

/// PUT /nodes/{id}/home — set the node's one home, or let it stand alone
/// (#228). A home claims the child, so it needs edit rights on both nodes
/// (§14); freeing one needs only the child's. Rights first, then the
/// kinds; the repo checks for a loop under the `contains` lock.
async fn set_home(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Json(req): Json<SetHomeRequest>,
) -> Result<Json<NodeHome>, ApiError> {
    let child = NodeId(id);
    require_editor(state.permissions.as_ref(), &claims, child).await?;
    if let Some(parent) = req.parent_id {
        require_editor(state.permissions.as_ref(), &claims, parent).await?;
        if parent == child {
            return Err(ApiError::Validation(
                "a node can't be its own home".to_string(),
            ));
        }
        let parent_node = state.nodes.get(parent).await?;
        let child_node = state.nodes.get(child).await?;
        if let Some(refusal) = edge_kind_violation(
            &EdgeType::Contains,
            &parent_node.node_type,
            &child_node.node_type,
        ) {
            return Err(ApiError::Validation(refusal.message()));
        }
    }
    state.edges.set_home(child, req.parent_id).await?;
    Ok(Json(home_for(&state, &claims, child).await?))
}

async fn list_tags_for_node(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<Tag>>, ApiError> {
    require_viewer(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    let tags = state.tags.list_for_node(NodeId(id)).await?;
    Ok(Json(tags))
}

/// What Activity keeps of a tag put on or taken off: the tag's id, and
/// that a token did it when one did (#507), never the token's name.
fn tag_change(tag_id: Uuid, via_token: bool) -> serde_json::Value {
    let mut metadata = json!({ "tag_id": tag_id });
    if via_token {
        metadata["via_token"] = json!(true);
    }
    metadata
}

async fn attach_tag(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<crate::auth::api_token::TokenCaller>>,
    Path((id, tag_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    require_editor(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    // SECURITY: a tag is its owner's. Attaching one by id and reading the
    // node's tags back showed anyone its name, colour and owner (ids leak
    // through History). Someone else's tag answers like one that doesn't
    // exist (2026-11-10).
    let tag = state.tags.get(TagId(tag_id)).await;
    match tag {
        Ok(tag) if require_resource_owner(&claims, &tag.owner_id).is_ok() => {}
        Ok(_) | Err(common::EmberTroveError::NotFound(_)) => {
            return Err(ApiError::NotFound(format!("tag {tag_id} not found")));
        }
        Err(e) => return Err(e.into()),
    }
    state.tags.attach(NodeId(id), TagId(tag_id)).await?;
    log_activity(
        &state,
        NodeId(id),
        &claims,
        ActivityAction::TagAdded,
        tag_change(tag_id, caller.is_some()),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

async fn detach_tag(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<crate::auth::api_token::TokenCaller>>,
    Path((id, tag_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    require_editor(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    // SECURITY: a tag is its owner's (#507). An editor takes off their own
    // tags; only an owner of the node takes off someone else's, so a
    // co-editor's tag is never stuck there. To anyone else a tag that
    // isn't theirs answers like one that doesn't exist, as in `attach_tag`.
    // Only a 403 means "not an owner": any other error is kept.
    let owns_node = match require_owner(state.permissions.as_ref(), &claims, NodeId(id)).await {
        Ok(()) => true,
        Err(ApiError::Forbidden(_)) => false,
        Err(e) => return Err(e),
    };
    if !owns_node {
        match state.tags.get(TagId(tag_id)).await {
            Ok(tag) if common::tag::removable_by(&tag.owner_id, &claims.sub, owns_node) => {}
            Ok(_) | Err(common::EmberTroveError::NotFound(_)) => {
                return Err(ApiError::NotFound(format!("tag {tag_id} not found")));
            }
            Err(e) => return Err(e.into()),
        }
    }
    state.tags.detach(NodeId(id), TagId(tag_id)).await?;
    log_activity(
        &state,
        NodeId(id),
        &claims,
        ActivityAction::TagRemoved,
        tag_change(tag_id, caller.is_some()),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

// ── Phase 6: Attachments ─────────────────────────────────────────────────────

async fn list_attachments(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<Attachment>>, ApiError> {
    require_viewer(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    let attachments = state.attachments.list(NodeId(id)).await?;
    Ok(Json(attachments))
}

/// A multipart read that failed, in words: a body past the route's limit
/// says which limit, anything else what the parser said.
fn upload_refused(e: axum::extract::multipart::MultipartError) -> ApiError {
    ApiError::Validation(if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
        common::attachment::TOO_LARGE.to_string()
    } else {
        format!("multipart error: {e}")
    })
}

/// A multipart field's bytes. `most` is a token's limit (#488): reading
/// stops at it, so a refused file is never held whole. The app's own limit
/// is the route's body limit.
pub(crate) async fn read_upload(
    mut field: axum::extract::multipart::Field<'_>,
    most: Option<usize>,
) -> Result<Bytes, ApiError> {
    let Some(most) = most else {
        return field.bytes().await.map_err(upload_refused);
    };
    let mut data = Vec::new();
    while let Some(chunk) = field.chunk().await.map_err(upload_refused)? {
        if data.len() + chunk.len() > most {
            return Err(ApiError::Validation(
                common::api_token::UPLOAD_TOO_LARGE.to_string(),
            ));
        }
        data.extend_from_slice(&chunk);
    }
    Ok(Bytes::from(data))
}

async fn upload_attachment(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<crate::auth::api_token::TokenCaller>>,
    Path(id): Path<Uuid>,
    mut multipart: Multipart,
) -> Result<(StatusCode, Json<Attachment>), ApiError> {
    require_editor(state.permissions.as_ref(), &claims, NodeId(id)).await?;

    // Read the first field — expected to be the file.
    let field = multipart
        .next_field()
        .await
        .map_err(upload_refused)?
        .ok_or_else(|| ApiError::Validation("no file field in request".to_string()))?;

    let filename = sanitize_filename(field.file_name().unwrap_or("upload"));
    let content_type = field
        .content_type()
        .unwrap_or("application/octet-stream")
        .to_string();

    // SECURITY: allowlist the accepted content types (a blocklist is
    // bypassable — any type not explicitly blocked would slip through). Active
    // types (text/html, image/svg+xml, *javascript) are simply not on the list.
    // SVG is an image type that can carry script, so it is excluded from the
    // `image/` prefix. Defense-in-depth alongside the download path's
    // `Content-Disposition: attachment` + `X-Content-Type-Options: nosniff`.
    const ALLOWED_PREFIXES: &[&str] = &["image/", "audio/", "video/"];
    const ALLOWED_EXACT: &[&str] = &[
        "application/pdf",
        "application/json",
        "application/zip",
        "application/octet-stream",
        "application/msword",
        "application/vnd.ms-excel",
        "application/vnd.ms-powerpoint",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "application/vnd.oasis.opendocument.text",
        "application/vnd.oasis.opendocument.spreadsheet",
        "application/vnd.oasis.opendocument.presentation",
        "text/plain",
        "text/markdown",
        "text/csv",
        "text/calendar",
    ];
    let ct_lower = content_type.to_lowercase();
    let base = ct_lower.split(';').next().unwrap_or("").trim();
    let allowed = (ALLOWED_PREFIXES.iter().any(|p| base.starts_with(p))
        && !base.starts_with("image/svg"))
        || ALLOWED_EXACT.contains(&base);
    if !allowed {
        return Err(ApiError::Validation(format!(
            "file type '{content_type}' is not allowed"
        )));
    }

    let most = caller
        .is_some()
        .then_some(common::api_token::MAX_UPLOAD_BYTES);
    let data = read_upload(field, most).await?;
    let size_bytes = data.len() as i64;

    // Generate a unique S3 key: <node_id>/<uuid>/<filename>
    let s3_key = format!("{}/{}/{}", id, Uuid::new_v4(), filename);

    state
        .object_store
        .put(&s3_key, data, &content_type)
        .await
        .map_err(|e| ApiError::Storage(e.to_string()))?;

    let attachment = match state
        .attachments
        .create(NodeId(id), &filename, &content_type, size_bytes, &s3_key)
        .await
    {
        Ok(a) => a,
        Err(e) => {
            // The file is stored but no row names it (the node went away
            // meanwhile, say): queue it so it isn't orphaned (#239).
            if let Err(q) = state.object_deletions.enqueue(&s3_key).await {
                tracing::warn!(?q, "queueing an unattached upload failed");
            }
            state.drain_object_deletions();
            return Err(e.into());
        }
    };

    let mut metadata = json!({ "filename": filename, "content_type": content_type });
    if caller.is_some() {
        metadata["via_token"] = json!(true);
    }
    log_activity(
        &state,
        NodeId(id),
        &claims,
        ActivityAction::AttachmentUploaded,
        metadata,
    )
    .await;
    Ok((StatusCode::CREATED, Json(attachment)))
}

// ── Phase 7: Permissions ─────────────────────────────────────────────────────

async fn list_permissions(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<Permission>>, ApiError> {
    require_viewer(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    // SECURITY: the same rule as `GET /permissions?node_id=`: the node's
    // owners see every grant, anyone else only their own. This route used
    // to list every collaborator to any viewer (2026-11-10).
    let perms = state
        .permissions
        .list_visible(Some(NodeId(id)), subject_scope(&claims))
        .await?;
    Ok(Json(perms))
}

async fn grant_permission(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Json(req): Json<GrantPermissionRequest>,
) -> Result<(StatusCode, Json<Permission>), ApiError> {
    req.validate()
        .map_err(|e| ApiError::Validation(e.to_string()))?;

    require_owner(state.permissions.as_ref(), &claims, NodeId(id)).await?;

    // SECURITY: a granted Owner must not downgrade the canonical creator.
    let node = state.nodes.get(NodeId(id)).await?;
    guard_canonical_owner(&claims, &node.owner_id, &req.subject_id, Some(&req.role))?;

    let perm = state
        .permissions
        .grant(NodeId(id), &claims.sub, req)
        .await?;
    log_activity(
        &state,
        NodeId(id),
        &claims,
        ActivityAction::PermissionGranted,
        json!({ "subject_id": perm.subject_id, "role": perm.role }),
    )
    .await;
    Ok((StatusCode::CREATED, Json(perm)))
}

async fn revoke_permission(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path((id, perm_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    require_owner(state.permissions.as_ref(), &claims, NodeId(id)).await?;

    // SECURITY: the permission must belong to THIS node (the route authorized
    // the caller against it — an id from another node is a 404, not a revoke;
    // the IDOR fixed for share tokens in v2.22.4), and a granted Owner must
    // not revoke the canonical creator.
    let node = state.nodes.get(NodeId(id)).await?;
    let perms = state.permissions.list(NodeId(id)).await?;
    let target = perms
        .iter()
        .find(|p| p.id == PermissionId(perm_id))
        .ok_or_else(|| ApiError::NotFound(format!("permission {perm_id} not found")))?;
    guard_canonical_owner(&claims, &node.owner_id, &target.subject_id, None)?;

    state
        .permissions
        .revoke(PermissionId(perm_id), NodeId(id))
        .await?;
    log_activity(
        &state,
        NodeId(id),
        &claims,
        ActivityAction::PermissionRevoked,
        json!({ "perm_id": perm_id }),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

/// What a node's owner is told when the address they share with has no
/// account and they are not an admin.
const NO_ACCOUNT_FOR_ADDRESS: &str =
    "No account uses that address. An administrator can add one under Admin \u{2192} Users.";

/// `POST /nodes/{id}/invite`
///
/// Share a node with someone by email. If the address already has an
/// account, the permission is granted directly. If it has none, only an
/// **admin** may go on: a new Cognito user is created (Cognito sends the
/// welcome / temp-password email) and the permission is then granted.
/// Anyone else gets a 422 that says an administrator adds accounts.
///
/// SECURITY (owner decision, 2026-11-10): every owner of a node used to be
/// able to create accounts this way, one per address they typed, each
/// sending mail from this installation to a stranger. Who has an account
/// here is the administrators' decision. The price: the 422 tells a node's
/// owner that an address has no account. The old route showed them the
/// same thing less plainly (a new grantee appeared either way), and the
/// API's rate limit bounds the guessing.
///
/// Requires `Owner` role on the node.  Returns `503` when the Cognito admin
/// client is not configured (i.e. `COGNITO_USER_POOL_ID` is not set).
async fn invite(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Json(req): Json<InviteRequest>,
) -> Result<(StatusCode, Json<Permission>), ApiError> {
    req.validate()
        .map_err(|e| ApiError::Validation(e.to_string()))?;

    require_owner(state.permissions.as_ref(), &claims, NodeId(id)).await?;

    let cognito = state.cognito_admin.as_ref().ok_or_else(|| {
        ApiError::Internal("invite requires Cognito admin to be configured".to_string())
    })?;

    // The node: its creator for the guard below, its title for the email.
    let node = state.nodes.get(NodeId(id)).await?;
    let node_title = node.title;

    // Look up the email in Cognito.  If not found, an admin creates the
    // user (Cognito then sends a welcome / temp-password email).
    // Track whether this is an existing user — we only send an explicit invite
    // notification for existing users; new users get the Cognito welcome email.
    let (subject_id, notify_email) = match cognito.find_user_by_email(&req.email).await? {
        Some(user) => (user.id, Some(req.email.clone())),
        None => {
            if !is_admin(&claims) {
                return Err(ApiError::Validation(NO_ACCOUNT_FOR_ADDRESS.to_string()));
            }
            let new_user = cognito
                .create_user(&common::admin::CreateAdminUserRequest {
                    email: req.email.clone(),
                    first_name: String::new(),
                    last_name: String::new(),
                    initial_roles: vec!["user".to_string()],
                    send_welcome_email: true,
                })
                .await?;
            // New users receive the Cognito welcome email but no separate
            // invite notification (to avoid sending two emails at once).
            (new_user.id, None)
        }
    };

    // SECURITY: an invite is a grant, and the grant is an upsert. Without
    // this, a granted Owner could invite the creator's own address at a
    // lower role and rewrite the creator's Owner row (2026-11-10). The same
    // guard the other grant, update and revoke routes apply.
    guard_canonical_owner(&claims, &node.owner_id, &subject_id, Some(&req.role))?;

    let role_str = match req.role {
        PermissionRole::Owner => "owner",
        PermissionRole::Editor => "editor",
        PermissionRole::Viewer => "viewer",
    };

    let grant_req = GrantPermissionRequest {
        subject_id,
        role: req.role,
    };
    let perm = state
        .permissions
        .grant(NodeId(id), &claims.sub, grant_req)
        .await?;

    // Send invite notification to existing users (non-fatal — permission already granted).
    if let Some(email) = notify_email {
        let inviter = claims
            .name
            .as_deref()
            .or(claims.email.as_deref())
            .unwrap_or("A collaborator")
            .to_string();
        let node_id_str = id.to_string();
        maybe_notify_invite(
            state.notifier.as_ref().map(|a| a.as_ref()),
            &email,
            &inviter,
            &node_title,
            role_str,
            &node_id_str,
        )
        .await;
    }

    log_activity(
        &state,
        NodeId(id),
        &claims,
        ActivityAction::PermissionGranted,
        json!({ "invited_email": req.email, "role": role_str }),
    )
    .await;
    Ok((StatusCode::CREATED, Json(perm)))
}

// ── Activity log ─────────────────────────────────────────────────────────────

/// Fire-and-forget activity record. Failures are logged as warnings, never
/// propagated — the main operation has already succeeded at this point.
pub(crate) async fn log_activity(
    state: &AppState,
    node_id: NodeId,
    claims: &AuthClaims,
    action: ActivityAction,
    extra: serde_json::Value,
) {
    let actor = ActivityActor::from_claims(claims);
    if let Err(e) = state
        .activity
        .record(
            node_id,
            &actor.subject_id,
            action,
            actor.metadata_with(extra),
        )
        .await
    {
        tracing::warn!("activity log write failed (non-fatal): {e}");
    }
}

/// `GET /nodes/{id}/activity?limit=<n>`
///
/// Returns the most recent activity entries for a node.
/// Defaults to the last 50. Requires Viewer permission.
///
/// `scope` (S6d) narrows it: `history` is what occurred about the node
/// (its History, §10: status, state, cascade, Brief and lifecycle
/// changes), `audit` is who touched it (created, edited, tags, files,
/// sharing, exports). Absent, it is everything, as before. Anything else
/// is a 422.
#[derive(Debug, serde::Deserialize)]
struct ActivityParams {
    limit: Option<i64>,
    /// Kept as text and read after the rights check: a stranger gets the
    /// same 403 whatever they send.
    scope: Option<String>,
}

async fn list_activity(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Query(params): Query<ActivityParams>,
) -> Result<(axum::http::HeaderMap, Json<Vec<ActivityEntry>>), ApiError> {
    require_viewer(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    let limit = params.limit.unwrap_or(50).clamp(1, 200);
    let scope = params
        .scope
        .as_deref()
        .map(|s| {
            common::activity::ActivityScope::parse(s)
                .ok_or_else(|| ApiError::Validation("scope must be history or audit".to_string()))
        })
        .transpose()?;
    // One more than asked, to know whether there are more. The answer
    // says so in a header (`MORE_HEADER`): the count can't, since an
    // entry may still be left out below, after the limit.
    let mut entries = state.activity.list(NodeId(id), limit + 1, scope).await?;
    let wanted = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = entries.len() > wanted;
    entries.truncate(wanted);
    // SECURITY: other nodes an entry refers to are named only if this
    // reader may view them (S6b).
    let mut entries = present_for(&state, &claims, entries, |e| e).await?;
    // SECURITY: names for everyone who can read the node; email addresses
    // (actors' and invitees') for its owners only. Any failure to show
    // ownership redacts.
    if require_owner(state.permissions.as_ref(), &claims, NodeId(id))
        .await
        .is_err()
    {
        common::activity::redact_emails(&mut entries);
    }
    let mut headers = axum::http::HeaderMap::new();
    if more {
        headers.insert(
            common::activity::MORE_HEADER,
            axum::http::HeaderValue::from_static("1"),
        );
    }
    Ok((headers, Json(entries)))
}

// ── Export ────────────────────────────────────────────────────────────────────

#[derive(Debug, serde::Deserialize)]
struct ExportParams {
    /// `markdown` (default) or `json`
    format: Option<String>,
}

/// `GET /nodes/{id}/export?format=markdown|json`
///
/// Returns the node as a downloadable file.
/// - `markdown` (default): YAML front-matter + body
/// - `json`: full Node DTO
///
/// Requires at least Viewer permission.
async fn export_node(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Query(params): Query<ExportParams>,
) -> Result<impl IntoResponse, ApiError> {
    require_viewer(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    let node = state.nodes.get(NodeId(id)).await?;

    let format = params.format.as_deref().unwrap_or("markdown");
    let (body, content_type, filename) = match format {
        "json" => {
            let json = serde_json::to_string_pretty(&node)
                .map_err(|e| ApiError::Internal(format!("JSON serialise failed: {e}")))?;
            let name = export_filename(&node.slug, node.updated_at, "json");
            (json, "application/json; charset=utf-8", name)
        }
        _ => {
            // Build YAML-style front-matter block then append body.
            let node_type = node.node_type.as_str().to_string();
            let status = node.status.as_str().to_string();
            let tag_names: Vec<String> = node.tags.iter().map(|t| t.name.clone()).collect();
            let tags_yaml = if tag_names.is_empty() {
                "[]".to_string()
            } else {
                format!(
                    "[{}]",
                    tag_names
                        .iter()
                        .map(|t| format!("\"{t}\""))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            let front_matter = format!(
                "---\ntitle: \"{}\"\ntype: {node_type}\nstatus: {status}\ntags: {tags_yaml}\ncreated_at: {}\nupdated_at: {}\n---\n\n",
                node.title.replace('"', "\\\""),
                node.created_at.strf("%Y-%m-%dT%H:%M:%SZ"),
                node.updated_at.strf("%Y-%m-%dT%H:%M:%SZ"),
            );
            // A vault reference is written as plain text, `Zoho Vault:
            // "name"`, in the words of the downloader's own registry, as
            // the full export does (#417). The JSON keeps the stored form.
            let vaults = state.vaults.list(&claims.sub).await?;
            let registry = common::vault::Registry::new(&vaults);
            let body = common::vault::as_plain_text(node.body.as_deref().unwrap_or(""), &registry);
            let md = format!("{front_matter}{body}");
            let name = export_filename(&node.slug, node.updated_at, "md");
            (md, "text/markdown; charset=utf-8", name)
        }
    };

    let mut headers = HeaderMap::new();
    headers.insert(
        axum::http::header::CONTENT_TYPE,
        HeaderValue::from_str(content_type)
            .map_err(|e| ApiError::Internal(format!("header value: {e}")))?,
    );
    headers.insert(
        axum::http::header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
            .map_err(|e| ApiError::Internal(format!("header value: {e}")))?,
    );

    log_activity(
        &state,
        NodeId(id),
        &claims,
        ActivityAction::Exported,
        json!({ "format": format }),
    )
    .await;
    Ok((headers, body))
}

// ── Node versions ─────────────────────────────────────────────────────────────

#[derive(Debug, serde::Deserialize)]
struct VersionParams {
    limit: Option<i64>,
    offset: Option<i64>,
}

/// `GET /nodes/{id}/versions?limit=N&offset=M`
/// Returns up to `limit` (default 20, max 50) body snapshots, newest first,
/// after the `offset` newest: every version can be reached, so every one
/// can be read and deleted.
/// Requires Viewer permission.
async fn list_versions(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
    Query(params): Query<VersionParams>,
) -> Result<Json<Vec<NodeVersion>>, ApiError> {
    require_viewer(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    let limit = params
        .limit
        .unwrap_or(20)
        .clamp(1, common::node_version::MAX_LISTED);
    let offset = params.offset.unwrap_or(0).max(0);
    let mut versions = state.node_versions.list(NodeId(id), limit, offset).await?;
    for v in &mut versions {
        v.for_reader(&claims.sub);
    }
    Ok(Json(versions))
}

/// `DELETE /nodes/{id}/versions/{version_id}`: one saved version, for good.
///
/// SECURITY: Owner on the node, as deleting the node itself is, and not an
/// editor: the versions are the owner's way back from what an editor or a
/// token does to the body, and this can't be undone. Open to a token with
/// `versions:delete`, under the same rule. The rights come first, so a
/// stranger learns nothing about an id. Activity says that it was done and
/// by whom, never what the version said.
async fn delete_version(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<crate::auth::api_token::TokenCaller>>,
    Path((id, version_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    require_owner(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    state
        .node_versions
        .delete(
            NodeId(id),
            Which::One(NodeVersionId(version_id)),
            &state_actor(&claims, caller.is_some()),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, serde::Deserialize)]
struct OldVersionsParams {
    through: Option<Uuid>,
}

/// `DELETE /nodes/{id}/versions?through={version_id}`: that version and
/// every older one, never the node's current text. The same rule as
/// [`delete_version`]. `through` is required (422, from the request alone):
/// see `common::node_version::NEEDS_THROUGH`.
async fn delete_old_versions(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    caller: Option<Extension<crate::auth::api_token::TokenCaller>>,
    Path(id): Path<Uuid>,
    Query(params): Query<OldVersionsParams>,
) -> Result<Json<VersionsDeleted>, ApiError> {
    let through = params
        .through
        .ok_or_else(|| ApiError::Validation(NEEDS_THROUGH.to_string()))?;
    require_owner(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    let deleted = state
        .node_versions
        .delete(
            NodeId(id),
            Which::Through(NodeVersionId(through)),
            &state_actor(&claims, caller.is_some()),
        )
        .await?;
    Ok(Json(VersionsDeleted { deleted }))
}

/// `POST /nodes/{id}/versions/{version_id}/restore`
/// Restores the node body to the selected snapshot. Records a new snapshot
/// of the restored body and logs an Edited activity entry.
/// Requires Editor permission.
async fn restore_version(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path((id, version_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<Node>, ApiError> {
    require_editor(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    let version = state.node_versions.get(NodeVersionId(version_id)).await?;
    // Verify the version belongs to this node.
    if version.node_id != NodeId(id) {
        return Err(ApiError::NotFound(
            "version does not belong to this node".to_string(),
        ));
    }
    // `restore_body`, not `update`: an old version's text is not
    // something the caller typed, so it makes no mention real (S9).
    let node = state
        .nodes
        .restore_body(
            NodeId(id),
            version.body.clone(),
            &ActivityActor::from_claims(&claims),
        )
        .await?;
    sync_wikilinks(&state, node.id, &node.owner_id, &version.body).await?;
    // Snapshot the restored body, awaited like a save's (#281, 1.12): the
    // spawn that was here could land after the next save's snapshot.
    snapshot_body(
        state.node_versions.as_ref(),
        node.id,
        &version.body,
        &claims.sub,
        None,
    )
    .await;
    log_activity(
        &state,
        node.id,
        &claims,
        ActivityAction::Edited,
        json!({ "title": node.title, "restored_from": version_id }),
    )
    .await;
    Ok(Json(node))
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Resolve wiki-link titles in `body` to node IDs and sync `wiki_link` edges.
/// SECURITY: titles resolve among the nodes **visible to** `owner_id` (the
/// source node's owner): their own first, then ones shared with them
/// (`find_ids_by_titles`; ONTOLOGY §14 allows it). A link can never point
/// into a node its author can't see.
async fn sync_wikilinks(
    state: &AppState,
    source_id: NodeId,
    owner_id: &str,
    body: &str,
) -> Result<(), ApiError> {
    let titles = parse_wikilink_titles(body);
    // Resolve all wiki-link titles in a single batched query rather than one
    // round-trip per title on every node save.
    let target_ids: Vec<NodeId> = if titles.is_empty() {
        Vec::new()
    } else {
        let lowered: Vec<String> = titles.iter().map(|t| t.to_lowercase()).collect();
        let by_title = state.nodes.find_ids_by_titles(owner_id, &lowered).await?;
        lowered
            .iter()
            .filter_map(|lt| by_title.get(lt).copied())
            .collect()
    };
    state.edges.sync_wikilinks(source_id, &target_ids).await?;
    Ok(())
}

/// Duplicate a node — creates a copy with the same body, type, and tags.
/// The new node's title is suffixed with " (copy)" and its status is reset
/// to `Draft`.  The caller becomes the owner of the duplicate.
async fn duplicate_node(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(id): Path<Uuid>,
) -> Result<(StatusCode, Json<Node>), ApiError> {
    require_viewer(state.permissions.as_ref(), &claims, NodeId(id)).await?;
    let src = state.nodes.get(NodeId(id)).await?;

    let req = CreateNodeRequest {
        title: format!("{} (copy)", src.title),
        body: src.body.clone(),
        node_type: src.node_type.clone(),
        status: Some(common::node::NodeStatus::Draft),
        metadata: src.metadata.clone(),
        project_status: copied_status(&src),
        template_id: None,
    };
    // `duplicate`, not `create`: the copied text's mentions are real
    // in the copy only where they were real, and the caller's own, on
    // the source (S9).
    let dup = state.nodes.duplicate(&claims.sub, req, NodeId(id)).await?;

    // Auto-grant Owner permission for the duplicating user.
    let owner_req = GrantPermissionRequest {
        subject_id: claims.sub.clone(),
        role: PermissionRole::Owner,
    };
    state
        .permissions
        .grant(dup.id, &claims.sub, owner_req)
        .await
        .map_err(|e| ApiError::Internal(format!("auto-grant owner permission failed: {e}")))?;

    // Copy tags from the source node.
    let tags = state
        .tags
        .list_for_node(NodeId(id))
        .await
        .unwrap_or_default();
    for tag in tags {
        // Non-fatal, but never silent (#281, 1.12): the copy exists by now.
        if let Err(e) = state.tags.attach(dup.id, tag.id).await {
            tracing::warn!(node_id = %dup.id, tag_id = %tag.id, error = %e,
                "copying a tag to the duplicate failed");
        }
    }

    if let Some(ref body) = dup.body {
        sync_wikilinks(&state, dup.id, &dup.owner_id, body).await?;
    }

    let mut meta = json!({ "title": dup.title, "duplicated_from": id });
    with_initial_status(&mut meta, dup.project_status.as_deref());
    log_activity(&state, dup.id, &claims, ActivityAction::Created, meta).await;

    Ok((StatusCode::CREATED, Json(dup)))
}

/// Download name for a single-node export: `{slug}-{updated_at}.{ext}`,
/// e.g. `project-plan-20261023T1937.md`. The slug (not the title) matches the
/// bulk ZIP's per-entry names and is already URL-safe; the `updated_at` stamp
/// keeps successive exports of an edited node from colliding as
/// `Project (1).md`, `Project (2).md`, … and says which version each file is.
fn export_filename(slug: &str, updated_at: Timestamp, ext: &str) -> String {
    let stem: String = sanitize_filename(slug).chars().take(120).collect();
    let stem = if stem == "upload" {
        "node".to_string()
    } else {
        stem
    };
    format!("{stem}-{}.{ext}", updated_at.strf("%Y%m%dT%H%M"))
}

/// Strip characters that could inject HTTP headers or break Content-Disposition.
/// Keeps ASCII letters, digits, dots, dashes, underscores, and spaces.
/// Truncates to 200 chars and falls back to "upload" if the result is empty.
fn sanitize_filename(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' '))
        .take(200)
        .collect();
    if clean.trim().is_empty() {
        "upload".to_string()
    } else {
        clean
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::id::ActivityId;
    use common::node::NodeType;
    use common::when::Duration;

    fn create(node_type: NodeType, body: &str, given: Option<&str>) -> CreateNodeRequest {
        CreateNodeRequest {
            title: "t".into(),
            node_type,
            body: Some(body.into()),
            metadata: json!({}),
            status: None,
            project_status: given.map(str::to_string),
            template_id: None,
        }
    }

    #[test]
    fn a_new_project_takes_its_templates_status_token_and_drops_the_copy() {
        let mut req = create(
            NodeType::Project,
            "## Status\n\n- On hold\n\n## Goals\n",
            None,
        );
        initial_project_status(&mut req).unwrap();
        assert_eq!(req.project_status.as_deref(), Some("On hold"));
        assert_eq!(req.body.as_deref(), Some("## Goals\n"));
    }

    #[test]
    fn a_new_project_without_a_token_starts_active() {
        let mut req = create(NodeType::Project, "## Goals\n", None);
        initial_project_status(&mut req).unwrap();
        assert_eq!(req.project_status.as_deref(), Some(project_status::DEFAULT));
        assert_eq!(req.body.as_deref(), Some("## Goals\n"));
    }

    #[test]
    fn a_given_status_wins_is_normalized_and_leaves_the_body_alone() {
        let body = "## Status\n\n- Active\n";
        let mut req = create(NodeType::Project, body, Some("  Blocked  "));
        initial_project_status(&mut req).unwrap();
        assert_eq!(req.project_status.as_deref(), Some("Blocked"));
        assert_eq!(req.body.as_deref(), Some(body));
        let mut bad = create(NodeType::Project, "", Some(&"x".repeat(41)));
        assert!(initial_project_status(&mut bad).is_err());
    }

    #[test]
    fn other_types_get_no_status_and_keep_their_body() {
        let body = "## Status\n\nActive\n";
        let mut req = create(NodeType::Article, body, None);
        initial_project_status(&mut req).unwrap();
        assert_eq!(req.project_status, None);
        assert_eq!(req.body.as_deref(), Some(body));
    }

    #[test]
    fn a_duplicate_keeps_a_projects_status_but_drops_anyone_elses() {
        let node = |node_type: NodeType| Node {
            id: common::id::NodeId(uuid::Uuid::nil()),
            owner_id: "o".into(),
            node_type,
            title: "t".into(),
            slug: "t".into(),
            body: None,
            metadata: json!({}),
            status: common::node::NodeStatus::Draft,
            project_status: Some("Active".into()),
            project_state: None,
            project_state_at: None,
            tags: vec![],
            pinned: false,
            created_at: Timestamp::now(),
            updated_at: Timestamp::now(),
            edge_count: 0,
        };
        assert_eq!(
            copied_status(&node(NodeType::Project)).as_deref(),
            Some("Active")
        );
        assert_eq!(copied_status(&node(NodeType::Article)), None);
        // A copy is active: it doesn't start with a label that says, or
        // hints, that it is anything else.
        for label in ["Done", "Cancelled", "On hold", "Done, awaiting invoice"] {
            let mut closed = node(NodeType::Project);
            closed.project_status = Some(label.into());
            closed.project_state = Some(ProjectState::Complete);
            assert_eq!(copied_status(&closed).as_deref(), Some("Active"), "{label}");
        }
        let mut unlabelled = node(NodeType::Project);
        unlabelled.project_status = None;
        assert_eq!(copied_status(&unlabelled), None, "none to copy");
        let mut blocked = node(NodeType::Project);
        blocked.project_status = Some("Blocked".into());
        assert_eq!(copied_status(&blocked).as_deref(), Some("Blocked"));
    }

    #[test]
    fn a_given_status_on_another_type_is_refused_but_blank_passes() {
        // §3.2 (#216): only Projects have a project status.
        let mut req = create(NodeType::Article, "", Some("Active"));
        let refused = initial_project_status(&mut req);
        assert!(
            matches!(&refused, Err(ApiError::Validation(m)) if m == "only Projects have a project status"),
            "got {refused:?}"
        );
        let mut blank = create(NodeType::Area, "", Some("   "));
        initial_project_status(&mut blank).unwrap();
        assert_eq!(blank.project_status, None, "blank is no status");
    }

    fn entry(action: ActivityAction, subject: &str, age_minutes: i64) -> ActivityEntry {
        ActivityEntry {
            id: ActivityId(Uuid::new_v4()),
            node_id: NodeId(Uuid::new_v4()),
            subject_id: subject.to_string(),
            action,
            metadata: json!({}),
            created_at: Timestamp::now() - Duration::minutes(age_minutes),
        }
    }

    /// A version history kept in memory, newest last.
    #[derive(Default)]
    struct MemVersions(std::sync::Mutex<Vec<String>>);

    #[async_trait::async_trait]
    impl crate::repo::node_version::NodeVersionRepo for MemVersions {
        async fn list_all(&self) -> Result<Vec<NodeVersion>, common::EmberTroveError> {
            Ok(vec![])
        }
        async fn record(
            &self,
            _: NodeId,
            body: &str,
            _: &str,
        ) -> Result<(), common::EmberTroveError> {
            self.0.lock().expect("lock").push(body.to_string());
            Ok(())
        }
        async fn list(
            &self,
            node_id: NodeId,
            limit: i64,
            _: i64,
        ) -> Result<Vec<NodeVersion>, common::EmberTroveError> {
            let bodies = self.0.lock().expect("lock");
            Ok(bodies
                .iter()
                .rev()
                .take(usize::try_from(limit).unwrap_or(0))
                .map(|body| NodeVersion {
                    id: NodeVersionId(Uuid::new_v4()),
                    node_id,
                    body: body.clone(),
                    created_by: "someone".to_string(),
                    created_at: Timestamp::now(),
                    via_token: false,
                    via_token_name: None,
                    is_current: false,
                })
                .collect())
        }
        async fn delete(
            &self,
            _: NodeId,
            _: Which,
            _: &ActivityActor,
        ) -> Result<u64, common::EmberTroveError> {
            Ok(0)
        }
        async fn get(&self, _: NodeVersionId) -> Result<NodeVersion, common::EmberTroveError> {
            Err(common::EmberTroveError::NotFound("version".to_string()))
        }
    }

    #[tokio::test]
    async fn a_snapshot_is_stored_before_the_call_returns_and_in_order() {
        // #281, 1.12: restoring a version snapshotted in a detached task,
        // so the write could land after the next save's. `snapshot_body`
        // is awaited by both the save and the restore.
        let versions = MemVersions::default();
        let node = NodeId(Uuid::new_v4());
        snapshot_body(&versions, node, "restored", "me", None).await;
        assert_eq!(*versions.0.lock().expect("lock"), ["restored"]);
        snapshot_body(&versions, node, "next save", "me", None).await;
        assert_eq!(*versions.0.lock().expect("lock"), ["restored", "next save"]);
        // The same body again (an autosave repeat, or restoring the newest
        // version) adds nothing.
        snapshot_body(&versions, node, "next save", "me", None).await;
        assert_eq!(versions.0.lock().expect("lock").len(), 2);
    }

    #[test]
    fn export_filename_uses_slug_and_updated_stamp() {
        let at = Timestamp::parse("2026-10-23T19:37:12Z").unwrap();
        assert_eq!(
            export_filename("project-plan", at, "md"),
            "project-plan-20261023T1937.md"
        );
        assert_eq!(
            export_filename("project-plan", at, "json"),
            "project-plan-20261023T1937.json"
        );
    }

    #[test]
    fn export_filename_strips_header_breaking_chars_and_falls_back() {
        let at = Timestamp::now();
        // Defense in depth: slugs are already URL-safe, but nothing that can
        // break Content-Disposition (quotes, CR/LF) may reach the header.
        let name = export_filename("a\"b\r\nc", at, "md");
        assert!(name.starts_with("abc-"), "{name}");
        assert!(!name.contains(['"', '\r', '\n']));
        assert!(export_filename("", at, "md").starts_with("node-"));
    }

    #[test]
    fn snapshot_needed_when_no_prior_version() {
        assert!(version_snapshot_needed(None, "body"));
    }

    #[test]
    fn snapshot_skipped_when_body_unchanged() {
        // Title/status-only saves and autosave repeats must not pile up
        // duplicate version rows.
        assert!(!version_snapshot_needed(Some("body"), "body"));
    }

    #[test]
    fn snapshot_needed_when_body_changed() {
        assert!(version_snapshot_needed(Some("old"), "new"));
    }

    fn upd() -> UpdateNodeRequest {
        UpdateNodeRequest {
            title: None,
            body: None,
            metadata: None,
            status: None,
            project_status: None,
            expected_updated_at: None,
        }
    }

    #[test]
    fn a_save_of_only_what_history_records_logs_no_edit() {
        // #208: the status chip's save is logged as status_changed alone.
        let chip = UpdateNodeRequest {
            project_status: Some(Some("Blocked".into())),
            ..upd()
        };
        assert!(is_history_only(&chip));
        let clear = UpdateNodeRequest {
            project_status: Some(None),
            ..upd()
        };
        assert!(is_history_only(&clear), "clearing is a status change too");
        let precondition = UpdateNodeRequest {
            expected_updated_at: Some(Timestamp::now()),
            ..chip.clone()
        };
        assert!(
            is_history_only(&precondition),
            "a version check isn't an edit"
        );
        // S6d: so is a bare publish or archive (lifecycle_changed), alone
        // or with the status label.
        let publish = UpdateNodeRequest {
            status: Some(common::node::NodeStatus::Published),
            ..upd()
        };
        assert!(is_history_only(&publish));
        let both = UpdateNodeRequest {
            status: Some(common::node::NodeStatus::Archived),
            ..chip.clone()
        };
        assert!(is_history_only(&both));
        let with_body = UpdateNodeRequest {
            body: Some("x".into()),
            ..chip.clone()
        };
        assert!(!is_history_only(&with_body), "an edit still logs Edited");
        // The editor saves the lifecycle with the text: that is an edit.
        let full_save = UpdateNodeRequest {
            title: Some("t".into()),
            ..publish.clone()
        };
        assert!(!is_history_only(&full_save));
        assert!(!is_history_only(&upd()), "nothing History records");
    }

    #[test]
    fn a_created_entry_records_the_initial_status_when_there_is_one() {
        let mut meta = json!({ "title": "p" });
        with_initial_status(&mut meta, Some("Active"));
        assert_eq!(meta, json!({ "title": "p", "project_status": "Active" }));
        let mut none = json!({ "title": "a" });
        with_initial_status(&mut none, None);
        assert_eq!(none, json!({ "title": "a" }));
    }

    #[test]
    fn edit_log_needed_when_no_prior_activity() {
        assert!(edit_activity_needed(None, "sub-a", Timestamp::now()));
    }

    #[test]
    fn edit_log_coalesced_within_window_same_subject() {
        let e = entry(ActivityAction::Edited, "sub-a", 5);
        assert!(!edit_activity_needed(Some(&e), "sub-a", Timestamp::now()));
    }

    #[test]
    fn edit_log_needed_after_window_elapsed() {
        let e = entry(ActivityAction::Edited, "sub-a", 20);
        assert!(edit_activity_needed(Some(&e), "sub-a", Timestamp::now()));
    }

    #[test]
    fn edit_log_needed_for_different_subject() {
        let e = entry(ActivityAction::Edited, "sub-b", 5);
        assert!(edit_activity_needed(Some(&e), "sub-a", Timestamp::now()));
    }
}
