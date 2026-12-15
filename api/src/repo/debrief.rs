//! The debrief after a call (#457): one transaction for the Brief, the
//! note and the tasks, through the shared helpers (`brief::save_on`,
//! `note::insert_note`, `task::insert_task`, `task_waiting::set_on`), as
//! a capture's conversion does. A failure anywhere writes nothing.
//!
//! Lock order: the Brief's own (the node, then its row) comes first; the
//! note and the tasks then take only the node's key share through their
//! foreign keys, and a party is matched by id and caller in its insert.

use async_trait::async_trait;
use common::brief::ProjectBrief;
use common::debrief::Plan;
use common::error::EmberTroveError;
use common::id::NodeId;
use common::note::{Note, ViaToken};
use common::task::Task;
use sqlx::PgPool;

use super::activity::ActivityActor;

/// What a debrief made.
#[derive(Debug, Clone, Default)]
pub struct Recorded {
    pub brief: Option<ProjectBrief>,
    pub note: Option<Note>,
    pub we_owe: Vec<Task>,
    pub they_owe: Vec<Task>,
}

#[async_trait]
pub trait DebriefRepo: Send + Sync {
    /// Carry out `plan` on `node`, as `actor` (the caller, never anyone
    /// else: the note and the tasks are theirs, and a party must be one
    /// of their own). The route has checked their rights on the node.
    /// Made with a token (`debriefs:write`, #487), `via` marks the note
    /// and the Brief with it, as `notes:write` and `nodes:write` do.
    async fn record(
        &self,
        node: NodeId,
        actor: &ActivityActor,
        plan: Plan,
        via: Option<&ViaToken>,
    ) -> Result<Recorded, EmberTroveError>;
}

pub struct PgDebriefRepo {
    pool: PgPool,
}

impl PgDebriefRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn db(what: &'static str) -> impl Fn(sqlx::Error) -> EmberTroveError {
    move |e| EmberTroveError::Internal(format!("debrief {what} failed: {e}"))
}

#[async_trait]
impl DebriefRepo for PgDebriefRepo {
    async fn record(
        &self,
        node: NodeId,
        actor: &ActivityActor,
        plan: Plan,
        via: Option<&ViaToken>,
    ) -> Result<Recorded, EmberTroveError> {
        let owner = actor.subject_id.as_str();
        // The Brief's mentions, read before the transaction opens: a scan
        // holds no locks (api.md, "Mentions").
        let brief_scan = match &plan.brief {
            Some((fields, _)) => {
                let mentioned = common::mention::mentioned_ids(&fields.text());
                let unreal = if mentioned.is_empty() {
                    Vec::new()
                } else {
                    super::mention::unreal_in_body(&self.pool, node).await?
                };
                Some((mentioned, unreal))
            }
            None => None,
        };
        let mut tx = self.pool.begin().await.map_err(db("begin"))?;
        let mut made = Recorded::default();
        if let (Some((fields, expected)), Some((mentioned, unreal))) = (&plan.brief, &brief_scan) {
            let (brief, _) = super::brief::save_on(
                &mut tx, node, fields, *expected, actor, via, mentioned, unreal,
            )
            .await?;
            made.brief = Some(brief);
        }
        if let Some(req) = &plan.note {
            let note = super::note::insert_note(&mut tx, node, owner, req, via).await?;
            // The call it debriefs (#460, D3a). The route checked the
            // event is on this node.
            if let Some(call) = plan.call {
                sqlx::query("UPDATE node_notes SET debrief_of = $1 WHERE id = $2")
                    .bind(call.0)
                    .bind(note.id.0)
                    .execute(&mut *tx)
                    .await
                    .map_err(db("link the note to its call"))?;
            }
            made.note = Some(note);
        }
        for t in &plan.tasks {
            let task = super::task::insert_task(&mut tx, node, owner, &t.req).await?;
            match &t.waiting {
                Some((party, since)) => {
                    super::task_waiting::set_on(&mut tx, task.id, Some(*party), *since, owner)
                        .await?;
                    made.they_owe.push(task);
                }
                None => made.we_owe.push(task),
            }
        }
        tx.commit().await.map_err(db("commit"))?;
        Ok(made)
    }
}
