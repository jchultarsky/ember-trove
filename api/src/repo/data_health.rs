//! The data-health report (#208): an account's data that breaks the data
//! model (`docs/ONTOLOGY.md`), computed on read.
//!
//! SECURITY (§14): every method takes the owner as `&str`, never
//! `Option<&str>`. `visible_to` treats a NULL subject as "sees everything"
//! (the admin bypass), and a report must never use it: an admin's report is
//! their own data like anyone's. An item names a node only when the owner
//! may read it, and hidden nodes are never counted.

use async_trait::async_trait;
use std::collections::HashMap;

use common::{
    EmberTroveError,
    data_health::{
        ITEM_CAP, LabelReadingRef, LinkRef, RELATED_CAP, Ref, RuleCount, RuleId, RuleReport,
        StillOpenRef, Violation,
    },
    edge::EdgeType,
    node::NodeType,
    ontology::{
        ContainmentRule, containment_violation, cyclic_components, cyclic_components_preferring,
    },
    project_state::{ProjectState, label_disagrees},
};
use sqlx::{AssertSqlSafe, FromRow, PgConnection, PgPool};
use uuid::Uuid;

use super::{editable_by, node::is_closed, parse_wire, task::still_to_do, visible_to};

#[async_trait]
pub trait DataHealthRepo: Send + Sync {
    /// `owner`'s report for every rule, in [`RuleId::ALL`] order.
    async fn report_for(&self, owner: &str) -> Result<Vec<RuleReport>, EmberTroveError>;

    /// Every rule's count across the installation, for the admin view: one
    /// evaluation over all data (not a sum of per-account reports, so a
    /// cross-owner loop or pair counts once). Counts only: no titles, ids
    /// or content ever leave this method (§14).
    async fn counts_all(&self) -> Result<Vec<RuleCount>, EmberTroveError>;
}

pub struct PgDataHealthRepo {
    pool: PgPool,
}

impl PgDataHealthRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn db(e: sqlx::Error) -> EmberTroveError {
    EmberTroveError::Internal(format!("data health query failed: {e}"))
}

/// `LIMIT` for a rule's items: the cap, as the SQL integer it binds as.
const LIMIT: i64 = ITEM_CAP as i64;

#[async_trait]
impl DataHealthRepo for PgDataHealthRepo {
    async fn report_for(&self, owner: &str) -> Result<Vec<RuleReport>, EmberTroveError> {
        // One snapshot for every rule, so the counts agree with each other.
        let mut tx = self.pool.begin().await.map_err(db)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(db)?;

        // Each edge type is fetched once (both ends visible) and feeds every
        // rule on it; which rows a rule may use is filtered in Rust.
        let contains = edges_in_view(&mut tx, owner, "contains").await?;
        let depends_on = edges_in_view(&mut tx, owner, "depends_on").await?;
        let derived_from = edges_in_view(&mut tx, owner, "derived_from").await?;
        let [contained_reference, not_allowed] = containment(&contains)?;
        let mut reports = vec![
            tasks_on_non_projects(&mut tx, owner).await?,
            memberships_on_non_projects(&mut tx, owner).await?,
            statuses_on_non_projects(&mut tx, owner).await?,
            labels_reading_as_another_state(&mut tx, owner).await?,
            open_under_closed_projects(&mut tx, owner).await?,
            contained_reference,
            not_allowed,
            depends_on_areas(&depends_on)?,
            derived_from_areas(&mut tx, owner, &derived_from).await?,
            loops(&contains, EdgeType::Contains, RuleId::ContainsCycle),
            loops(&depends_on, EdgeType::DependsOn, RuleId::DependsOnCycle),
            loops(
                &derived_from,
                EdgeType::DerivedFrom,
                RuleId::DerivedFromCycle,
            ),
            shared_emails(&mut tx, owner).await?,
        ];
        // The reader's own registry (#417, part B): their vaults decide
        // which words convert and which references are unknown.
        let vaults = super::vault::list_on(&mut tx, owner).await?;
        let registry = common::vault::Registry::new(&vaults);
        let bodies =
            bodies_with_vault_words(&mut tx, Some(owner), &vault_patterns(&registry)).await?;
        tx.commit().await.map_err(db)?;
        // The scan is CPU: done after the snapshot is let go.
        reports.extend(vault_reports(bodies, |_| registry));

        // Built in `RuleId::ALL` order.
        debug_assert!(reports.iter().zip(RuleId::ALL).all(|(r, id)| r.rule == *id));
        Ok(reports)
    }

    async fn counts_all(&self) -> Result<Vec<RuleCount>, EmberTroveError> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let counts = all_counts(&mut tx).await?;
        tx.commit().await.map_err(db)?;
        Ok(counts)
    }
}

// ── Rules on what a node kind may carry (§3.2, §7.2, §9.3) ───────────────────

#[derive(FromRow)]
struct TaskRow {
    id: Uuid,
    title: String,
    node_id: Uuid,
    node_title: String,
    node_archived: bool,
    closed: bool,
    total: i64,
}

/// The exact count from a rule's `count(*) OVER ()` column (the same on
/// every row; no rows means none).
fn count_of(total: Option<i64>) -> u64 {
    total.and_then(|n| u64::try_from(n).ok()).unwrap_or(0)
}

/// Tasks on my nodes that aren't Projects. Tasks are listed for the node's
/// owner whoever created them: they're the owner's to move.
async fn tasks_on_non_projects(
    conn: &mut PgConnection,
    owner: &str,
) -> Result<RuleReport, EmberTroveError> {
    let rows: Vec<TaskRow> = sqlx::query_as(
        r#"
        SELECT t.id, t.title, n.id AS node_id, n.title AS node_title,
               n.status = 'archived' AS node_archived,
               t.status IN ('done', 'cancelled') AS closed, count(*) OVER () AS total
        FROM node_tasks t
        JOIN nodes n ON n.id = t.node_id
        WHERE n.owner_id = $1
          AND n.node_type <> 'project'
          AND t.deleted_at IS NULL
        ORDER BY n.title, t.created_at, t.id
        LIMIT $2
        "#,
    )
    .bind(owner)
    .bind(LIMIT)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let count = count_of(rows.first().map(|r| r.total));
    let items = rows.into_iter().map(task_violation).collect();
    Ok(RuleReport::with_count(
        RuleId::TaskOnNonProject,
        count,
        items,
    ))
}

fn task_violation(r: TaskRow) -> Violation {
    Violation::new(
        Ref::task(r.id, r.title, r.node_id, r.node_archived).with_closed(r.closed),
        vec![Ref::node(r.node_id, r.node_title, r.node_archived)],
    )
}

#[derive(FromRow)]
struct SharedEmailRow {
    id: Uuid,
    display_name: String,
    other_id: Uuid,
    other_name: String,
    /// How many others this person shares with, beyond the rows fetched.
    others: i64,
    total: i64,
}

/// People of mine who list an email address that another of my people
/// lists too (S8a, §7.1). One item per person, with the others they share
/// with. The count is of people.
///
/// SECURITY: `p.owner_id = $1` on every row read, and no other filter: a
/// person is only ever named to their owner, and two accounts that hold
/// the same address never appear in each other's report. No address is
/// in the answer: the people are named, and their pages show it.
async fn shared_emails(
    conn: &mut PgConnection,
    owner: &str,
) -> Result<RuleReport, EmberTroveError> {
    let rows: Vec<SharedEmailRow> = sqlx::query_as(
        r#"
        WITH keys AS (
            SELECT DISTINCT p.id, p.display_name,
                   person_email_key(e.value ->> 'value') AS k
            FROM people p
            CROSS JOIN LATERAL jsonb_array_elements(p.emails) AS e(value)
            WHERE p.owner_id = $1
              AND person_email_key(e.value ->> 'value') <> ''
        ),
        shared AS (
            SELECT k FROM keys GROUP BY k HAVING count(*) > 1
        ),
        pairs AS (
            SELECT DISTINCT a.id, a.display_name,
                   b.id AS other_id, b.display_name AS other_name
            FROM keys a
            JOIN shared s ON s.k = a.k
            JOIN keys b ON b.k = a.k AND b.id <> a.id
        ),
        -- Cut by people and, for each, by the others shown: a cut of the
        -- pair rows would leave the last person with some of theirs
        -- missing and nothing saying so.
        ranked AS (
            SELECT pairs.*,
                   dense_rank() OVER (ORDER BY lower(display_name), id) AS person_no,
                   row_number() OVER (PARTITION BY id ORDER BY lower(other_name), other_id) AS nth,
                   count(*) OVER (PARTITION BY id) AS others
            FROM pairs
        )
        SELECT id, display_name, other_id, other_name, others,
               (SELECT count(DISTINCT id) FROM pairs) AS total
        FROM ranked
        WHERE person_no <= $2 AND nth <= $3
        ORDER BY person_no, nth
        "#,
    )
    .bind(owner)
    .bind(LIMIT)
    .bind(RELATED_CAP as i64)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let count = count_of(rows.first().map(|r| r.total));
    // Rows arrive grouped by person.
    let mut items: Vec<(Ref, Vec<Ref>, u64)> = Vec::new();
    for r in rows {
        let other = Ref::person(r.other_id, r.other_name);
        match items.last_mut() {
            Some((subject, others, _)) if subject.id == r.id => others.push(other),
            _ => items.push((
                Ref::person(r.id, r.display_name),
                vec![other],
                count_of(Some(r.others)),
            )),
        }
    }
    let items = items
        .into_iter()
        .map(|(subject, others, all)| {
            let mut item = Violation::new(subject, others);
            // The exact number left out, not only those fetched.
            item.more = all.saturating_sub(item.related.len() as u64);
            item
        })
        .collect();
    Ok(RuleReport::with_count(RuleId::SharedEmail, count, items))
}

#[derive(FromRow)]
struct MembershipRow {
    membership_id: Uuid,
    node_owned: bool,
    person_id: Uuid,
    person_name: String,
    node_id: Uuid,
    node_title: String,
    node_archived: bool,
    total: i64,
}

/// People of mine placed on a node that isn't a Project. People are only
/// ever named to their owner (§14).
async fn memberships_on_non_projects(
    conn: &mut PgConnection,
    owner: &str,
) -> Result<RuleReport, EmberTroveError> {
    let sql = format!(
        r#"
        SELECT m.id AS membership_id, n.owner_id = $1 AS node_owned,
               p.id AS person_id, p.display_name AS person_name,
               n.id AS node_id, n.title AS node_title,
               n.status = 'archived' AS node_archived, count(*) OVER () AS total
        FROM node_people m
        JOIN people p ON p.id = m.person_id
        JOIN nodes n ON n.id = m.node_id
        WHERE p.owner_id = $1
          AND n.node_type <> 'project'
          AND {visible}
        ORDER BY p.display_name, n.title, m.id
        LIMIT $2
        "#,
        visible = visible_to("n", 1),
    );
    let rows: Vec<MembershipRow> = sqlx::query_as(AssertSqlSafe(sql))
        .bind(owner)
        .bind(LIMIT)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
    let count = count_of(rows.first().map(|r| r.total));
    let items = rows
        .into_iter()
        .map(|r| {
            Violation::new(
                Ref::person(r.person_id, r.person_name),
                vec![Ref::node(r.node_id, r.node_title, r.node_archived)],
            )
            .with_membership(r.membership_id, r.node_owned)
        })
        .collect();
    Ok(RuleReport::with_count(
        RuleId::MembershipOnNonProject,
        count,
        items,
    ))
}

#[derive(FromRow)]
struct NodeRow {
    id: Uuid,
    title: String,
    archived: bool,
    total: i64,
}

/// My nodes that aren't Projects but carry a project status.
async fn statuses_on_non_projects(
    conn: &mut PgConnection,
    owner: &str,
) -> Result<RuleReport, EmberTroveError> {
    let rows: Vec<NodeRow> = sqlx::query_as(
        r#"
        SELECT id, title, status = 'archived' AS archived, count(*) OVER () AS total
        FROM nodes
        WHERE owner_id = $1
          AND node_type <> 'project'
          AND project_status IS NOT NULL
        ORDER BY title, id
        LIMIT $2
        "#,
    )
    .bind(owner)
    .bind(LIMIT)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let count = count_of(rows.first().map(|r| r.total));
    let items = rows
        .into_iter()
        .map(|r| Violation::new(Ref::node(r.id, r.title, r.archived), vec![]))
        .collect();
    Ok(RuleReport::with_count(
        RuleId::StatusOnNonProject,
        count,
        items,
    ))
}

#[derive(FromRow)]
struct LabelledProjectRow {
    id: Uuid,
    title: String,
    archived: bool,
    project_status: String,
    project_state: String,
    total: i64,
}

/// My Projects whose state nobody has declared, with a status label that
/// reads as a different state (S6a; ONTOLOGY §4.1).
///
/// The reading is `common::project_state::label_disagrees`, in Rust, on
/// the account's own distinct labels: no second spelling of the rule in
/// SQL can drift from it. Declaring any state
/// (the page's fixes, "Keep" included) stamps `project_state_at` and takes
/// the project out of this list for good.
///
/// SECURITY: `owner_id = $1` only, never a shared node. A label is free
/// text, the rule `project_status_counts` follows.
async fn labels_reading_as_another_state(
    conn: &mut PgConnection,
    owner: &str,
) -> Result<RuleReport, EmberTroveError> {
    // The distinct (label, state) pairs first, a handful however many
    // projects there are; then only the projects whose pair disagrees, a
    // page of them with the exact count (as every rule here reads).
    let groups: Vec<(String, String)> = sqlx::query_as(
        r#"
        SELECT lower(project_status COLLATE "C"), project_state
        FROM nodes
        WHERE owner_id = $1
          AND node_type = 'project'
          AND project_state_at IS NULL
          AND project_status IS NOT NULL
        GROUP BY 1, 2
        "#,
    )
    .bind(owner)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let (mut labels, mut states) = (Vec::new(), Vec::new());
    for (label, state) in groups {
        if label_disagrees(Some(&label), project_state(&state)?).is_some() {
            labels.push(label);
            states.push(state);
        }
    }
    if labels.is_empty() {
        return Ok(RuleReport::with_count(
            RuleId::LabelReadsAsAnotherState,
            0,
            Vec::new(),
        ));
    }
    let rows: Vec<LabelledProjectRow> = sqlx::query_as(
        r#"
        SELECT id, title, status = 'archived' AS archived, project_status, project_state,
               count(*) OVER () AS total
        FROM nodes
        WHERE owner_id = $1
          AND node_type = 'project'
          AND project_state_at IS NULL
          AND (lower(project_status COLLATE "C"), project_state)
              IN (SELECT * FROM unnest($2::text[], $3::text[]))
        ORDER BY title, id
        LIMIT $4
        "#,
    )
    .bind(owner)
    .bind(&labels)
    .bind(&states)
    .bind(LIMIT)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let count = count_of(rows.first().map(|r| r.total));
    let mut items = Vec::with_capacity(rows.len());
    for r in rows {
        let state = project_state(&r.project_state)?;
        // Read from the label as written, so the item shows its own words.
        let Some(reads_as) = label_disagrees(Some(&r.project_status), state) else {
            continue;
        };
        items.push(
            Violation::new(Ref::node(r.id, r.title, r.archived), vec![]).with_label_reading(
                LabelReadingRef {
                    label: r.project_status,
                    reads_as,
                    state,
                },
            ),
        );
    }
    Ok(RuleReport::with_count(
        RuleId::LabelReadsAsAnotherState,
        count,
        items,
    ))
}

fn project_state(s: &str) -> Result<ProjectState, EmberTroveError> {
    parse_wire(s, "project_state", ProjectState::parse)
}

/// The same rule across all data, for the admin view: how many projects,
/// and nothing else. Labels are grouped in SQL and read here only to be
/// classified; none is returned, stored or logged.
async fn label_reading_count(conn: &mut PgConnection) -> Result<u64, EmberTroveError> {
    let groups: Vec<(String, String, i64)> = sqlx::query_as(
        r#"
        SELECT lower(project_status COLLATE "C"), project_state, count(*)
        FROM nodes
        WHERE node_type = 'project'
          AND project_state_at IS NULL
          AND project_status IS NOT NULL
        GROUP BY 1, 2
        "#,
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut total = 0u64;
    for (label, state, n) in &groups {
        if label_disagrees(Some(label), project_state(state)?).is_some() {
            total += u64::try_from(*n).unwrap_or(0);
        }
    }
    Ok(total)
}

#[derive(FromRow)]
struct StillOpenRow {
    id: Uuid,
    title: String,
    archived: bool,
    project_state: String,
    tasks: i64,
    sub_projects: i64,
    can_close: bool,
    total: i64,
}

/// SQL for "a task on `node` that is still to do" (open or waiting, not in
/// the trash); the states bind as `$param::text[]` (`still_to_do`).
fn has_task_to_do(node: &str, param: u8) -> String {
    format!(
        "FROM node_tasks t WHERE t.node_id = {node}.id AND t.deleted_at IS NULL \
         AND t.status::text = ANY(${param}::text[])"
    )
}

/// SQL for "a Project directly under `node` that is not closed", as alias
/// `c`.
fn has_open_sub_project(node: &str) -> String {
    format!(
        "FROM edges e JOIN nodes c ON c.id = e.target_id \
         WHERE e.source_id = {node}.id AND e.edge_type = 'contains' \
           AND c.node_type = 'project' AND NOT {closed}",
        closed = is_closed("c"),
    )
}

/// My closed Projects with something still open on or directly under
/// them (S6b; ONTOLOGY §4.1): tasks still to do, or sub-Projects that are
/// not closed. Closing a project closes these, so they are left from
/// before the cascade existed, were added since, or are a sub-Project
/// moved under it (allowed, and listed here: owner decision, 2026-11-14).
///
/// One level only. A closed sub-Project with its own leftovers is its
/// owner's item; the fix (the cascade's catch-up) reaches all the way down
/// whichever item it starts from.
///
/// SECURITY: `owner_id = $1`. A sub-Project counts only when the reader
/// can view it, so the number never says a hidden node exists (§14);
/// `can_close` is the reader's own grants (`editable_by`: no admin
/// branch), the cascade's own rule. Nothing under the project is named.
async fn open_under_closed_projects(
    conn: &mut PgConnection,
    owner: &str,
) -> Result<RuleReport, EmberTroveError> {
    let rows: Vec<StillOpenRow> = sqlx::query_as(AssertSqlSafe(format!(
        r#"
        SELECT n.id, n.title, n.status = 'archived' AS archived, n.project_state,
               x.tasks, x.sub_projects,
               ({mine} AND x.tasks > 0) OR x.closable > 0 AS can_close,
               count(*) OVER () AS total
        FROM nodes n
        CROSS JOIN LATERAL (
            SELECT (SELECT count(*) {task}) AS tasks,
                   (SELECT count(*) {sub} AND {seen}) AS sub_projects,
                   (SELECT count(*) {sub} AND {seen} AND {theirs}) AS closable
        ) x
        WHERE n.owner_id = $1
          AND n.node_type = 'project'
          AND {closed}
          AND (x.tasks > 0 OR x.sub_projects > 0)
        ORDER BY n.title, n.id
        LIMIT $3
        "#,
        mine = editable_by("n.id", 1),
        task = has_task_to_do("n", 2),
        sub = has_open_sub_project("n"),
        seen = visible_to("c", 1),
        theirs = editable_by("c.id", 1),
        closed = is_closed("n"),
    )))
    .bind(owner)
    .bind(still_to_do())
    .bind(LIMIT)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let count = count_of(rows.first().map(|r| r.total));
    let mut items = Vec::with_capacity(rows.len());
    for r in rows {
        let n = |c: i64| u32::try_from(c).unwrap_or(u32::MAX);
        items.push(
            Violation::new(Ref::node(r.id, r.title, r.archived), vec![]).with_still_open(
                StillOpenRef {
                    state: project_state(&r.project_state)?,
                    tasks: n(r.tasks),
                    sub_projects: n(r.sub_projects),
                    can_close: r.can_close,
                },
            ),
        );
    }
    Ok(RuleReport::with_count(
        RuleId::OpenUnderClosedProject,
        count,
        items,
    ))
}

/// The same rule across all data, for the admin view: how many closed
/// projects, and nothing else. No reader, so every sub-Project counts.
async fn open_under_closed_count(conn: &mut PgConnection) -> Result<u64, EmberTroveError> {
    let n: i64 = sqlx::query_scalar(AssertSqlSafe(format!(
        "SELECT count(*) FROM nodes n \
         WHERE n.node_type = 'project' AND {closed} \
           AND (EXISTS (SELECT 1 {task}) OR EXISTS (SELECT 1 {sub}))",
        closed = is_closed("n"),
        task = has_task_to_do("n", 1),
        sub = has_open_sub_project("n"),
    )))
    .bind(still_to_do())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    Ok(u64::try_from(n).unwrap_or(0))
}

// ── Rules on edges (§3.3, §6) ─────────────────────────────────────────────────

/// One edge whose two ends the caller can see, with what they may know of
/// each end.
#[derive(FromRow)]
struct EdgeRow {
    edge_id: Uuid,
    source_id: Uuid,
    source_title: String,
    source_type: String,
    source_archived: bool,
    source_owned: bool,
    target_id: Uuid,
    target_title: String,
    target_type: String,
    target_archived: bool,
    target_owned: bool,
}

impl EdgeRow {
    fn source(&self) -> Ref {
        Ref::node(
            self.source_id,
            self.source_title.clone(),
            self.source_archived,
        )
    }
    fn target(&self) -> Ref {
        Ref::node(
            self.target_id,
            self.target_title.clone(),
            self.target_archived,
        )
    }
    /// The caller owns an end: the edge is theirs to report and fix.
    fn has_stake(&self) -> bool {
        self.source_owned || self.target_owned
    }
    /// The edge itself, for the item's fixes (#228).
    fn link(&self, edge_type: EdgeType) -> LinkRef {
        LinkRef {
            id: self.edge_id,
            edge_type,
            source: self.source_id,
            target: self.target_id,
            source_owned: self.source_owned,
            target_owned: self.target_owned,
        }
    }
}

/// Every edge of `edge_type` whose two ends the caller can see, ordered by
/// target then source title. The one query behind every edge rule, so
/// visibility is decided in exactly one place (§14): an edge touching a
/// node the caller can't see is never loaded, so it can't be named,
/// counted, or close a loop.
async fn edges_in_view(
    conn: &mut PgConnection,
    owner: &str,
    edge_type: &str,
) -> Result<Vec<EdgeRow>, EmberTroveError> {
    let sql = format!(
        r#"
        SELECT e.id AS edge_id,
               s.id AS source_id, s.title AS source_title,
               s.node_type::text AS source_type, s.status = 'archived' AS source_archived,
               s.owner_id = $1 AS source_owned,
               t.id AS target_id, t.title AS target_title,
               t.node_type::text AS target_type, t.status = 'archived' AS target_archived,
               t.owner_id = $1 AS target_owned
        FROM edges e
        JOIN nodes s ON s.id = e.source_id
        JOIN nodes t ON t.id = e.target_id
        WHERE e.edge_type = $2::edge_type
          AND {s_visible}
          AND {t_visible}
        ORDER BY t.title, s.title, e.id
        "#,
        s_visible = visible_to("s", 1),
        t_visible = visible_to("t", 1),
    );
    sqlx::query_as(AssertSqlSafe(sql))
        .bind(owner)
        .bind(edge_type)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)
}

fn node_type(s: &str) -> Result<NodeType, EmberTroveError> {
    parse_wire(s, "node type", NodeType::parse)
}

/// `contains` edges of mine that break the containment table, classified by
/// the same function the write gates will use
/// (`ontology::containment_violation`), so the report and the enforcement
/// can't disagree. Each bad edge lands under exactly one rule.
fn containment(contains: &[EdgeRow]) -> Result<[RuleReport; 2], EmberTroveError> {
    let mut contained_reference = Vec::new();
    let mut not_allowed = Vec::new();
    for r in contains.iter().filter(|r| r.has_stake()) {
        let parent = node_type(&r.source_type)?;
        let child = node_type(&r.target_type)?;
        let bucket = match containment_violation(&parent, &child) {
            Some(ContainmentRule::ContainedReference) => &mut contained_reference,
            Some(ContainmentRule::NotAllowed) => &mut not_allowed,
            None => continue,
        };
        bucket.push(
            Violation::new(r.target(), vec![r.source()])
                .with_links(vec![r.link(EdgeType::Contains)]),
        );
    }
    Ok([
        RuleReport::new(RuleId::ContainedReference, contained_reference),
        RuleReport::new(RuleId::ContainmentNotAllowed, not_allowed),
    ])
}

/// `depends_on` edges of mine whose target is an Area (§6.4).
fn depends_on_areas(depends_on: &[EdgeRow]) -> Result<RuleReport, EmberTroveError> {
    let mut items = Vec::new();
    for r in depends_on.iter().filter(|r| r.has_stake()) {
        if node_type(&r.target_type)? == NodeType::Area {
            items.push(
                Violation::new(r.source(), vec![r.target()])
                    .with_links(vec![r.link(EdgeType::DependsOn)]),
            );
        }
    }
    Ok(RuleReport::new(RuleId::DependsOnArea, items))
}

/// `derived_from` edges of mine whose origin is an Area (S7a; §6.5):
/// filing made by hand before a node had a home. Each item says what its
/// fixes need: the filed node's kind, and whether it has a home.
///
/// "Has a home" is said only to someone `GET …/home` would tell: an
/// editor of the node (who is told of a home they can't see, because a
/// second would be refused and the fix must not offer it), or someone
/// who can see the home itself. The item is also listed to the Area's
/// owner, who may only view the filed node: to them a home they can't
/// see reads as none (§14; owner decision on hidden homes, #228). No
/// fix is theirs to apply, so nothing is offered on a wrong premise.
async fn derived_from_areas(
    conn: &mut PgConnection,
    owner: &str,
    derived_from: &[EdgeRow],
) -> Result<RuleReport, EmberTroveError> {
    let mut filed = Vec::new();
    for r in derived_from.iter().filter(|r| r.has_stake()) {
        if node_type(&r.target_type)? == NodeType::Area {
            filed.push(r);
        }
    }
    let sources: Vec<Uuid> = filed.iter().map(|r| r.source_id).collect();
    let homed: std::collections::HashSet<Uuid> = if sources.is_empty() {
        std::collections::HashSet::new()
    } else {
        sqlx::query_scalar(AssertSqlSafe(format!(
            "SELECT DISTINCT e.target_id FROM edges e \
             JOIN nodes p ON p.id = e.source_id \
             WHERE e.edge_type = 'contains' AND e.target_id = ANY($1) \
               AND ({edits_child} OR {sees_home})",
            edits_child = editable_by("e.target_id", 2),
            sees_home = visible_to("p", 2),
        )))
        .bind(&sources)
        .bind(owner)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?
        .into_iter()
        .collect()
    };
    let mut items = Vec::new();
    for r in filed {
        items.push(
            Violation::new(r.source(), vec![r.target()])
                .with_links(vec![r.link(EdgeType::DerivedFrom)])
                .with_filed(common::data_health::FiledRef {
                    kind: node_type(&r.source_type)?,
                    has_home: homed.contains(&r.source_id),
                }),
        );
    }
    Ok(RuleReport::new(RuleId::DerivedFromArea, items))
}

// ── Loops (§6.1, §6.4, §6.5) ──────────────────────────────────────────────────

/// Groups of nodes that loop back on themselves through `edges` and include
/// a node of mine. Every visible edge is walked, so a loop through someone
/// else's shared nodes is still found. The path shown runs through my own
/// node (the smallest one in the group), so it's a loop I can break.
/// Counted per group: two loops through one shared node are one group.
/// The item carries the loop's links in order, so one can be removed.
fn loops(edges: &[EdgeRow], edge_type: EdgeType, rule: RuleId) -> RuleReport {
    let mut nodes: HashMap<Uuid, (Ref, bool)> = HashMap::new();
    let mut by_pair: HashMap<(Uuid, Uuid), &EdgeRow> = HashMap::new();
    let mut pairs = Vec::with_capacity(edges.len());
    for r in edges {
        pairs.push((r.source_id, r.target_id));
        by_pair.insert((r.source_id, r.target_id), r);
        nodes
            .entry(r.source_id)
            .or_insert_with(|| (r.source(), r.source_owned));
        nodes
            .entry(r.target_id)
            .or_insert_with(|| (r.target(), r.target_owned));
    }
    let owned = |id: &Uuid| nodes.get(id).is_some_and(|(_, owned)| *owned);
    let refs = |ids: &[Uuid]| -> Vec<Ref> {
        ids.iter()
            .filter_map(|id| nodes.get(id).map(|(r, _)| r.clone()))
            .collect()
    };
    let items = cyclic_components_preferring(&pairs, owned)
        .into_iter()
        .filter(|c| c.members.iter().any(owned))
        .filter_map(|c| {
            // The loop as a path: its first node (mine), then the rest.
            let (first, rest) = c.cycle.split_first()?;
            let subject = refs(std::slice::from_ref(first)).pop()?;
            // `[a, b, c]` is a → b → c → a: each hop, and the one back.
            let hops = c.cycle.iter().zip(c.cycle.iter().cycle().skip(1));
            let links = hops
                .filter_map(|(s, t)| by_pair.get(&(*s, *t)).map(|r| r.link(edge_type.clone())))
                .collect();
            Some(Violation::new(subject, refs(rest)).with_links(links))
        })
        .collect();
    RuleReport::new(rule, items)
}

// ── Admin counts (§14: counts only) ───────────────────────────────────────────

#[derive(FromRow)]
struct SqlCounts {
    task_on_non_project: i64,
    membership_on_non_project: i64,
    status_on_non_project: i64,
    depends_on_area: i64,
    derived_from_area: i64,
    shared_email: i64,
}

/// Every rule over all data, no subject filter. Only numbers are read
/// back: titles never enter this path.
///
/// This is the installation-wide truth that gates each rule's database
/// constraint, so it can exceed the sum of the accounts' reports: a second
/// home in a node its child's owner can't see counts here but shows in no
/// one's report. That gap is what the recorded fallback policy is for.
async fn all_counts(conn: &mut PgConnection) -> Result<Vec<RuleCount>, EmberTroveError> {
    let sql: SqlCounts = sqlx::query_as(
        r#"
        SELECT
          (SELECT count(*) FROM node_tasks t JOIN nodes n ON n.id = t.node_id
            WHERE n.node_type <> 'project' AND t.deleted_at IS NULL) AS task_on_non_project,
          (SELECT count(*) FROM node_people m JOIN nodes n ON n.id = m.node_id
            WHERE n.node_type <> 'project') AS membership_on_non_project,
          (SELECT count(*) FROM nodes
            WHERE node_type <> 'project' AND project_status IS NOT NULL) AS status_on_non_project,
          (SELECT count(*) FROM edges e JOIN nodes t ON t.id = e.target_id
            WHERE e.edge_type = 'depends_on' AND t.node_type = 'area') AS depends_on_area,
          (SELECT count(*) FROM edges e JOIN nodes t ON t.id = e.target_id
            WHERE e.edge_type = 'derived_from' AND t.node_type = 'area') AS derived_from_area,
          -- SECURITY: a pair is two people of ONE account. Counted across
          -- accounts, the number would say that two accounts know the
          -- same person.
          -- Each key is worked out once and its holders counted within
          -- the account (`PARTITION BY owner_id, k`). A join of people to
          -- people took 36 s on an account of 4,000 (review of #353).
          (SELECT count(*) FROM (
              SELECT DISTINCT owner_id, id FROM (
                  SELECT owner_id, id,
                         count(*) OVER (PARTITION BY owner_id, k) AS holders
                  FROM (
                      SELECT DISTINCT p.owner_id, p.id,
                             person_email_key(e.value ->> 'value') AS k
                      FROM people p
                      CROSS JOIN LATERAL jsonb_array_elements(p.emails) AS e(value)
                      WHERE person_email_key(e.value ->> 'value') <> ''
                  ) keys
              ) held
              WHERE holders > 1
           ) shared) AS shared_email
        "#,
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;

    // Containment per kind pair (at most 25 rows), classified by the same
    // function as the report.
    let pairs: Vec<(String, String, i64)> = sqlx::query_as(
        r#"
        SELECT s.node_type::text, t.node_type::text, count(*)
        FROM edges e
        JOIN nodes s ON s.id = e.source_id
        JOIN nodes t ON t.id = e.target_id
        WHERE e.edge_type = 'contains'
        GROUP BY 1, 2
        "#,
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let (mut contained_reference, mut not_allowed) = (0u64, 0u64);
    for (parent, child, n) in &pairs {
        let n = u64::try_from(*n).unwrap_or(0);
        match containment_violation(&node_type(parent)?, &node_type(child)?) {
            Some(ContainmentRule::ContainedReference) => contained_reference += n,
            Some(ContainmentRule::NotAllowed) => not_allowed += n,
            None => {}
        }
    }

    let n = |c: i64| u64::try_from(c).unwrap_or(0);
    let mut counts = vec![
        RuleCount {
            rule: RuleId::TaskOnNonProject,
            count: n(sql.task_on_non_project),
        },
        RuleCount {
            rule: RuleId::MembershipOnNonProject,
            count: n(sql.membership_on_non_project),
        },
        RuleCount {
            rule: RuleId::StatusOnNonProject,
            count: n(sql.status_on_non_project),
        },
        RuleCount {
            rule: RuleId::LabelReadsAsAnotherState,
            count: label_reading_count(conn).await?,
        },
        RuleCount {
            rule: RuleId::OpenUnderClosedProject,
            count: open_under_closed_count(conn).await?,
        },
        RuleCount {
            rule: RuleId::ContainedReference,
            count: contained_reference,
        },
        RuleCount {
            rule: RuleId::ContainmentNotAllowed,
            count: not_allowed,
        },
        RuleCount {
            rule: RuleId::DependsOnArea,
            count: n(sql.depends_on_area),
        },
        RuleCount {
            rule: RuleId::DerivedFromArea,
            count: n(sql.derived_from_area),
        },
        RuleCount {
            rule: RuleId::ContainsCycle,
            count: loop_count(conn, "contains").await?,
        },
        RuleCount {
            rule: RuleId::DependsOnCycle,
            count: loop_count(conn, "depends_on").await?,
        },
        RuleCount {
            rule: RuleId::DerivedFromCycle,
            count: loop_count(conn, "derived_from").await?,
        },
        RuleCount {
            rule: RuleId::SharedEmail,
            count: n(sql.shared_email),
        },
    ];
    // Counts only: no title, id or text leaves (§14).
    // Each account's bodies are read against its own registry.
    let mut vaults: std::collections::HashMap<String, Vec<common::vault::UserVault>> =
        std::collections::HashMap::new();
    for record in super::vault::list_all_on(conn).await? {
        vaults
            .entry(record.owner_id)
            .or_default()
            .push(record.vault);
    }
    let mut patterns = vault_patterns(&common::vault::Registry::PRESETS_ONLY);
    for own in vaults.values() {
        for pattern in vault_patterns(&common::vault::Registry::new(own)) {
            if !patterns.contains(&pattern) {
                patterns.push(pattern);
            }
        }
    }
    let bodies = bodies_with_vault_words(conn, None, &patterns).await?;
    counts.extend(
        vault_reports(bodies, |owner| {
            vaults
                .get(owner)
                .map_or(common::vault::Registry::PRESETS_ONLY, |own| {
                    common::vault::Registry::new(own)
                })
        })
        .into_iter()
        .map(|r| RuleCount {
            rule: r.rule,
            count: r.count,
        }),
    );
    debug_assert!(counts.iter().zip(RuleId::ALL).all(|(c, id)| c.rule == *id));
    Ok(counts)
}

/// How many looping groups `edge_type` edges form across all data.
async fn loop_count(conn: &mut PgConnection, edge_type: &str) -> Result<u64, EmberTroveError> {
    let pairs: Vec<(Uuid, Uuid)> =
        sqlx::query_as("SELECT source_id, target_id FROM edges WHERE edge_type = $1::edge_type")
            .bind(edge_type)
            .fetch_all(&mut *conn)
            .await
            .map_err(db)?;
    Ok(cyclic_components(&pairs).len() as u64)
}

// ── Vault references (#417) ──────────────────────────────────────────────────

#[derive(FromRow)]
struct BodyRow {
    id: Uuid,
    owner_id: String,
    title: String,
    archived: bool,
    body: String,
}

/// What a body must contain, as `ILIKE` patterns, to hold a vault
/// reference or a plain-text one: built from the scanner's own words
/// (`common::vault::Registry::words`, the reader's), so the query never
/// finds less than the scanner. Bound as one array, each word escaped
/// (`escape_like`: a vault's name may hold `_` or `%`): no text of
/// anyone's goes into the SQL.
fn vault_patterns(registry: &common::vault::Registry<'_>) -> Vec<String> {
    let mut patterns = vec!["%](vault:%".to_string()];
    for (word, _) in registry.words() {
        let pattern = format!("%{}%", super::escape_like(&word));
        if !patterns.contains(&pattern) {
            patterns.push(pattern);
        }
    }
    patterns
}

/// The node bodies that may hold a vault reference: the owner's own (never a
/// shared node: the fix rewrites the body), or every account's for the
/// admin's counts (`None`).
async fn bodies_with_vault_words(
    conn: &mut PgConnection,
    owner: Option<&str>,
    patterns: &[String],
) -> Result<Vec<BodyRow>, EmberTroveError> {
    let rows = match owner {
        Some(owner) => {
            sqlx::query_as(
                r#"
                SELECT id, owner_id, title, status = 'archived' AS archived, body
                FROM nodes
                WHERE owner_id = $1 AND body ILIKE ANY($2::text[])
                ORDER BY title, id
                "#,
            )
            .bind(owner)
            .bind(patterns)
            .fetch_all(&mut *conn)
            .await
        }
        None => {
            sqlx::query_as(
                r#"
                SELECT id, owner_id, title, status = 'archived' AS archived, body
                FROM nodes
                WHERE body ILIKE ANY($1::text[])
                ORDER BY id
                "#,
            )
            .bind(patterns)
            .fetch_all(&mut *conn)
            .await
        }
    };
    rows.map_err(db)
}

/// The two vault rules over `bodies`, in `RuleId::ALL` order, each body
/// read against its owner's registry (`registry_of`). The reading is
/// `common::vault`'s, in Rust: the SQL only narrows the rows.
fn vault_reports<'r>(
    bodies: Vec<BodyRow>,
    registry_of: impl Fn(&str) -> common::vault::Registry<'r>,
) -> [RuleReport; 2] {
    let mut malformed = Vec::new();
    let mut convertible = Vec::new();
    for row in bodies {
        let registry = registry_of(&row.owner_id);
        let subject = || Ref::node(row.id, row.title.clone(), row.archived);
        let why = common::vault::malformed_words(&row.body, &registry);
        if !why.is_empty() {
            malformed.push(Violation::new(subject(), vec![]).with_vault(why));
        }
        let found = common::vault::legacy_found(&row.body, &registry);
        if !found.is_empty() {
            convertible.push(Violation::new(subject(), vec![]).with_vault(found));
        }
    }
    [
        RuleReport::new(RuleId::VaultReferenceMalformed, malformed),
        RuleReport::new(RuleId::VaultReferenceConvertible, convertible),
    ]
}

#[cfg(test)]
mod vault_tests {
    use super::*;

    #[test]
    fn every_word_the_scanners_read_narrows_the_query() {
        use common::vault::{Registry, UserVault};
        let presets = vault_patterns(&Registry::PRESETS_ONLY);
        assert!(presets.contains(&"%](vault:%".to_string()));
        for provider in common::vault::PRESETS {
            for alias in provider.aliases {
                assert!(presets.contains(&format!("%{alias}%")), "{alias}");
            }
        }
        // A vault of the reader's own: its name and slug, with the
        // wildcards of `ILIKE` taken literally.
        let own = [UserVault {
            id: Uuid::nil(),
            slug: "my-vault-1".to_string(),
            name: "My_Vault 1%".to_string(),
            url: None,
            created_at: common::when::Timestamp::UNIX_EPOCH,
            updated_at: common::when::Timestamp::UNIX_EPOCH,
        }];
        let mine = vault_patterns(&Registry::new(&own));
        assert!(mine.contains(&"%my\\_vault 1\\%%".to_string()), "{mine:?}");
        assert!(mine.contains(&"%my-vault-1%".to_string()), "{mine:?}");
    }

    #[test]
    fn a_body_is_listed_under_each_rule_it_breaks() {
        let row = |owner: &str, body: &str| BodyRow {
            id: Uuid::nil(),
            owner_id: owner.to_string(),
            title: "t".to_string(),
            archived: false,
            body: body.to_string(),
        };
        let own = [common::vault::UserVault {
            id: Uuid::nil(),
            slug: "mine".to_string(),
            name: "Mine".to_string(),
            url: None,
            created_at: common::when::Timestamp::UNIX_EPOCH,
            updated_at: common::when::Timestamp::UNIX_EPOCH,
        }];
        let registry_of = |owner: &str| {
            if owner == "alice" {
                common::vault::Registry::new(&own)
            } else {
                common::vault::Registry::PRESETS_ONLY
            }
        };
        let [bad, plain] = vault_reports(
            vec![
                row("bob", "[](vault:zoho-vault) and zoho:\"Admin\""),
                row("bob", "[Admin](vault:zoho-vault)"),
                row("bob", "nothing here but Zoho: we should talk"),
                // Alice's own vault: known to her, and her words convert.
                row("alice", "[A](vault:mine) mine:\"B\""),
                // Bob has no such vault.
                row("bob", "[A](vault:mine) mine:\"B\""),
            ],
            registry_of,
        );
        assert_eq!(bad.count, 2);
        assert_eq!(bad.items[0].vault, vec!["has no secret name".to_string()]);
        assert_eq!(
            bad.items[1].vault,
            vec!["names a vault Trove doesn't know".to_string()]
        );
        assert_eq!(plain.count, 2);
        assert_eq!(plain.items[0].vault, vec!["zoho:\"Admin\"".to_string()]);
        assert_eq!(plain.items[1].vault, vec!["mine:\"B\"".to_string()]);
    }
}
