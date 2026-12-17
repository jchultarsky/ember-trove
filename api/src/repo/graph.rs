use std::collections::HashMap;

use async_trait::async_trait;
use common::{
    EmberTroveError,
    graph::{
        GRAPH_PREVIEW_CHARS, GraphCompany, GraphLink, GraphNode, GraphPerson, GraphTag, GraphTask,
        LinkKind, NodePosition, VertexKind, VertexPosition,
    },
    id::{CompanyId, NodeId, PersonId, TagId, TaskId},
    markdown::plain_preview,
    node::{NodeStatus, NodeType},
    task::TaskStatus,
};
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

/// How much of a body the graph reads to make its preview. The preview
/// keeps 100 characters of text; this leaves room for headings and code
/// the preview skips, without reading whole bodies (P1, 2026-11-02).
const PREVIEW_SOURCE_CHARS: i32 = 2_000;

#[async_trait]
pub trait GraphRepo: Send + Sync {
    /// Every node the graph draws, without bodies (a short plain-text
    /// preview instead). SECURITY: the same visibility as `GET /nodes`:
    /// `Some(sub)` gets the nodes it owns or holds a permission on, `None`
    /// (admin) all of them. Archived nodes are included, as the graph always
    /// showed them.
    async fn list_nodes(&self, subject: Option<&str>) -> Result<Vec<GraphNode>, EmberTroveError>;
    /// List node positions. SECURITY: scoped to `subject`'s owned nodes
    /// (`Some(sub)`); `None` (admin) returns all. Prevents enumerating other
    /// owners' node IDs/coordinates.
    async fn list_positions(
        &self,
        subject: Option<&str>,
    ) -> Result<Vec<NodePosition>, EmberTroveError>;
    /// Batch upsert positions. SECURITY: only positions for nodes owned by
    /// `subject` are written (`None` = admin, no filter); rows for nodes the
    /// caller doesn't own are silently dropped, preventing cross-user tampering.
    async fn save_positions(
        &self,
        positions: &[(Uuid, f64, f64)],
        subject: Option<&str>,
    ) -> Result<(), EmberTroveError>;

    // ── S13 (#390): People, Companies and Tasks as vertices ────────────

    /// The owner's People, by name. SECURITY: `owner` is the caller's own
    /// sub, never a scope: no admin reads another account's registry.
    async fn list_people(&self, owner: &str) -> Result<Vec<GraphPerson>, EmberTroveError>;
    /// The owner's Companies, by name. Owner only, as for People.
    async fn list_companies(&self, owner: &str) -> Result<Vec<GraphCompany>, EmberTroveError>;
    /// Tasks still to do, not trashed, on the nodes `subject` can view
    /// (the nodes' own scope: `None` is the admin's).
    async fn list_tasks(&self, subject: Option<&str>) -> Result<Vec<GraphTask>, EmberTroveError>;
    /// Memberships of the owner's own people on nodes `subject` can view,
    /// and the owner's people's links to the owner's companies.
    async fn list_links(
        &self,
        owner: &str,
        subject: Option<&str>,
    ) -> Result<Vec<GraphLink>, EmberTroveError>;
    /// The owner's kept places, every kind.
    async fn list_vertex_positions(
        &self,
        owner: &str,
    ) -> Result<Vec<VertexPosition>, EmberTroveError>;
    /// Keeps places in the owner's graph. SECURITY: a person or a company
    /// is written only when it is the owner's (and the keys of migration 065
    /// refuse anything else); a task only when `subject` can view its node.
    /// Anything else is dropped, as for node positions.
    async fn save_vertex_positions(
        &self,
        owner: &str,
        subject: Option<&str>,
        positions: &[VertexPosition],
    ) -> Result<(), EmberTroveError>;
}

pub struct PgGraphRepo {
    pool: PgPool,
}

impl PgGraphRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[derive(sqlx::FromRow)]
struct GraphNodeRow {
    id: Uuid,
    title: String,
    node_type: String,
    status: String,
    pinned: bool,
    body_head: Option<String>,
}

#[derive(sqlx::FromRow)]
struct GraphTagRow {
    node_id: Uuid,
    id: Uuid,
    color: String,
}

#[derive(sqlx::FromRow)]
struct NamedRow {
    id: Uuid,
    name: String,
}

#[derive(sqlx::FromRow)]
struct TaskRow {
    id: Uuid,
    node_id: Uuid,
    title: String,
    status: String,
}

#[derive(sqlx::FromRow)]
struct LinkRow {
    from_id: Uuid,
    to_id: Uuid,
    label: Option<String>,
}

#[derive(sqlx::FromRow)]
struct VertexPositionRow {
    owner_id: String,
    person_id: Option<Uuid>,
    company_id: Option<Uuid>,
    task_id: Option<Uuid>,
    x: f64,
    y: f64,
}

impl VertexPositionRow {
    fn position(self) -> Option<(String, VertexPosition)> {
        let (kind, id) = match (self.person_id, self.company_id, self.task_id) {
            (Some(id), None, None) => (VertexKind::Person, id),
            (None, Some(id), None) => (VertexKind::Company, id),
            (None, None, Some(id)) => (VertexKind::Task, id),
            // The CHECK of migration 065 makes this impossible.
            _ => return None,
        };
        Some((
            self.owner_id,
            VertexPosition {
                kind,
                id,
                x: self.x,
                y: self.y,
            },
        ))
    }
}

/// The column of `graph_vertex_positions` a kind is kept in. A fixed
/// word, never text from a request.
const fn vertex_column(kind: VertexKind) -> &'static str {
    match kind {
        VertexKind::Person => "person_id",
        VertexKind::Company => "company_id",
        VertexKind::Task => "task_id",
    }
}

/// Every account's kept places (S13), for the backup's snapshot.
pub(crate) async fn list_all_vertex_positions_on<'e, E: sqlx::PgExecutor<'e>>(
    ex: E,
) -> Result<Vec<(String, VertexPosition)>, EmberTroveError> {
    vertex_positions_on(ex, None).await
}

async fn vertex_positions_on<'e, E: sqlx::PgExecutor<'e>>(
    ex: E,
    owner: Option<&str>,
) -> Result<Vec<(String, VertexPosition)>, EmberTroveError> {
    let rows = sqlx::query_as::<_, VertexPositionRow>(
        "SELECT owner_id, person_id, company_id, task_id, x, y
         FROM graph_vertex_positions
         WHERE ($1::text IS NULL OR owner_id = $1::text)
         ORDER BY owner_id, person_id, company_id, task_id",
    )
    .bind(owner)
    .fetch_all(ex)
    .await
    .map_err(|e| EmberTroveError::Internal(format!("vertex positions failed: {e}")))?;
    Ok(rows
        .into_iter()
        .filter_map(VertexPositionRow::position)
        .collect())
}

/// Puts one kept place back on restore, only where its vertex is there
/// now and (for a person or a company) is the place's own account's. An
/// archive is a file someone can edit: the keys of migration 065 would
/// refuse a stranger's person besides, and this leaves it out instead.
pub(crate) async fn insert_restored_vertex_position_on<'e, E: sqlx::PgExecutor<'e>>(
    ex: E,
    owner: &str,
    p: &VertexPosition,
) -> Result<(), EmberTroveError> {
    if !(p.x.is_finite() && p.y.is_finite()) {
        return Ok(());
    }
    let (column, there) = match p.kind {
        VertexKind::Person => (
            "person_id",
            "EXISTS (SELECT 1 FROM people WHERE id = $2 AND owner_id = $1)",
        ),
        VertexKind::Company => (
            "company_id",
            "EXISTS (SELECT 1 FROM companies WHERE id = $2 AND owner_id = $1)",
        ),
        VertexKind::Task => ("task_id", "EXISTS (SELECT 1 FROM node_tasks WHERE id = $2)"),
    };
    let sql = format!(
        "INSERT INTO graph_vertex_positions (owner_id, {column}, x, y)
         SELECT $1, $2, $3, $4 WHERE {there}
         ON CONFLICT DO NOTHING"
    );
    sqlx::query(AssertSqlSafe(sql))
        .bind(owner)
        .bind(p.id)
        .bind(p.x)
        .bind(p.y)
        .execute(ex)
        .await
        // Never the driver's detail: it can quote a row.
        .map_err(|_| EmberTroveError::Internal("restore a graph position failed".into()))?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct NodePositionRow {
    node_id: Uuid,
    x: f64,
    y: f64,
}

/// Saved graph positions: one owner's, or everyone's with `None`. A free
/// function so the backup can run it on its one snapshot transaction
/// (`backup::read_snapshot`).
pub(crate) async fn list_positions_on<'e, E: sqlx::PgExecutor<'e>>(
    ex: E,
    subject: Option<&str>,
) -> Result<Vec<NodePosition>, EmberTroveError> {
    let rows = sqlx::query_as::<_, NodePositionRow>(
        "SELECT p.node_id, p.x, p.y
         FROM node_positions p
         JOIN nodes n ON n.id = p.node_id
         WHERE ($1::text IS NULL OR n.owner_id = $1::text)",
    )
    .bind(subject)
    .fetch_all(ex)
    .await
    .map_err(|e| EmberTroveError::Internal(format!("list_positions failed: {e}")))?;

    Ok(rows
        .into_iter()
        .map(|r| NodePosition {
            node_id: NodeId(r.node_id),
            x: r.x,
            y: r.y,
        })
        .collect())
}

#[async_trait]
impl GraphRepo for PgGraphRepo {
    async fn list_nodes(&self, subject: Option<&str>) -> Result<Vec<GraphNode>, EmberTroveError> {
        let sql = format!(
            "SELECT n.id, n.title, n.node_type::text AS node_type, n.status::text AS status,
                    n.pinned, substring(n.body FROM 1 FOR $2) AS body_head
             FROM nodes n
             WHERE {visible}
             ORDER BY n.pinned DESC, n.updated_at DESC",
            visible = super::visible_among_many("n", 1),
        );
        let rows = sqlx::query_as::<_, GraphNodeRow>(AssertSqlSafe(sql))
            .bind(subject)
            .bind(PREVIEW_SOURCE_CHARS)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| EmberTroveError::Internal(format!("graph nodes failed: {e}")))?;

        let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
        let mut tags: HashMap<Uuid, Vec<GraphTag>> = HashMap::new();
        if !ids.is_empty() {
            let tag_rows = sqlx::query_as::<_, GraphTagRow>(
                "SELECT nt.node_id, t.id, t.color
                 FROM tags t JOIN node_tags nt ON nt.tag_id = t.id
                 WHERE nt.node_id = ANY($1)
                 ORDER BY t.name",
            )
            .bind(&ids)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| EmberTroveError::Internal(format!("graph tags failed: {e}")))?;
            for t in tag_rows {
                tags.entry(t.node_id).or_default().push(GraphTag {
                    id: TagId(t.id),
                    color: t.color,
                });
            }
        }

        rows.into_iter()
            .map(|r| {
                Ok(GraphNode {
                    id: NodeId(r.id),
                    title: r.title,
                    node_type: super::parse_wire(&r.node_type, "node_type", NodeType::parse)?,
                    status: super::parse_wire(&r.status, "node_status", NodeStatus::parse)?,
                    pinned: r.pinned,
                    tags: tags.remove(&r.id).unwrap_or_default(),
                    preview: r
                        .body_head
                        .as_deref()
                        .and_then(|b| plain_preview(b, GRAPH_PREVIEW_CHARS)),
                })
            })
            .collect()
    }

    async fn list_positions(
        &self,
        subject: Option<&str>,
    ) -> Result<Vec<NodePosition>, EmberTroveError> {
        list_positions_on(&self.pool, subject).await
    }

    async fn save_positions(
        &self,
        positions: &[(Uuid, f64, f64)],
        subject: Option<&str>,
    ) -> Result<(), EmberTroveError> {
        if positions.is_empty() {
            return Ok(());
        }

        // Single round-trip batched UPSERT using parallel-array UNNEST.
        // Earlier impl issued one INSERT per row inside a transaction (N
        // round-trips to Postgres) plus a `DELETE FROM node_positions` that
        // wiped all users' rows; the FK cascade on `nodes(id)` already
        // cleans up positions when a node is deleted, so the delete is
        // redundant.
        let (ids, xs, ys): (Vec<Uuid>, Vec<f64>, Vec<f64>) = positions.iter().fold(
            (
                Vec::with_capacity(positions.len()),
                Vec::with_capacity(positions.len()),
                Vec::with_capacity(positions.len()),
            ),
            |(mut ids, mut xs, mut ys), (id, x, y)| {
                ids.push(*id);
                xs.push(*x);
                ys.push(*y);
                (ids, xs, ys)
            },
        );

        // SECURITY: join to `nodes` and filter by owner so a caller can only
        // write positions for nodes they own (admins pass NULL = no filter).
        // Rows referencing other owners' (or nonexistent) nodes are dropped.
        sqlx::query(
            "INSERT INTO node_positions (node_id, x, y)
             SELECT u.node_id, u.x, u.y
             FROM UNNEST($1::uuid[], $2::double precision[], $3::double precision[])
                  AS u(node_id, x, y)
             JOIN nodes n ON n.id = u.node_id
             WHERE ($4::text IS NULL OR n.owner_id = $4::text)
             ON CONFLICT (node_id) DO UPDATE
             SET x = EXCLUDED.x, y = EXCLUDED.y, updated_at = now()",
        )
        .bind(&ids[..])
        .bind(&xs[..])
        .bind(&ys[..])
        .bind(subject)
        .execute(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("save_positions failed: {e}")))?;

        Ok(())
    }

    async fn list_people(&self, owner: &str) -> Result<Vec<GraphPerson>, EmberTroveError> {
        let rows = sqlx::query_as::<_, NamedRow>(
            "SELECT id, display_name AS name FROM people WHERE owner_id = $1 ORDER BY display_name, id",
        )
        .bind(owner)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("graph people failed: {e}")))?;
        Ok(rows
            .into_iter()
            .map(|r| GraphPerson {
                id: PersonId(r.id),
                name: r.name,
            })
            .collect())
    }

    async fn list_companies(&self, owner: &str) -> Result<Vec<GraphCompany>, EmberTroveError> {
        let rows = sqlx::query_as::<_, NamedRow>(
            "SELECT id, name FROM companies WHERE owner_id = $1 ORDER BY name, id",
        )
        .bind(owner)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("graph companies failed: {e}")))?;
        Ok(rows
            .into_iter()
            .map(|r| GraphCompany {
                id: CompanyId(r.id),
                name: r.name,
            })
            .collect())
    }

    async fn list_tasks(&self, subject: Option<&str>) -> Result<Vec<GraphTask>, EmberTroveError> {
        // The nodes' own spelling of "visible" (`visible_among_many`, as
        // `list_nodes`), so a task is drawn exactly where its node is.
        let sql = format!(
            "SELECT t.id, t.node_id, t.title, t.status::text AS status
             FROM node_tasks t JOIN nodes n ON n.id = t.node_id
             WHERE t.deleted_at IS NULL
               AND t.status::text = ANY($2::text[])
               AND {visible}
             ORDER BY t.node_id, t.sort_order, t.id",
            visible = super::visible_among_many("n", 1),
        );
        let rows = sqlx::query_as::<_, TaskRow>(AssertSqlSafe(sql))
            .bind(subject)
            .bind(super::task::still_to_do())
            .fetch_all(&self.pool)
            .await
            .map_err(|e| EmberTroveError::Internal(format!("graph tasks failed: {e}")))?;
        rows.into_iter()
            .map(|r| {
                Ok(GraphTask {
                    id: TaskId(r.id),
                    node_id: NodeId(r.node_id),
                    title: r.title,
                    status: super::parse_wire(&r.status, "task_status", TaskStatus::parse)?,
                })
            })
            .collect()
    }

    async fn list_links(
        &self,
        owner: &str,
        subject: Option<&str>,
    ) -> Result<Vec<GraphLink>, EmberTroveError> {
        // SECURITY: the person is the owner's own (a column compared with
        // the caller's sub), and the node one `subject` can view.
        let members_sql = format!(
            "SELECT m.person_id AS from_id, m.node_id AS to_id, m.role AS label
             FROM node_people m
             JOIN people p ON p.id = m.person_id AND p.owner_id = $1
             JOIN nodes n ON n.id = m.node_id
             WHERE {visible}
             ORDER BY m.person_id, m.node_id",
            visible = super::visible_among_many("n", 2),
        );
        let members = sqlx::query_as::<_, LinkRow>(AssertSqlSafe(members_sql))
            .bind(owner)
            .bind(subject)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| EmberTroveError::Internal(format!("graph members failed: {e}")))?;
        // Both ends of a link are its owner's (migration 060's keys).
        let works = sqlx::query_as::<_, LinkRow>(
            "SELECT person_id AS from_id, company_id AS to_id, title AS label
             FROM person_companies WHERE owner_id = $1
             ORDER BY person_id, company_id",
        )
        .bind(owner)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("graph company links failed: {e}")))?;
        let link = |kind| {
            move |r: LinkRow| GraphLink {
                kind,
                from: r.from_id,
                to: r.to_id,
                label: r.label,
            }
        };
        Ok(members
            .into_iter()
            .map(link(LinkKind::Member))
            .chain(works.into_iter().map(link(LinkKind::WorksAt)))
            .collect())
    }

    async fn list_vertex_positions(
        &self,
        owner: &str,
    ) -> Result<Vec<VertexPosition>, EmberTroveError> {
        Ok(vertex_positions_on(&self.pool, Some(owner))
            .await?
            .into_iter()
            .map(|(_, p)| p)
            .collect())
    }

    async fn save_vertex_positions(
        &self,
        owner: &str,
        subject: Option<&str>,
        positions: &[VertexPosition],
    ) -> Result<(), EmberTroveError> {
        for kind in [VertexKind::Person, VertexKind::Company, VertexKind::Task] {
            // In id order: a merge locks its two people in id order too
            // (`repo::person_merge`), and the keys here take a key share
            // on each person.
            let mut these: Vec<&VertexPosition> = positions
                .iter()
                .filter(|p| p.kind == kind && p.x.is_finite() && p.y.is_finite())
                .collect();
            if these.is_empty() {
                continue;
            }
            these.sort_by_key(|p| p.id);
            these.dedup_by_key(|p| p.id);
            let ids: Vec<Uuid> = these.iter().map(|p| p.id).collect();
            let xs: Vec<f64> = these.iter().map(|p| p.x).collect();
            let ys: Vec<f64> = these.iter().map(|p| p.y).collect();
            let column = vertex_column(kind);
            // SECURITY: the join keeps only what the caller may place.
            let (join, scope) = match kind {
                VertexKind::Person => (
                    "JOIN people v ON v.id = u.id AND v.owner_id = $4".to_owned(),
                    "TRUE".to_owned(),
                ),
                VertexKind::Company => (
                    "JOIN companies v ON v.id = u.id AND v.owner_id = $4".to_owned(),
                    "TRUE".to_owned(),
                ),
                VertexKind::Task => (
                    "JOIN node_tasks v ON v.id = u.id AND v.deleted_at IS NULL \
                     JOIN nodes n ON n.id = v.node_id"
                        .to_owned(),
                    super::visible_to("n", 5),
                ),
            };
            let sql = format!(
                "INSERT INTO graph_vertex_positions (owner_id, {column}, x, y)
                 SELECT $4, u.id, u.x, u.y
                 FROM UNNEST($1::uuid[], $2::double precision[], $3::double precision[])
                      AS u(id, x, y)
                 {join}
                 WHERE {scope}
                 ORDER BY u.id
                 ON CONFLICT (owner_id, {column}) WHERE {column} IS NOT NULL
                 DO UPDATE SET x = EXCLUDED.x, y = EXCLUDED.y, updated_at = now()"
            );
            // A vertex deleted between the join and the key's check fails
            // the statement (23503). Asked again, the join leaves it out.
            for attempt in 0..2 {
                let result = sqlx::query(AssertSqlSafe(sql.as_str()))
                    .bind(&ids[..])
                    .bind(&xs[..])
                    .bind(&ys[..])
                    .bind(owner)
                    .bind(subject)
                    .execute(&self.pool)
                    .await;
                match result {
                    Ok(_) => break,
                    Err(sqlx::Error::Database(db))
                        if attempt == 0 && db.code().as_deref() == Some("23503") => {}
                    // Never the driver's detail: a failed key quotes a row.
                    Err(_) => {
                        return Err(EmberTroveError::Internal(format!(
                            "save {} positions failed",
                            kind.as_str()
                        )));
                    }
                }
            }
        }
        Ok(())
    }
}
