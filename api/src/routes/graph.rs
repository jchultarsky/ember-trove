use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, put},
};
use common::{
    auth::AuthClaims,
    graph::{
        GraphData, GraphLink, LinkKind, NodePosition, SavePositionRequest, SavePositionsRequest,
        SaveVertexPositionsRequest, drawn_links, drawn_positions,
    },
    id::NodeId,
};
use uuid::Uuid;

use crate::{
    auth::permissions::{require_viewer, subject_scope},
    error::ApiError,
    state::AppState,
};

/// Hard cap on a single batch position write (DoS guard).
const MAX_BATCH_POSITIONS: usize = 2000;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(get_graph))
        .route("/positions", get(list_positions))
        .route("/positions", put(upsert_positions_batch))
        .route("/positions/{node_id}", put(upsert_position))
        .route("/vertex-positions", put(save_vertex_positions))
}

/// `GET /api/graph`: everything the graph view draws, in one request
/// (performance P1): nodes without bodies, edges and saved positions. Each
/// part keeps its own route's scope: nodes as `GET /nodes` (owned or
/// shared), edges as `GET /edges` and positions as `GET /graph/positions`
/// (owned). Admins (`None`) see all, as on those routes.
///
/// S13 (#390): also the caller's People and Companies, the tasks still to
/// do on the nodes drawn, the links between them and the caller's kept
/// places. SECURITY: People, Companies, their links and the kept places
/// are read for `claims.sub` itself, never a scope (no admin bypass);
/// tasks and memberships' nodes keep the nodes' scope. A link is answered
/// only when both its ends are (`drawn_links`).
async fn get_graph(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<GraphData>, ApiError> {
    let subject = subject_scope(&claims);
    let owner = claims.sub.as_str();
    let (nodes, edges, positions, people, companies, tasks, links, kept) = tokio::try_join!(
        state.graph.list_nodes(subject),
        state.edges.list_visible(subject),
        state.graph.list_positions(subject),
        state.graph.list_people(owner),
        state.graph.list_companies(owner),
        state.graph.list_tasks(subject),
        state.graph.list_links(owner, subject),
        state.graph.list_vertex_positions(owner),
    )?;
    let vertex_positions = drawn_positions(kept, &people, &companies, &tasks);
    let task_links: Vec<GraphLink> = tasks
        .iter()
        .map(|t| GraphLink {
            kind: LinkKind::TaskOf,
            from: t.id.0,
            to: t.node_id.0,
            label: None,
        })
        .collect();
    let mut data = GraphData {
        nodes,
        edges,
        positions,
        people,
        companies,
        tasks,
        links: Vec::new(),
        vertex_positions,
    };
    data.links = drawn_links(links.into_iter().chain(task_links).collect(), &data);
    Ok(Json(data))
}

/// `PUT /graph/vertex-positions` (S13): keeps where the caller put People,
/// Companies and Tasks in their own graph. SECURITY: written for
/// `claims.sub`; the repo drops a person or company that isn't the caller's
/// and a task on a node the caller can't view (an admin may place any
/// task, as any node is in their graph). Nothing says which were dropped.
async fn save_vertex_positions(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(req): Json<SaveVertexPositionsRequest>,
) -> Result<StatusCode, ApiError> {
    if req.positions.len() > MAX_BATCH_POSITIONS {
        return Err(ApiError::Validation(format!(
            "too many positions (max {MAX_BATCH_POSITIONS})"
        )));
    }
    state
        .graph
        .save_vertex_positions(&claims.sub, subject_scope(&claims), &req.positions)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_positions(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
) -> Result<Json<Vec<NodePosition>>, ApiError> {
    // SECURITY: scope to the caller's own nodes so positions can't be used to
    // enumerate other owners' node IDs. Admins (None) see all.
    let subject = subject_scope(&claims);
    let positions = state.graph.list_positions(subject).await?;
    Ok(Json(positions))
}

async fn upsert_positions_batch(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Json(req): Json<SavePositionsRequest>,
) -> Result<StatusCode, ApiError> {
    if req.positions.len() > MAX_BATCH_POSITIONS {
        return Err(ApiError::Validation(format!(
            "too many positions (max {MAX_BATCH_POSITIONS})"
        )));
    }
    // SECURITY: the repo write is owner-scoped (rows for nodes the caller
    // doesn't own are dropped), so a client can't tamper with other owners'
    // graph layouts. Admins (None) may write any node's position.
    let subject = subject_scope(&claims);
    let tuples: Vec<(Uuid, f64, f64)> = req
        .positions
        .into_iter()
        .map(|(node_id, x, y)| (node_id.0, x, y))
        .collect();
    state.graph.save_positions(&tuples, subject).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn upsert_position(
    State(state): State<AppState>,
    Extension(claims): Extension<AuthClaims>,
    Path(node_id): Path<Uuid>,
    Json(req): Json<SavePositionRequest>,
) -> Result<StatusCode, ApiError> {
    require_viewer(state.permissions.as_ref(), &claims, NodeId(node_id)).await?;
    // SECURITY: node_positions is one shared layout per node, so a viewer must
    // not move the owner's nodes. Route through the owner-scoped batch write
    // (same rule as PUT /graph/positions): a non-owner's write is dropped.
    state
        .graph
        .save_positions(&[(node_id, req.x, req.y)], subject_scope(&claims))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
