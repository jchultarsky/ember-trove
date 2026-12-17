//! Events (S11a, #379; ONTOLOGY §10, §11).
//!
//! SECURITY: two rules of sight on one table, decided by `node_id`.
//! - **On a node** an event follows the node's rights: read by whoever
//!   can view the node, written by its editors. `owner_id` (who made it)
//!   grants nothing there.
//! - **On no node** it is its `owner_id`'s alone, with no admin bypass.
//!
//! How the two are kept:
//! - [`EventRepo::get`] applies no rights: its caller (a route) decides,
//!   and must, before anything of the event is answered.
//! - The lists are bound to a **person** (`subject: &str`, never an
//!   `Option`). [`EventRepo::list`], a person's own calendar, is not
//!   widened for an admin. [`EventRepo::list_for_node`] is called after
//!   the route's `require_viewer`, and reads that node only.
//! - **A write carries what its rights check saw** ([`Seen`]): the node
//!   the event was on, and for an event on no node its owner. The
//!   statement that writes matches both, so an event moved to another
//!   node between the check and the write is not written (it reads as
//!   changed: 412, or as missing for a delete).
//! - A failed statement is reported with sqlx's `Display` only, and no
//!   title or text is ever formatted into an error.
//!
//! No lock order of its own: a write touches one row here and holds a
//! key share on its node (the foreign key).
//!
//! **The People an event names** (`event_people`) are a third rule, and
//! the tightest: a row belongs to the account whose person it is, and is
//! only ever read or written for that account. Every statement on it
//! binds `owner_id` to a person (`&str`, never an `Option`), so a reader
//! of a shared event is answered their own people and nobody else's, an
//! admin included. The names ride on the event's own answer
//! ([`ListedEvent::people`]) for the caller, as mention names ride on a
//! text's. Naming a person holds a key share on that person's row and
//! then inserts: a merge of two people holds the people first and these
//! rows after (`repo/person_merge.rs`), so the two never wait on each
//! other in a ring.

use async_trait::async_trait;
use common::when::{Date, TimeOfDay, Timestamp};
use common::{
    EmberTroveError,
    event::{
        Event, EventInput, EventList, EventPerson, EventPersonRecord, LIST_LIMIT, ListedEvent,
        MAX_PEOPLE_PER_EVENT, TOO_MANY_PEOPLE,
    },
    id::{EventId, NodeId, PersonId},
    node::NodeType,
    plan::NextMilestone,
};
use sqlx::{AssertSqlSafe, PgConnection, PgPool};
use uuid::Uuid;

use super::{editable_by, node::sqlstate, owned_or_granted, parse_wire};

const FOREIGN_KEY_VIOLATION: &str = "23503";

pub(crate) const EVENT_NOT_FOUND: &str = "event not found";
pub(crate) const EVENT_CHANGED: &str =
    "this event was changed since it was read: reload it and try again";

/// An event with what a route needs of its node to decide rights and
/// moves. No rights were applied to read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredEvent {
    pub event: Event,
    /// The account its node belongs to (`nodes.owner_id`), when it has a
    /// node.
    pub node_owner: Option<String>,
    pub node_title: Option<String>,
    pub node_kind: Option<NodeType>,
}

/// What the route's rights check saw of the event it is about to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen<'a> {
    /// The node the event was on.
    pub node: Option<NodeId>,
    /// For an event on no node: the caller, who is its owner. `None` for
    /// an event on a node, whose rights the route has checked.
    pub private_to: Option<&'a str>,
}

/// A node as an event's destination needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeFacts {
    pub owner: String,
    pub kind: NodeType,
    pub title: String,
}

/// Whether a label makes its event a milestone: the SQL twin of
/// `common::plan::is_milestone` (the word, whatever its ASCII case and
/// the spaces round it). The C collation changes ASCII letters only, so
/// no installation's locale gives another answer (a Turkish one lowers
/// `I` to a dotless i). A NULL label is not one.
/// `the_sql_for_a_milestone_is_the_shared_rule` holds the two together.
pub(crate) fn is_milestone_sql(column: &str) -> String {
    format!(
        "COALESCE(lower(btrim({column}) COLLATE \"C\") = '{word}', false)",
        word = common::plan::MILESTONE
    )
}

#[async_trait]
pub trait EventRepo: Send + Sync {
    /// One event, whoever it belongs to. **No rights applied.**
    async fn get(&self, id: EventId) -> Result<StoredEvent, EmberTroveError>;
    /// The owner and kind of a node. NotFound when there is none.
    async fn node_facts(&self, node: NodeId) -> Result<NodeFacts, EmberTroveError>;
    /// A person's calendar between two days (both included): their own
    /// events on no node, and the events on nodes they own or were
    /// given. Never another account's private events, and not widened
    /// for an admin.
    async fn list(&self, subject: &str, from: Date, to: Date)
    -> Result<EventList, EmberTroveError>;
    /// A node's events, for a reader the route has let view the node.
    /// The newest [`LIST_LIMIT`] by day when there are more. `edits_all`
    /// is an admin: every event of the node is theirs to change.
    async fn list_for_node(
        &self,
        node: NodeId,
        subject: &str,
        edits_all: bool,
    ) -> Result<EventList, EmberTroveError>;
    /// The events `subject` named their person `person` on, that
    /// `subject` can still see: the calendar's rule (their own on no
    /// node, those on nodes they own or were given; no admin branch).
    /// The newest [`LIST_LIMIT`] by day when there are more, in calendar
    /// order. Only `subject`'s own `event_people` rows count, so another
    /// account naming the same id finds nothing here.
    ///
    /// SECURITY: the route checks first that the person is `subject`'s.
    async fn list_for_person(
        &self,
        subject: &str,
        person: PersonId,
    ) -> Result<EventList, EmberTroveError>;
    /// Each node's next milestone (S12b): its earliest event labelled
    /// `milestone` on `from` or later, a day with no time before a time.
    /// A node with none is left out.
    ///
    /// SECURITY: **no rights applied.** An event on a node follows the
    /// node, so the caller must already be allowed to view every node in
    /// `nodes` (`dashboard_entries` and its two callers). An event on no
    /// node is never answered.
    async fn next_milestones(
        &self,
        nodes: &[NodeId],
        from: Date,
    ) -> Result<Vec<(NodeId, NextMilestone)>, EmberTroveError>;
    /// Store a new event, made by `owner`. The route has checked the
    /// node. NotFound when the node went meanwhile.
    async fn create(&self, owner: &str, input: &EventInput) -> Result<Event, EmberTroveError>;
    /// Replace an event's fields, its node included, if it is still at
    /// `expected` and as the rights check saw it. `PreconditionFailed`
    /// when it changed, NotFound when it is gone.
    async fn update(
        &self,
        id: EventId,
        seen: Seen<'_>,
        input: &EventInput,
        expected: Timestamp,
    ) -> Result<Event, EmberTroveError>;
    /// Delete an event if it is still as the rights check saw it.
    /// NotFound otherwise.
    async fn delete(&self, id: EventId, seen: Seen<'_>) -> Result<(), EmberTroveError>;
    /// Everything, for a full (admin) backup.
    async fn list_all(&self) -> Result<Vec<Event>, EmberTroveError>;
    /// `owner`'s own People on an event, by name. The route has let them
    /// see the event. Never another account's.
    async fn people_of(
        &self,
        event: EventId,
        owner: &str,
    ) -> Result<Vec<EventPerson>, EmberTroveError>;
    /// Name one of `owner`'s People on an event; naming one twice
    /// changes nothing. NotFound("person not found") unless the person
    /// is `owner`'s, in the same words for a missing one;
    /// NotFound(event) when the event went meanwhile; `Validation` when
    /// the owner already names [`MAX_PEOPLE_PER_EVENT`] there. Answers
    /// the owner's people on it afterwards.
    async fn add_person(
        &self,
        event: EventId,
        person: PersonId,
        owner: &str,
    ) -> Result<Vec<EventPerson>, EmberTroveError>;
    /// Take one of `owner`'s People off an event. NotFound("person not
    /// found") when `owner` names no such person there.
    async fn remove_person(
        &self,
        event: EventId,
        person: PersonId,
        owner: &str,
    ) -> Result<Vec<EventPerson>, EmberTroveError>;

    /// `(debriefed, no_debrief_needed)` of one event for `subject`, as
    /// the lists read them (`review_cols`). The route reaches it first.
    async fn review_of(
        &self,
        event: EventId,
        subject: &str,
    ) -> Result<(bool, bool), EmberTroveError>;

    /// Mark (`on`) or unmark an event "No debrief needed" for `subject`
    /// alone (#460, D4). Idempotent. The route reaches the event first.
    async fn set_no_debrief_needed(
        &self,
        event: EventId,
        subject: &str,
        on: bool,
    ) -> Result<(), EmberTroveError>;
}

pub(crate) const PERSON_NOT_FOUND: &str = "person not found";

/// SQL: the bound person's own People on the event aliased `e`, as a
/// JSON list of [`EventPerson`], by name. `$owner` is always a person.
/// SQL: what the weekly review needs of a listed event aliased `e`
/// (#460): whether a live note debriefs it, and whether the reader at
/// `${reader}` marked it "No debrief needed". Every list reads it.
fn review_cols(reader: u8) -> String {
    format!(
        "EXISTS (SELECT 1 FROM node_notes dn \
                 WHERE dn.debrief_of = e.id AND dn.deleted_at IS NULL) AS debriefed, \
         EXISTS (SELECT 1 FROM review_marks rm \
                 WHERE rm.event_id = e.id AND rm.subject_id = ${reader}::text) \
           AS no_debrief_needed"
    )
}

fn people_json(owner: u8) -> String {
    format!(
        "COALESCE((SELECT json_agg(json_build_object(              'person_id', p.id, 'display_name', p.display_name)              ORDER BY p.display_name, p.id)            FROM event_people ep JOIN people p ON p.id = ep.person_id            WHERE ep.event_id = e.id AND ep.owner_id = ${owner}::text), '[]'::json)"
    )
}

/// `owner`'s People on one event, on the caller's connection.
async fn people_on(
    conn: &mut PgConnection,
    event: EventId,
    owner: &str,
) -> Result<Vec<EventPerson>, EmberTroveError> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT p.id, p.display_name FROM event_people ep          JOIN people p ON p.id = ep.person_id          WHERE ep.event_id = $1 AND ep.owner_id = $2          ORDER BY p.display_name, p.id",
    )
    .bind(event.0)
    .bind(owner)
    .fetch_all(conn)
    .await
    .map_err(internal("read an event's people"))?;
    Ok(rows
        .into_iter()
        .map(|(id, display_name)| EventPerson {
            person_id: PersonId(id),
            display_name,
        })
        .collect())
}

/// Every row of `event_people`, all owners. A free function so the
/// backup can run it on its one snapshot transaction.
pub(crate) async fn list_all_people_on(
    conn: &mut PgConnection,
) -> Result<Vec<EventPersonRecord>, EmberTroveError> {
    let rows: Vec<(Uuid, Uuid, String, Timestamp)> = sqlx::query_as(
        "SELECT event_id, person_id, owner_id, created_at FROM event_people          ORDER BY created_at, event_id, person_id",
    )
    .fetch_all(conn)
    .await
    .map_err(internal("list all events' people"))?;
    Ok(rows
        .into_iter()
        .map(
            |(event_id, person_id, owner_id, created_at)| EventPersonRecord {
                event_id: EventId(event_id),
                person_id: PersonId(person_id),
                owner_id,
                created_at,
            },
        )
        .collect())
}

/// Put back a row of an archive. The restore has kept only what
/// `common::event::restorable_people` lets through, and the foreign key
/// refuses a person of another account besides.
pub(crate) async fn insert_restored_person_on(
    conn: &mut PgConnection,
    row: &EventPersonRecord,
) -> Result<(), EmberTroveError> {
    sqlx::query(
        "INSERT INTO event_people (event_id, person_id, owner_id, created_at)          VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
    )
    .bind(row.event_id.0)
    .bind(row.person_id.0)
    .bind(&row.owner_id)
    .bind(row.created_at)
    .execute(conn)
    .await
    .map_err(internal("restore an event's person"))?;
    Ok(())
}

pub struct PgEventRepo {
    pool: PgPool,
}

impl PgEventRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn internal(what: &'static str) -> impl Fn(sqlx::Error) -> EmberTroveError {
    move |e| EmberTroveError::Internal(format!("{what} failed: {e}"))
}

fn missing() -> EmberTroveError {
    EmberTroveError::NotFound(EVENT_NOT_FOUND.to_string())
}

/// A node that went between the route's check and the write.
fn node_gone(what: &'static str) -> impl Fn(sqlx::Error) -> EmberTroveError {
    move |e| {
        if sqlstate(&e) == Some(FOREIGN_KEY_VIOLATION) {
            EmberTroveError::NotFound("node not found".to_string())
        } else {
            internal(what)(e)
        }
    }
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    owner_id: String,
    node_id: Option<Uuid>,
    title: String,
    on_day: Date,
    at_time: Option<TimeOfDay>,
    label: Option<String>,
    body: Option<String>,
    created_at: Timestamp,
    updated_at: Timestamp,
}

impl From<Row> for Event {
    fn from(r: Row) -> Self {
        Event {
            id: EventId(r.id),
            owner_id: r.owner_id,
            node_id: r.node_id.map(NodeId),
            title: r.title,
            on_day: r.on_day,
            at_time: r.at_time,
            label: r.label,
            body: r.body,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

/// The columns of an [`Event`], from the table aliased `a`. Every
/// statement that fills a `Row` names them through this.
fn cols(a: &str) -> String {
    [
        "id",
        "owner_id",
        "node_id",
        "title",
        "on_day",
        "at_time",
        "label",
        "body",
        "created_at",
        "updated_at",
    ]
    .map(|c| format!("{a}.{c}"))
    .join(", ")
}

#[derive(sqlx::FromRow)]
struct ListedRow {
    #[sqlx(flatten)]
    event: Row,
    node_title: Option<String>,
    node_kind: Option<String>,
    may_edit: bool,
    people: sqlx::types::Json<Vec<EventPerson>>,
    debriefed: bool,
    no_debrief_needed: bool,
}

impl From<ListedRow> for ListedEvent {
    fn from(r: ListedRow) -> Self {
        ListedEvent {
            event: r.event.into(),
            node_title: r.node_title,
            node_kind: r.node_kind.as_deref().and_then(NodeType::parse_compat),
            may_edit: r.may_edit,
            people: r.people.0,
            debriefed: r.debriefed,
            no_debrief_needed: r.no_debrief_needed,
        }
    }
}

/// Cut a read of `LIST_LIMIT + 1` rows to the limit, saying whether
/// there were more.
fn cut(mut rows: Vec<ListedRow>) -> (Vec<ListedRow>, bool) {
    let more = rows.len() > LIST_LIMIT;
    rows.truncate(LIST_LIMIT);
    (rows, more)
}

/// Every event, all owners. A free function so the backup can run it on
/// its one snapshot transaction (`backup::read_snapshot`).
pub(crate) async fn list_all_on(conn: &mut PgConnection) -> Result<Vec<Event>, EmberTroveError> {
    let rows: Vec<Row> = sqlx::query_as(AssertSqlSafe(format!(
        "SELECT {} FROM events e ORDER BY e.created_at, e.id",
        cols("e")
    )))
    .fetch_all(conn)
    .await
    .map_err(internal("list all events"))?;
    Ok(rows.into_iter().map(Event::from).collect())
}

/// Insert a new event made by `owner`, on the caller's connection: the
/// capture conversion makes one in its own transaction.
pub(crate) async fn insert_event(
    conn: &mut PgConnection,
    owner: &str,
    input: &EventInput,
) -> Result<Event, EmberTroveError> {
    let row: Row = sqlx::query_as(AssertSqlSafe(format!(
        "INSERT INTO events AS e (owner_id, node_id, title, on_day, at_time, label, body) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING {}",
        cols("e")
    )))
    .bind(owner)
    .bind(input.node_id.map(|n| n.0))
    .bind(&input.title)
    .bind(input.on_day)
    .bind(input.at_time)
    .bind(&input.label)
    .bind(&input.body)
    .fetch_one(conn)
    .await
    .map_err(node_gone("create event"))?;
    Ok(row.into())
}

/// Put back an event of an archive, as it was: its id, its author and
/// its dates. The restore has already kept only what
/// `common::event::restorable` lets through.
pub(crate) async fn insert_restored_on(
    conn: &mut PgConnection,
    event: &Event,
) -> Result<(), EmberTroveError> {
    // The trigger would stamp `updated_at` on an update only; an insert
    // keeps what it is given.
    sqlx::query(
        "INSERT INTO events \
         (id, owner_id, node_id, title, on_day, at_time, label, body, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(event.id.0)
    .bind(&event.owner_id)
    .bind(event.node_id.map(|n| n.0))
    .bind(&event.title)
    .bind(event.on_day)
    .bind(event.at_time)
    .bind(&event.label)
    .bind(&event.body)
    .bind(event.created_at)
    .bind(event.updated_at)
    .execute(conn)
    .await
    .map_err(internal("restore an event"))?;
    Ok(())
}

/// SQL: the row aliased `e` is still as the rights check saw it. `$node`
/// is the node it was on (NULL for none) and `$owner` the caller for an
/// event on no node (NULL for one on a node).
fn still_as_seen(node: u8, owner: u8) -> String {
    format!(
        "e.node_id IS NOT DISTINCT FROM ${node}::uuid \
         AND (${owner}::text IS NULL OR (e.node_id IS NULL AND e.owner_id = ${owner}::text))"
    )
}

#[async_trait]
impl EventRepo for PgEventRepo {
    async fn get(&self, id: EventId) -> Result<StoredEvent, EmberTroveError> {
        #[derive(sqlx::FromRow)]
        struct Stored {
            #[sqlx(flatten)]
            event: Row,
            node_owner: Option<String>,
            node_title: Option<String>,
            node_kind: Option<String>,
        }
        let row: Option<Stored> = sqlx::query_as(AssertSqlSafe(format!(
            "SELECT {}, n.owner_id AS node_owner, n.title AS node_title, \
                    n.node_type::text AS node_kind \
             FROM events e LEFT JOIN nodes n ON n.id = e.node_id WHERE e.id = $1",
            cols("e")
        )))
        .bind(id.0)
        .fetch_optional(&self.pool)
        .await
        .map_err(internal("read event"))?;
        let row = row.ok_or_else(missing)?;
        Ok(StoredEvent {
            event: row.event.into(),
            node_owner: row.node_owner,
            node_title: row.node_title,
            node_kind: row.node_kind.as_deref().and_then(NodeType::parse_compat),
        })
    }

    async fn node_facts(&self, node: NodeId) -> Result<NodeFacts, EmberTroveError> {
        let row: Option<(String, String, String)> =
            sqlx::query_as("SELECT owner_id, node_type::text, title FROM nodes WHERE id = $1")
                .bind(node.0)
                .fetch_optional(&self.pool)
                .await
                .map_err(internal("read an event's node"))?;
        let (owner, kind, title) =
            row.ok_or_else(|| EmberTroveError::NotFound("node not found".to_string()))?;
        Ok(NodeFacts {
            owner,
            kind: parse_wire(&kind, "node type", NodeType::parse)?,
            title,
        })
    }

    async fn list(
        &self,
        subject: &str,
        from: Date,
        to: Date,
    ) -> Result<EventList, EmberTroveError> {
        // SECURITY: the subject is a person. A private event is matched
        // by its owner; one on a node by `owned_or_granted`, which has
        // no admin branch.
        let rows: Vec<ListedRow> = sqlx::query_as(AssertSqlSafe(format!(
            "SELECT {cols}, n.title AS node_title, n.node_type::text AS node_kind, \
                    (e.node_id IS NULL OR {edits}) AS may_edit, \
                    {people} AS people, {review} \
             FROM events e LEFT JOIN nodes n ON n.id = e.node_id \
             WHERE e.on_day BETWEEN $2 AND $3 \
               AND ((e.node_id IS NULL AND e.owner_id = $1::text) \
                 OR (e.node_id IS NOT NULL AND {sees})) \
             ORDER BY e.on_day, e.at_time NULLS FIRST, e.id \
             LIMIT {limit}",
            cols = cols("e"),
            edits = editable_by("e.node_id", 1),
            people = people_json(1),
            review = review_cols(1),
            sees = owned_or_granted("n", "$1::text"),
            limit = LIST_LIMIT + 1,
        )))
        .bind(subject)
        .bind(from)
        .bind(to)
        .fetch_all(&self.pool)
        .await
        .map_err(internal("list events"))?;
        let (rows, more) = cut(rows);
        Ok(EventList {
            events: rows.into_iter().map(ListedEvent::from).collect(),
            more,
            // An event on no node is anyone's to make for themself.
            may_add: true,
        })
    }

    async fn list_for_node(
        &self,
        node: NodeId,
        subject: &str,
        edits_all: bool,
    ) -> Result<EventList, EmberTroveError> {
        // Newest first for the cut, so a long History loses its oldest
        // days; then in calendar order, as every list is.
        let rows: Vec<ListedRow> = sqlx::query_as(AssertSqlSafe(format!(
            "SELECT {cols}, n.title AS node_title, n.node_type::text AS node_kind, \
                    ($3 OR {edits}) AS may_edit, \
                    {people} AS people, {review} \
             FROM events e JOIN nodes n ON n.id = e.node_id \
             WHERE e.node_id = $2 \
             ORDER BY e.on_day DESC, e.at_time DESC NULLS LAST, e.id DESC \
             LIMIT {limit}",
            cols = cols("e"),
            edits = editable_by("e.node_id", 1),
            people = people_json(1),
            review = review_cols(1),
            limit = LIST_LIMIT + 1,
        )))
        .bind(subject)
        .bind(node.0)
        .bind(edits_all)
        .fetch_all(&self.pool)
        .await
        .map_err(internal("list a node's events"))?;
        let (mut rows, more) = cut(rows);
        rows.reverse();
        // Whether this reader may add one here: the write rule of
        // `POST /events` read for them (an editor, on a Project or an
        // Area), so the page offers it only where the call would pass.
        let adds: Option<(String, bool)> = sqlx::query_as(AssertSqlSafe(format!(
            "SELECT n.node_type::text, ($3 OR {edits}) FROM nodes n WHERE n.id = $2",
            edits = editable_by("n.id", 1),
        )))
        .bind(subject)
        .bind(node.0)
        .bind(edits_all)
        .fetch_optional(&self.pool)
        .await
        .map_err(internal("list a node's events"))?;
        let may_add = match adds {
            Some((kind, edits)) => {
                edits
                    && common::event::kind_holds_events(&parse_wire(
                        &kind,
                        "node type",
                        NodeType::parse,
                    )?)
            }
            None => false,
        };
        Ok(EventList {
            events: rows.into_iter().map(ListedEvent::from).collect(),
            more,
            may_add,
        })
    }

    async fn list_for_person(
        &self,
        subject: &str,
        person: PersonId,
    ) -> Result<EventList, EmberTroveError> {
        // The calendar's rule of sight (`list`), and a row of the
        // subject's own naming this person. Newest first for the cut,
        // then in calendar order.
        let rows: Vec<ListedRow> = sqlx::query_as(AssertSqlSafe(format!(
            "SELECT {cols}, n.title AS node_title, n.node_type::text AS node_kind, \
                    (e.node_id IS NULL OR {edits}) AS may_edit, \
                    {people} AS people, {review} \
             FROM events e LEFT JOIN nodes n ON n.id = e.node_id \
             WHERE EXISTS (SELECT 1 FROM event_people ep \
                           WHERE ep.event_id = e.id AND ep.person_id = $2 \
                             AND ep.owner_id = $1::text) \
               AND ((e.node_id IS NULL AND e.owner_id = $1::text) \
                 OR (e.node_id IS NOT NULL AND {sees})) \
             ORDER BY e.on_day DESC, e.at_time DESC NULLS LAST, e.id DESC \
             LIMIT {limit}",
            cols = cols("e"),
            edits = editable_by("e.node_id", 1),
            people = people_json(1),
            review = review_cols(1),
            sees = owned_or_granted("n", "$1::text"),
            limit = LIST_LIMIT + 1,
        )))
        .bind(subject)
        .bind(person.0)
        .fetch_all(&self.pool)
        .await
        .map_err(internal("list a person's events"))?;
        let (mut rows, more) = cut(rows);
        rows.reverse();
        Ok(EventList {
            events: rows.into_iter().map(ListedEvent::from).collect(),
            more,
            // Events are made on the Events page or a node's, not here.
            may_add: false,
        })
    }

    async fn next_milestones(
        &self,
        nodes: &[NodeId],
        from: Date,
    ) -> Result<Vec<(NodeId, NextMilestone)>, EmberTroveError> {
        if nodes.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<Uuid> = nodes.iter().map(|n| n.0).collect();
        let rows: Vec<(Uuid, String, Date, Option<TimeOfDay>)> =
            sqlx::query_as(AssertSqlSafe(format!(
                "SELECT DISTINCT ON (e.node_id) e.node_id, e.title, e.on_day, e.at_time \
             FROM events e \
             WHERE e.node_id = ANY($1) AND e.on_day >= $2 AND {milestone} \
             ORDER BY e.node_id, e.on_day, e.at_time NULLS FIRST, e.created_at, e.id",
                milestone = is_milestone_sql("e.label"),
            )))
            .bind(&ids)
            .bind(from)
            .fetch_all(&self.pool)
            .await
            .map_err(internal("read the next milestones"))?;
        Ok(rows
            .into_iter()
            .map(|(node, title, on_day, at_time)| {
                (
                    NodeId(node),
                    NextMilestone {
                        title,
                        on_day,
                        at_time,
                    },
                )
            })
            .collect())
    }

    async fn create(&self, owner: &str, input: &EventInput) -> Result<Event, EmberTroveError> {
        let mut conn = self
            .pool
            .acquire()
            .await
            .map_err(internal("create event"))?;
        insert_event(&mut conn, owner, input).await
    }

    async fn update(
        &self,
        id: EventId,
        seen: Seen<'_>,
        input: &EventInput,
        expected: Timestamp,
    ) -> Result<Event, EmberTroveError> {
        let mut tx = self.pool.begin().await.map_err(internal("update event"))?;
        // The node first, then the event: the order the account purge
        // takes them in (its nodes, then its events). Left to the
        // foreign key, a move would hold the event and then wait for a
        // node the purge holds, while the purge waits for the event.
        if let Some(node) = input.node_id {
            let there: Option<i32> =
                sqlx::query_scalar("SELECT 1 FROM nodes WHERE id = $1 FOR KEY SHARE")
                    .bind(node.0)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(internal("update event"))?;
            if there.is_none() {
                return Err(EmberTroveError::NotFound("node not found".to_string()));
            }
        }
        let row: Option<Row> = sqlx::query_as(AssertSqlSafe(format!(
            "UPDATE events AS e SET node_id = $2, title = $3, on_day = $4, at_time = $5, \
                    label = $6, body = $7 \
             WHERE e.id = $1 AND e.updated_at = $8 AND {seen} \
             RETURNING {cols}",
            seen = still_as_seen(9, 10),
            cols = cols("e"),
        )))
        .bind(id.0)
        .bind(input.node_id.map(|n| n.0))
        .bind(&input.title)
        .bind(input.on_day)
        .bind(input.at_time)
        .bind(&input.label)
        .bind(&input.body)
        .bind(expected)
        .bind(seen.node.map(|n| n.0))
        .bind(seen.private_to)
        .fetch_optional(&mut *tx)
        .await
        .map_err(node_gone("update event"))?;
        let Some(row) = row else {
            // Changed or gone? Asked only of an event the caller could
            // reach as the check saw it: for a private one, their own.
            let there: Option<i32> = sqlx::query_scalar(
                "SELECT 1 FROM events e WHERE e.id = $1 \
                 AND ($2::text IS NULL OR e.owner_id = $2::text)",
            )
            .bind(id.0)
            .bind(seen.private_to)
            .fetch_optional(&mut *tx)
            .await
            .map_err(internal("update event"))?;
            return Err(match there {
                Some(_) => EmberTroveError::PreconditionFailed(EVENT_CHANGED.to_string()),
                None => missing(),
            });
        };
        tx.commit().await.map_err(internal("update event"))?;
        Ok(row.into())
    }

    async fn delete(&self, id: EventId, seen: Seen<'_>) -> Result<(), EmberTroveError> {
        let done = sqlx::query(AssertSqlSafe(format!(
            "DELETE FROM events e WHERE e.id = $1 AND {}",
            still_as_seen(2, 3)
        )))
        .bind(id.0)
        .bind(seen.node.map(|n| n.0))
        .bind(seen.private_to)
        .execute(&self.pool)
        .await
        .map_err(internal("delete event"))?;
        if done.rows_affected() == 0 {
            return Err(missing());
        }
        Ok(())
    }

    async fn list_all(&self) -> Result<Vec<Event>, EmberTroveError> {
        let mut conn = self.pool.acquire().await.map_err(internal("list events"))?;
        list_all_on(&mut conn).await
    }

    async fn people_of(
        &self,
        event: EventId,
        owner: &str,
    ) -> Result<Vec<EventPerson>, EmberTroveError> {
        let mut conn = self
            .pool
            .acquire()
            .await
            .map_err(internal("read an event's people"))?;
        people_on(&mut conn, event, owner).await
    }

    async fn add_person(
        &self,
        event: EventId,
        person: PersonId,
        owner: &str,
    ) -> Result<Vec<EventPerson>, EmberTroveError> {
        let what = "name a person on an event";
        let mut tx = self.pool.begin().await.map_err(internal(what))?;
        // SECURITY: the person by id AND owner. Another account's is
        // never read, locked or waited on: it is a missing person. The
        // key share is what the insert's foreign key would take; taken
        // here, a merge of this person ends first and the person is then
        // gone or still theirs.
        let theirs: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM people WHERE id = $1 AND owner_id = $2 FOR KEY SHARE",
        )
        .bind(person.0)
        .bind(owner)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal(what))?;
        if theirs.is_none() {
            return Err(EmberTroveError::NotFound(PERSON_NOT_FOUND.to_string()));
        }
        // The owner's own rows on this event, and whether this one is
        // among them: a repeat is not a refusal, even when full.
        let (named, already): (i64, bool) = sqlx::query_as(
            "SELECT count(*), COALESCE(bool_or(person_id = $3), false)              FROM event_people WHERE event_id = $1 AND owner_id = $2",
        )
        .bind(event.0)
        .bind(owner)
        .bind(person.0)
        .fetch_one(&mut *tx)
        .await
        .map_err(internal(what))?;
        if !already {
            if usize::try_from(named).unwrap_or(usize::MAX) >= MAX_PEOPLE_PER_EVENT {
                return Err(EmberTroveError::Validation(TOO_MANY_PEOPLE.to_string()));
            }
            sqlx::query(
                "INSERT INTO event_people (event_id, person_id, owner_id)                  VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
            )
            .bind(event.0)
            .bind(person.0)
            .bind(owner)
            .execute(&mut *tx)
            .await
            .map_err(|e| {
                // The event went between the route's check and now.
                if sqlstate(&e) == Some(FOREIGN_KEY_VIOLATION) {
                    missing()
                } else {
                    internal(what)(e)
                }
            })?;
        }
        let people = people_on(&mut tx, event, owner).await?;
        tx.commit().await.map_err(internal(what))?;
        Ok(people)
    }

    async fn review_of(
        &self,
        event: EventId,
        subject: &str,
    ) -> Result<(bool, bool), EmberTroveError> {
        sqlx::query_as(AssertSqlSafe(format!(
            "SELECT {} FROM events e WHERE e.id = $2",
            review_cols(1)
        )))
        .bind(subject)
        .bind(event.0)
        .fetch_optional(&self.pool)
        .await
        .map_err(internal("read an event's review"))?
        .ok_or_else(missing)
    }

    async fn set_no_debrief_needed(
        &self,
        event: EventId,
        subject: &str,
        on: bool,
    ) -> Result<(), EmberTroveError> {
        let q = if on {
            // An event deleted meanwhile fails the key: the same 404 as
            // the route's.
            "INSERT INTO review_marks (subject_id, event_id) VALUES ($1, $2) \
             ON CONFLICT DO NOTHING"
        } else {
            "DELETE FROM review_marks WHERE subject_id = $1 AND event_id = $2"
        };
        sqlx::query(q)
            .bind(subject)
            .bind(event.0)
            .execute(&self.pool)
            .await
            .map_err(|e| match e {
                sqlx::Error::Database(d) if d.is_foreign_key_violation() => {
                    EmberTroveError::NotFound("event not found".to_string())
                }
                e => internal("mark an event")(e),
            })?;
        Ok(())
    }

    async fn remove_person(
        &self,
        event: EventId,
        person: PersonId,
        owner: &str,
    ) -> Result<Vec<EventPerson>, EmberTroveError> {
        let what = "take a person off an event";
        let mut conn = self.pool.acquire().await.map_err(internal(what))?;
        let done = sqlx::query(
            "DELETE FROM event_people WHERE event_id = $1 AND person_id = $2 AND owner_id = $3",
        )
        .bind(event.0)
        .bind(person.0)
        .bind(owner)
        .execute(&mut *conn)
        .await
        .map_err(internal(what))?;
        if done.rows_affected() == 0 {
            return Err(EmberTroveError::NotFound(PERSON_NOT_FOUND.to_string()));
        }
        people_on(&mut conn, event, owner).await
    }
}
