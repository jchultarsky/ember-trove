use async_trait::async_trait;
use common::when::Timestamp;
use common::{
    EmberTroveError,
    activity::ActivityAction,
    id::{NodeId, NoteId},
    note::{
        CreateNoteRequest, FeedNote, Note, NoteSort, NoteTrash, ReaderNote, TRASH_SHOWN,
        TrashedNote, UpdateNoteRequest, ViaToken,
    },
};
use sqlx::{AssertSqlSafe, PgPool};

use super::activity::{ActivityActor, record_in};
use uuid::Uuid;

/// Parsed filter for the notes feed (route maps `NoteFeedParams` → this).
#[derive(Debug, Clone, Default)]
pub struct NoteFeedFilter {
    /// Only notes attached to this node.
    pub node_id: Option<NodeId>,
    /// Inclusive lower bound on the note's date (`Note::at`).
    pub from: Option<Timestamp>,
    /// Exclusive upper bound on the note's date (caller passes start-of-next-day).
    pub to: Option<Timestamp>,
    /// Case-insensitive substring filter on the body.
    pub q: Option<String>,
    pub sort: NoteSort,
    /// Max rows to return (server-clamped).
    pub limit: i64,
    /// Row offset for pagination.
    pub offset: i64,
}

use super::escape_like;

/// Who is acting on a note: the caller's subject, and whether they are an
/// admin (who needs no grant on the node).
#[derive(Debug, Clone, Copy)]
pub struct NoteActor<'a> {
    pub subject: &'a str,
    pub admin: bool,
}

/// SQL: the subject at `$subject` holds one of `roles` on the node of the
/// note in `notes` (the table's name or its alias in the query).
fn grant_on_note_node(notes: &str, subject: u8, roles: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM permissions np WHERE np.node_id = {notes}.node_id \
         AND np.subject_id = ${subject}::text AND np.role::text IN ({roles}))"
    )
}

/// SQL predicate: the subject at `$subject` wrote this note **and may still
/// write on its node** (an editor's or owner's grant, or `$admin`).
///
/// SECURITY (owner decision, 2026-11-10): writing a note takes editor
/// rights on its node, and so does changing it later. A note used to be
/// its author's for good, so someone whose share was revoked could still
/// rewrite or delete what they had left on the node. Revoking a share now
/// ends that. `notes`, `subject` and `admin` come from the code; the
/// values are always bound.
///
/// The same text decides the write and tells a reader whether to offer it
/// (`may_edit` on [`ReaderNote`]): the two can't disagree.
fn author_may_write(notes: &str, subject: u8, admin: u8) -> String {
    format!(
        "({notes}.owner_id = ${subject}::text AND (${admin}::bool OR {grant}))",
        grant = grant_on_note_node(notes, subject, "'owner', 'editor'"),
    )
}

/// SQL predicate: who may delete or restore a note. Its author while they
/// may write on the node ([`author_may_write`]), and the node's owners (or
/// an admin): a note left by someone who has lost access stays with the
/// node, and its owner must be able to remove it. Deleting the node always
/// removed its notes, so this gives an owner nothing new.
fn may_remove(notes: &str, subject: u8, admin: u8) -> String {
    format!(
        "({author} OR ${admin}::bool OR {owner})",
        author = author_may_write(notes, subject, admin),
        owner = grant_on_note_node(notes, subject, "'owner'"),
    )
}

/// The columns of a [`NoteRow`], from the table or from `alias`. Every
/// statement that fills one names them through this (the `node_cols`
/// lesson: `FromRow` finds a missing column only when that route runs).
fn note_cols(alias: &str) -> String {
    let a = if alias.is_empty() {
        String::new()
    } else {
        format!("{alias}.")
    };
    format!(
        "{a}id, {a}node_id, {a}owner_id, {a}body, {a}color, \
         {a}created_at, {a}updated_at, {a}edited_at, {a}dated_at, \
         {a}via_token_id IS NOT NULL AS via_token, {a}via_token_name"
    )
}

/// A note's place in the chronology in SQL: `common::note::Note::at`. A
/// query that orders notes or cuts them by date uses it, never
/// `created_at`. The index `idx_node_notes_owner_place` (migration 083) is
/// on this expression, so its words must stay the same.
fn place(alias: &str) -> String {
    let a = if alias.is_empty() {
        String::new()
    } else {
        format!("{alias}.")
    };
    format!("COALESCE({a}dated_at, {a}created_at)")
}

/// The two flags of a [`ReaderNote`], as SELECT columns: the write rules,
/// read for the subject at `$subject` (their real subject, never the NULL
/// an admin's list scope uses) and `$admin`.
fn reader_flags(notes: &str, subject: u8, admin: u8) -> String {
    format!(
        "{edit} AS may_edit, {remove} AS may_remove",
        edit = author_may_write(notes, subject, admin),
        remove = may_remove(notes, subject, admin),
    )
}

// ── Trait ──────────────────────────────────────────────────────────────────────

#[async_trait]
pub trait NoteRepo: Send + Sync {
    /// Create a new note on `node_id` (every note has a node, §9.2).
    async fn create(
        &self,
        node_id: NodeId,
        owner_id: &str,
        req: CreateNoteRequest,
    ) -> Result<Note, EmberTroveError>;

    /// [`NoteRepo::create`], marked as added with the token `via` (#412,
    /// stage 2). `None` is an ordinary create. The default ignores `via`:
    /// only the Postgres repo records it.
    async fn create_via(
        &self,
        node_id: NodeId,
        owner_id: &str,
        req: CreateNoteRequest,
        via: Option<&ViaToken>,
    ) -> Result<Note, EmberTroveError> {
        let _ = via;
        self.create(node_id, owner_id, req).await
    }

    /// Update the body and colour of an existing note. Only its author may,
    /// and only while they can still write on its node. Anyone else gets
    /// `NotFound`, the same as for a note that doesn't exist.
    ///
    /// `created_at`, when the note was written, is never written again
    /// (§9.2). Its author may give it another date (`dated_at`), which moves
    /// its place in the chronology and is not an edit of its words; a
    /// request that says nothing of it leaves it. `edited_at` is stamped
    /// when the words change and only then: a colour, a date, or the same
    /// text saved again, leaves it.
    async fn update(
        &self,
        note_id: NoteId,
        actor: NoteActor<'_>,
        req: UpdateNoteRequest,
    ) -> Result<Note, EmberTroveError>;

    /// A token's correction of a note (#520, `notes:edit`): its words and
    /// its date, of a note typed in the app or not, by its
    /// author while they can still write on its node ([`NoteRepo::update`]'s
    /// rule), at the version `expected` (the `updated_at` that was read).
    /// The colour stays; the mark becomes `via`. Its date moves as in
    /// [`NoteRepo::update`]: `None` leaves it, `Some(None)` clears it.
    ///
    /// A note the actor may not correct this way (hidden, not theirs,
    /// in the trash, missing) is `NotFound`, in the same
    /// words. Only for one they may is a changed version told apart:
    /// `PreconditionFailed`.
    async fn correct(
        &self,
        note_id: NoteId,
        actor: NoteActor<'_>,
        body: &str,
        dated_at: Option<Option<Timestamp>>,
        expected: Timestamp,
        via: &ViaToken,
    ) -> Result<Note, EmberTroveError>;

    /// Soft-delete a note (tombstone; restorable): its author while they
    /// can still write on its node, or an owner of the node.
    ///
    /// The node's History says so, by `log`: when, who, and the note's
    /// date, never its words (owner decision, 2026-12-23). The line is
    /// written in the delete's own transaction: a delete that can't write
    /// it is not made.
    async fn delete(
        &self,
        note_id: NoteId,
        actor: NoteActor<'_>,
        log: &ActivityActor,
    ) -> Result<(), EmberTroveError>;

    /// [`NoteRepo::delete`], by the same rule, at the version `expected`
    /// (the `updated_at` that was read): a token's delete (`notes:delete`).
    ///
    /// `PreconditionFailed` when the note changed since, told only to
    /// someone who may delete it; for anyone else it is `NotFound`, in the
    /// same words as a missing note.
    async fn delete_at(
        &self,
        note_id: NoteId,
        actor: NoteActor<'_>,
        expected: Timestamp,
        log: &ActivityActor,
    ) -> Result<(), EmberTroveError>;

    /// Un-delete a tombstoned note. The same rule as [`NoteRepo::delete`],
    /// and the same line in History.
    async fn restore(
        &self,
        note_id: NoteId,
        actor: NoteActor<'_>,
        log: &ActivityActor,
    ) -> Result<Note, EmberTroveError>;

    /// The notes `reader` wrote that are in the trash and that they could
    /// restore, the last deleted first.
    async fn trash(&self, reader: NoteActor<'_>) -> Result<NoteTrash, EmberTroveError>;

    /// Hard-delete tombstones older than `cutoff`. Returns rows purged.
    async fn purge_deleted_before(&self, cutoff: Timestamp) -> Result<u64, EmberTroveError>;

    /// All notes for a node, newest first, each with what `reader` may do
    /// to it. The caller has checked that `reader` may view the node.
    async fn list_for_node(
        &self,
        node_id: NodeId,
        reader: NoteActor<'_>,
    ) -> Result<Vec<ReaderNote>, EmberTroveError>;

    /// Central feed: notes with node titles, filtered + sorted per `filter`.
    /// `owner_id: Some(sub)` scopes to one user's notes on the nodes they
    /// can still see; `None` returns all (admin). `reader` is the caller
    /// themself, for each note's flags: never the scope, which is `None`
    /// for an admin.
    async fn feed(
        &self,
        owner_id: Option<&str>,
        reader: NoteActor<'_>,
        filter: &NoteFeedFilter,
    ) -> Result<Vec<FeedNote>, EmberTroveError>;

    /// All notes across all owners — used for full backup.
    async fn list_all(&self) -> Result<Vec<Note>, EmberTroveError>;
}

// ── PgNoteRepo ─────────────────────────────────────────────────────────────────

pub struct PgNoteRepo {
    pool: PgPool,
}

impl PgNoteRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Soft delete: tombstone the row so it can be restored. The one
    /// statement behind a session's delete (`expected` is `None`) and a
    /// token's, so the two can't differ in whose notes they reach.
    /// Whether a row was written.
    async fn tombstone(
        &self,
        note_id: NoteId,
        actor: NoteActor<'_>,
        expected: Option<Timestamp>,
        log: &ActivityActor,
    ) -> Result<bool, EmberTroveError> {
        let db_err = |e: sqlx::Error| EmberTroveError::Internal(format!("delete note failed: {e}"));
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        hold_node_of(&mut tx, note_id, actor)
            .await
            .map_err(db_err)?;
        let row = sqlx::query_as::<_, NoteRow>(AssertSqlSafe(format!(
            "UPDATE node_notes SET deleted_at = now()
             WHERE id = $1 AND deleted_at IS NULL AND {may}
               AND ($4::timestamptz IS NULL OR updated_at = $4)
             RETURNING {cols}",
            may = may_remove("node_notes", 2, 3),
            cols = note_cols(""),
        )))
        .bind(note_id.0)
        .bind(actor.subject)
        .bind(actor.admin)
        .bind(expected)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(row) = row else {
            return Ok(false);
        };
        record_trash(&mut tx, &row.into_note(), ActivityAction::NoteDeleted, log).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }
}

/// Hold the note's node before the note itself. The History line's foreign
/// key takes this lock anyway, but after the note's row; deleting the node
/// takes the node and then its notes, and the two would meet head on.
/// Only for a note the actor may remove: nobody else's is waited on.
async fn hold_node_of(
    conn: &mut sqlx::PgConnection,
    note_id: NoteId,
    actor: NoteActor<'_>,
) -> Result<(), sqlx::Error> {
    sqlx::query(AssertSqlSafe(format!(
        "SELECT 1 FROM nodes nd JOIN node_notes n ON n.node_id = nd.id
         WHERE n.id = $1 AND {may} FOR KEY SHARE OF nd",
        may = may_remove("n", 2, 3),
    )))
    .bind(note_id.0)
    .bind(actor.subject)
    .bind(actor.admin)
    .execute(conn)
    .await?;
    Ok(())
}

/// The History line of a note's trip into the trash or out of it. It names
/// the note by its id and its date; its text stays in `node_notes`.
async fn record_trash(
    conn: &mut sqlx::PgConnection,
    note: &Note,
    action: ActivityAction,
    log: &ActivityActor,
) -> Result<(), EmberTroveError> {
    record_in(
        conn,
        note.node_id,
        &log.subject_id,
        action,
        log.metadata_with(serde_json::json!({
            "note_id": note.id,
            "note_at": note.at().rfc3339(),
        })),
    )
    .await
}

#[derive(sqlx::FromRow)]
struct NoteRow {
    id: Uuid,
    node_id: Uuid,
    owner_id: String,
    body: String,
    color: String,
    created_at: Timestamp,
    updated_at: Timestamp,
    edited_at: Option<Timestamp>,
    dated_at: Option<Timestamp>,
    via_token: bool,
    via_token_name: Option<String>,
}

impl NoteRow {
    fn into_note(self) -> Note {
        Note {
            id: NoteId(self.id),
            node_id: NodeId(self.node_id),
            owner_id: self.owner_id,
            body: self.body,
            color: self.color,
            created_at: self.created_at,
            updated_at: self.updated_at,
            edited_at: self.edited_at,
            dated_at: self.dated_at,
            via_token: self.via_token,
            via_token_name: self.via_token_name,
        }
    }
}

/// A note with its reader's flags ([`reader_flags`]).
#[derive(sqlx::FromRow)]
struct ReaderRow {
    #[sqlx(flatten)]
    note: NoteRow,
    may_edit: bool,
    may_remove: bool,
}

impl ReaderRow {
    fn into_reader_note(self) -> ReaderNote {
        ReaderNote {
            note: self.note.into_note(),
            may_edit: self.may_edit,
            may_remove: self.may_remove,
            // Filled by the route, for its reader (`MentionRepo`).
            mentions: Vec::new(),
        }
    }
}

/// A note in the trash, with its node's title.
#[derive(sqlx::FromRow)]
struct TrashRow {
    #[sqlx(flatten)]
    note: NoteRow,
    node_title: String,
    deleted_at: Timestamp,
}

/// Feed row = a reader's note plus its parent node's title.
#[derive(sqlx::FromRow)]
struct FeedRow {
    #[sqlx(flatten)]
    note: ReaderRow,
    node_title: Option<String>,
}

impl FeedRow {
    fn into_feed_note(self) -> FeedNote {
        FeedNote {
            note: self.note.into_reader_note(),
            node_title: self.node_title,
        }
    }
}

/// Insert a note on a node (`NoteRepo::create`), on a connection, so
/// capture conversion (#234) can do it inside its transaction.
///
/// The note's mentions are recorded here, by the same connection (S9):
/// one of the four statements that write text. Call it inside a
/// transaction. A note's only writer is its author, so only the
/// author's own people are recorded.
pub(crate) async fn insert_note(
    conn: &mut sqlx::PgConnection,
    node_id: NodeId,
    owner_id: &str,
    req: &CreateNoteRequest,
    via: Option<&ViaToken>,
) -> Result<Note, EmberTroveError> {
    let mentioned = common::mention::mentioned_ids(&req.body);
    let row = sqlx::query_as::<_, NoteRow>(AssertSqlSafe(format!(
        r#"
        INSERT INTO node_notes (node_id, owner_id, body, color, via_token_id, via_token_name, dated_at)
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        RETURNING {cols}
        "#,
        cols = note_cols(""),
    )))
    .bind(node_id.0)
    .bind(owner_id)
    .bind(&req.body)
    .bind(&req.color)
    .bind(via.map(|v| v.id))
    .bind(via.map(|v| v.name.as_str()))
    .bind(req.dated_at)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| EmberTroveError::Internal(format!("create note failed: {e}")))?;

    let note = row.into_note();
    super::mention::sync_note_on(conn, note.id, &mentioned, owner_id).await?;
    Ok(note)
}

/// Every live note, all owners. A free function so the backup can run it on its one
/// snapshot transaction (`backup::read_snapshot`).
pub(crate) async fn list_all_on<'e, E: sqlx::PgExecutor<'e>>(
    ex: E,
) -> Result<Vec<Note>, EmberTroveError> {
    let rows = sqlx::query_as::<_, NoteRow>(AssertSqlSafe(format!(
        r#"
        SELECT {cols}
        FROM node_notes
        WHERE deleted_at IS NULL
        ORDER BY created_at ASC
        "#,
        cols = note_cols(""),
    )))
    .fetch_all(ex)
    .await
    .map_err(|e| EmberTroveError::Internal(format!("list_all notes failed: {e}")))?;

    Ok(rows.into_iter().map(NoteRow::into_note).collect())
}

#[async_trait]
impl NoteRepo for PgNoteRepo {
    async fn create(
        &self,
        node_id: NodeId,
        owner_id: &str,
        req: CreateNoteRequest,
    ) -> Result<Note, EmberTroveError> {
        self.create_via(node_id, owner_id, req, None).await
    }

    async fn create_via(
        &self,
        node_id: NodeId,
        owner_id: &str,
        req: CreateNoteRequest,
        via: Option<&ViaToken>,
    ) -> Result<Note, EmberTroveError> {
        let db_err = |e: sqlx::Error| EmberTroveError::Internal(format!("create note failed: {e}"));
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let note = insert_note(&mut tx, node_id, owner_id, &req, via).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(note)
    }

    async fn update(
        &self,
        note_id: NoteId,
        actor: NoteActor<'_>,
        req: UpdateNoteRequest,
    ) -> Result<Note, EmberTroveError> {
        let db_err = |e: sqlx::Error| EmberTroveError::Internal(format!("update note failed: {e}"));
        // Read before the transaction opens (a note is at most 10,000
        // characters, but the rule is the same as for a body).
        let mentioned = common::mention::mentioned_ids(&req.body);
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let row = sqlx::query_as::<_, NoteRow>(AssertSqlSafe(format!(
            r#"
            UPDATE node_notes
            SET body = $1, color = $2,
                -- §9.2: "edited" means its words changed. `body` on the
                -- right is the row as it was. `clock_timestamp()`, not
                -- `now()`: the moment of this write, as History's is.
                edited_at = CASE WHEN body IS DISTINCT FROM $1
                                 THEN clock_timestamp() ELSE edited_at END,
                -- Its date, only when the request says something of it:
                -- NULL then is "back to when it was written".
                dated_at = CASE WHEN $6::bool THEN $7::timestamptz ELSE dated_at END
            WHERE id = $3 AND deleted_at IS NULL AND {may}
            RETURNING {cols}
            "#,
            may = author_may_write("node_notes", 4, 5),
            cols = note_cols(""),
        )))
        .bind(&req.body)
        .bind(&req.color)
        .bind(note_id.0)
        .bind(actor.subject)
        .bind(actor.admin)
        .bind(req.dated_at.is_some())
        .bind(req.dated_at.flatten())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        .ok_or_else(|| EmberTroveError::NotFound("note not found".to_string()))?;

        // S9: the note's mentions, in this transaction. One of the four
        // statements that write text. Only the author gets this far
        // (`author_may_write`), and the rows are for the author's own
        // people.
        let note = row.into_note();
        super::mention::sync_note_on(&mut tx, note.id, &mentioned, &note.owner_id).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(note)
    }

    async fn correct(
        &self,
        note_id: NoteId,
        actor: NoteActor<'_>,
        body: &str,
        dated_at: Option<Option<Timestamp>>,
        expected: Timestamp,
        via: &ViaToken,
    ) -> Result<Note, EmberTroveError> {
        let db_err =
            |e: sqlx::Error| EmberTroveError::Internal(format!("correct note failed: {e}"));
        let not_found = || EmberTroveError::NotFound("note not found".to_string());
        // The scan stays out of the transaction, as for `update`.
        let mentioned = common::mention::mentioned_ids(body);
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        // SECURITY (#520): the rights and the version are both in the statement that writes. `color` is not
        // written. The mark's two columns are set together.
        let row = sqlx::query_as::<_, NoteRow>(AssertSqlSafe(format!(
            r#"
            UPDATE node_notes
            SET body = $1,
                edited_at = CASE WHEN body IS DISTINCT FROM $1
                                 THEN clock_timestamp() ELSE edited_at END,
                dated_at = CASE WHEN $8::bool THEN $9::timestamptz ELSE dated_at END,
                via_token_id = $5, via_token_name = $6
            WHERE id = $2 AND deleted_at IS NULL AND {may}
              AND updated_at = $7
            RETURNING {cols}
            "#,
            may = author_may_write("node_notes", 3, 4),
            cols = note_cols(""),
        )))
        .bind(body)
        .bind(note_id.0)
        .bind(actor.subject)
        .bind(actor.admin)
        .bind(via.id)
        .bind(via.name.as_str())
        .bind(expected)
        .bind(dated_at.is_some())
        .bind(dated_at.flatten())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;

        let Some(row) = row else {
            // Told apart only for a note this actor could have corrected:
            // the same rights, without
            // the version. Anything else is the missing note.
            let theirs: bool = sqlx::query_scalar(AssertSqlSafe(format!(
                "SELECT EXISTS (SELECT 1 FROM node_notes
                  WHERE id = $1 AND deleted_at IS NULL AND {may})",
                may = author_may_write("node_notes", 2, 3),
            )))
            .bind(note_id.0)
            .bind(actor.subject)
            .bind(actor.admin)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
            return Err(if theirs {
                EmberTroveError::PreconditionFailed(common::api_token::NOTE_CHANGED.to_string())
            } else {
                not_found()
            });
        };

        // S9: a statement that writes a note's text syncs its mentions on
        // the same connection. Only the author gets this far.
        let note = row.into_note();
        super::mention::sync_note_on(&mut tx, note.id, &mentioned, &note.owner_id).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(note)
    }

    async fn delete(
        &self,
        note_id: NoteId,
        actor: NoteActor<'_>,
        log: &ActivityActor,
    ) -> Result<(), EmberTroveError> {
        if self.tombstone(note_id, actor, None, log).await? {
            Ok(())
        } else {
            Err(EmberTroveError::NotFound("note not found".to_string()))
        }
    }

    async fn delete_at(
        &self,
        note_id: NoteId,
        actor: NoteActor<'_>,
        expected: Timestamp,
        log: &ActivityActor,
    ) -> Result<(), EmberTroveError> {
        if self.tombstone(note_id, actor, Some(expected), log).await? {
            return Ok(());
        }
        // Told apart only for a note this actor could have deleted.
        let theirs: bool = sqlx::query_scalar(AssertSqlSafe(format!(
            "SELECT EXISTS (SELECT 1 FROM node_notes
              WHERE id = $1 AND deleted_at IS NULL AND {may})",
            may = may_remove("node_notes", 2, 3),
        )))
        .bind(note_id.0)
        .bind(actor.subject)
        .bind(actor.admin)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("delete note failed: {e}")))?;
        Err(if theirs {
            EmberTroveError::PreconditionFailed(common::api_token::NOTE_CHANGED.to_string())
        } else {
            EmberTroveError::NotFound("note not found".to_string())
        })
    }

    async fn restore(
        &self,
        note_id: NoteId,
        actor: NoteActor<'_>,
        log: &ActivityActor,
    ) -> Result<Note, EmberTroveError> {
        let db_err =
            |e: sqlx::Error| EmberTroveError::Internal(format!("restore note failed: {e}"));
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        hold_node_of(&mut tx, note_id, actor)
            .await
            .map_err(db_err)?;
        let note = sqlx::query_as::<_, NoteRow>(AssertSqlSafe(format!(
            r#"
            UPDATE node_notes SET deleted_at = NULL
            WHERE id = $1 AND deleted_at IS NOT NULL AND {may}
            RETURNING {cols}
            "#,
            may = may_remove("node_notes", 2, 3),
            cols = note_cols(""),
        )))
        .bind(note_id.0)
        .bind(actor.subject)
        .bind(actor.admin)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        .ok_or_else(|| EmberTroveError::NotFound("deleted note not found".to_string()))?
        .into_note();
        record_trash(&mut tx, &note, ActivityAction::NoteRestored, log).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(note)
    }

    async fn trash(&self, reader: NoteActor<'_>) -> Result<NoteTrash, EmberTroveError> {
        // SECURITY: the reader's own notes, an admin's included, and only
        // those a restore would bring back: `author_may_write` is the
        // author's half of `may_remove`, so a note on a node whose share
        // ended is not read here either.
        let mut rows = sqlx::query_as::<_, TrashRow>(AssertSqlSafe(format!(
            r#"
            SELECT {cols}, nd.title AS node_title, n.deleted_at
            FROM node_notes n
            JOIN nodes nd ON nd.id = n.node_id
            WHERE n.deleted_at IS NOT NULL AND {may}
            ORDER BY n.deleted_at DESC, n.id DESC
            LIMIT $3
            "#,
            cols = note_cols("n"),
            may = author_may_write("n", 1, 2),
        )))
        .bind(reader.subject)
        .bind(reader.admin)
        .bind(i64::try_from(TRASH_SHOWN + 1).unwrap_or(i64::MAX))
        .fetch_all(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("list the note trash failed: {e}")))?;
        let more = rows.len() > TRASH_SHOWN;
        rows.truncate(TRASH_SHOWN);
        Ok(NoteTrash {
            notes: rows
                .into_iter()
                .map(|r| TrashedNote {
                    note: r.note.into_note(),
                    node_title: r.node_title,
                    deleted_at: r.deleted_at,
                })
                .collect(),
            more,
        })
    }

    async fn purge_deleted_before(&self, cutoff: Timestamp) -> Result<u64, EmberTroveError> {
        let result =
            sqlx::query("DELETE FROM node_notes WHERE deleted_at IS NOT NULL AND deleted_at < $1")
                .bind(cutoff)
                .execute(&self.pool)
                .await
                .map_err(|e| EmberTroveError::Internal(format!("purge notes failed: {e}")))?;
        Ok(result.rows_affected())
    }

    async fn list_for_node(
        &self,
        node_id: NodeId,
        reader: NoteActor<'_>,
    ) -> Result<Vec<ReaderNote>, EmberTroveError> {
        let rows = sqlx::query_as::<_, ReaderRow>(AssertSqlSafe(format!(
            r#"
            SELECT {cols}, {flags}
            FROM node_notes
            WHERE node_id = $1
              AND deleted_at IS NULL
            ORDER BY {place} DESC, id DESC
            "#,
            place = place(""),
            cols = note_cols(""),
            flags = reader_flags("node_notes", 2, 3),
        )))
        .bind(node_id.0)
        .bind(reader.subject)
        .bind(reader.admin)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| EmberTroveError::Internal(format!("list notes failed: {e}")))?;

        Ok(rows.into_iter().map(ReaderRow::into_reader_note).collect())
    }

    async fn list_all(&self) -> Result<Vec<Note>, EmberTroveError> {
        list_all_on(&self.pool).await
    }

    async fn feed(
        &self,
        owner_id: Option<&str>,
        reader: NoteActor<'_>,
        filter: &NoteFeedFilter,
    ) -> Result<Vec<FeedNote>, EmberTroveError> {
        // ORDER BY can't be a bind param; the column/direction come from a
        // closed enum (no injection). Filters use the guarded `$n IS NULL OR`
        // pattern so absent filters are no-ops. Each order ends on the id:
        // the feed is paged by offset, and two notes of one instant must
        // not swap between pages.
        let place = place("n");
        let order_by = match filter.sort {
            NoteSort::Newest => format!("{place} DESC, n.id DESC"),
            NoteSort::Oldest => format!("{place} ASC, n.id ASC"),
            // "Recently edited": when its words last changed, or when it
            // was written. Not `updated_at`, which a trip through the
            // trash moves too.
            NoteSort::Updated => "COALESCE(n.edited_at, n.created_at) DESC, n.id DESC".to_string(),
        };
        let sql = format!(
            r#"
            SELECT
                {cols}, {flags},
                nd.title AS node_title
            FROM node_notes n
            JOIN nodes nd ON nd.id = n.node_id AND {visible}
            WHERE n.deleted_at IS NULL
              AND ($1::text IS NULL OR n.owner_id = $1)
              AND ($2::uuid IS NULL OR n.node_id = $2)
              AND ($3::timestamptz IS NULL OR {place} >= $3)
              AND ($4::timestamptz IS NULL OR {place} < $4)
              AND ($5::text IS NULL OR n.body ILIKE ('%' || $5 || '%') ESCAPE '\')
            ORDER BY {order_by}
            LIMIT $6 OFFSET $7
            "#,
            // SECURITY (owner decision, 2026-11-10): a note on a node the
            // caller can no longer see (a revoked share) is not in their
            // feed. #230 hid only the node's title. `$1` is NULL for admins.
            visible = super::visible_to("nd", 1),
            cols = note_cols("n"),
            // The flags read the caller's own subject ($8), not the scope
            // at $1: for an admin that is NULL, and a NULL subject wrote
            // nothing.
            flags = reader_flags("n", 8, 9),
        );

        // Escape LIKE metacharacters so a `q` of "%" / "_" matches literally
        // rather than acting as a wildcard (it bypasses the filter otherwise).
        let q_escaped = filter.q.as_deref().map(escape_like);

        let rows = sqlx::query_as::<_, FeedRow>(AssertSqlSafe(sql))
            .bind(owner_id)
            .bind(filter.node_id.map(|n| n.0))
            .bind(filter.from)
            .bind(filter.to)
            .bind(q_escaped)
            .bind(filter.limit)
            .bind(filter.offset)
            .bind(reader.subject)
            .bind(reader.admin)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| EmberTroveError::Internal(format!("feed notes failed: {e}")))?;

        Ok(rows.into_iter().map(FeedRow::into_feed_note).collect())
    }
}

/// Every debrief link (#460), all owners, for the backup's snapshot
/// (`backup::read_snapshot`). Live notes only: the archive holds no
/// note in the trash.
pub(crate) async fn list_debrief_links_on(
    conn: &mut sqlx::PgConnection,
) -> Result<Vec<common::debrief::DebriefLink>, EmberTroveError> {
    let rows: Vec<(uuid::Uuid, uuid::Uuid)> = sqlx::query_as(
        "SELECT id, debrief_of FROM node_notes \
         WHERE debrief_of IS NOT NULL AND deleted_at IS NULL ORDER BY id",
    )
    .fetch_all(conn)
    .await
    .map_err(|e| EmberTroveError::Internal(format!("list debrief links failed: {e}")))?;
    Ok(rows
        .into_iter()
        .map(|(n, e)| common::debrief::DebriefLink {
            note_id: NoteId(n),
            event_id: common::id::EventId(e),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::escape_like;

    #[test]
    fn escape_like_neutralizes_wildcards() {
        // `%` and `_` must be escaped so they match literally, not as wildcards.
        assert_eq!(escape_like("50%"), "50\\%");
        assert_eq!(escape_like("a_b"), "a\\_b");
        assert_eq!(escape_like("%"), "\\%");
    }

    #[test]
    fn escape_like_escapes_backslash_first() {
        // The backslash itself must be doubled before it can escape the others,
        // otherwise the inserted escapes could be mis-parsed.
        assert_eq!(escape_like("a\\b"), "a\\\\b");
        assert_eq!(escape_like("\\%"), "\\\\\\%");
    }

    #[test]
    fn escape_like_leaves_plain_text_untouched() {
        assert_eq!(escape_like("hello world"), "hello world");
        assert_eq!(escape_like(""), "");
    }
}
