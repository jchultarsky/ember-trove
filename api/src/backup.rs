//! Backup and restore service.
//!
//! Archives are stored in S3 under `backups/<job-id>.tar.gz`.
//! Each archive contains:
//! - `manifest.json` — metadata and entity counts
//! - `data.json`     — all serialised entities
//! - `attachments/<attachment-uuid>` — raw attachment bytes (format 5; formats
//!   3 and 4 used `attachments/<node-uuid>/<filename>`, which two attachments
//!   can share, and restore still reads them: `match_attachment_entries`)

use bytes::Bytes;
use common::when::Timestamp;
use common::{
    activity::ActivityRecord,
    attachment::Attachment,
    backup::{
        BackupData, BackupFocus, BackupJob, BackupManifest, BackupNote, BackupPreview, EntityCounts,
    },
    id::NodeId,
};
use flate2::{Compression, write::GzEncoder};
use std::borrow::Cow;
use std::collections::HashSet;
use std::io::Write;
use tar::Builder;
use uuid::Uuid;

use crate::{
    error::ApiError,
    object_store::ObjectStore,
    repo::{self, backup::BackupRepo, object_deletion::ObjectDeletionRepo},
    state::AppState,
};

// ── Internal helpers ───────────────────────────────────────────────────────────

/// A node's body and project status as restored (#143). A backup from
/// before v2.36.0 has a project's status as prose in its body; its token
/// moves into the field, as the 035 backfill did on live data, or it would
/// come back as prose. An invalid stored status is dropped rather than
/// failing the whole restore on the column's CHECK.
fn restored_project_status(node: &common::node::Node) -> (Option<String>, Option<String>) {
    use common::project_status::{normalize, split_from_body};
    if let Some(ps) = &node.project_status {
        return (node.body.clone(), normalize(ps).ok().flatten());
    }
    if node.node_type == common::node::NodeType::Project
        && let Some(split) = node.body.as_deref().and_then(split_from_body)
    {
        return (Some(split.body), Some(split.status));
    }
    (node.body.clone(), None)
}

/// Restoring replaces the whole activity log (#208). An archive without one
/// (made before backups carried it, or from an empty log) would leave every
/// node's Activity empty, and the owner should know before confirming.
fn activity_warning(counts: &EntityCounts) -> Option<String> {
    (counts.activity == 0).then(|| {
        "This backup has no activity history: after the restore, every node's Activity \
         list will be empty."
            .to_string()
    })
}

/// The counts the preview shows, as the restore will land them: a note
/// without a node (a format-3 archive, #234) and a task without one (any
/// archive made before S5c) come back as captures, so each counts there
/// and not as what it was. A no-op for an archive that holds neither.
fn counts_as_restored(
    mut counts: EntityCounts,
    notes: &[BackupNote],
    tasks: &[common::backup::BackupTask],
) -> EntityCounts {
    let as_u32 = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let notes_moved = as_u32(
        notes
            .iter()
            .filter(|n| common::capture::from_nodeless_note(n).is_some())
            .count(),
    );
    let tasks_moved = as_u32(loose_tasks(tasks));
    counts.notes = counts.notes.saturating_sub(notes_moved);
    counts.tasks = counts.tasks.saturating_sub(tasks_moved);
    counts.captures = counts
        .captures
        .saturating_add(notes_moved)
        .saturating_add(tasks_moved);
    counts
}

/// How many of an archive's tasks have no Project (S5c, ONTOLOGY §9.3).
/// The restore lands each as a capture (`capture::from_nodeless_task`).
fn loose_tasks(tasks: &[common::backup::BackupTask]) -> usize {
    tasks
        .iter()
        .filter(|t| common::capture::from_nodeless_task(t).is_some())
        .count()
}

/// The archive's task dependencies as a restore lands them (S5d): only
/// between tasks it restores (a task with no node becomes a capture, so
/// it is not one), each pair once, and no loop. One function for the
/// preview and the restore, so the preview's count is what happens.
fn restorable_dependencies(data: &BackupData) -> common::task_dependency::RestoredLinks {
    let tasks = data
        .tasks
        .iter()
        .filter(|t| t.node_id.is_some())
        .map(|t| t.id)
        .collect();
    common::task_dependency::restorable(data.task_dependencies.clone(), &tasks)
}

/// The restore preview's line about people who share an email address
/// (S8a, §7.1). A save can't make such a pair any more, and a restore
/// brings back whatever its archive holds: as they are, never merged or
/// trimmed. A count, never a name or an address.
fn shared_emails_warning(people: &[common::person::Person]) -> Option<String> {
    let n = common::person::shared_email_people(people);
    (n > 0).then(|| {
        format!(
            "{n} people in this backup share an email address with another person. They \
             will come back as they are, and Data health will list them."
        )
    })
}

/// The restore preview's line for an archive from before companies
/// (format 16): it holds none, and a restore of it leaves the live ones
/// alone. Said so that "restore" is not read as "everything is replaced".
fn companies_warning(data: &BackupData) -> Option<String> {
    data.companies.is_none().then(|| {
        "This backup was made before Companies existed and holds none. Companies that \
         are here now stay as they are."
            .to_string()
    })
}

/// Everything the restore preview says about an archive's data, in the
/// order it is shown. Each line is a count and names nothing. One
/// function, so a test can hold that a line is really asked for: a
/// warning that exists and is never called says nothing to anyone.
/// The restore preview's line for an archive that holds companies and no
/// links (format 16): the links made since are kept where they still
/// fit, and a company line that became a link comes back beside it.
fn company_links_warning(data: &BackupData) -> Option<String> {
    (data.companies.is_some() && data.person_companies.is_none()).then(|| {
        "This backup was made before People were linked to Companies. Links that are \
         here now stay where the person and the company are both in the backup; a \
         company line that had become a link comes back as text beside it."
            .to_string()
    })
}

/// The restore preview's line for an archive that holds companies and no
/// account numbers (formats 16 and 17): the ones stored since are kept
/// where their company is still there.
fn company_accounts_warning(data: &BackupData) -> Option<String> {
    (data.companies.is_some() && data.company_accounts.is_none()).then(|| {
        "This backup was made before Companies had account numbers. Account numbers that \
         are here now stay where their company is in the backup."
            .to_string()
    })
}

/// The restore preview's line about account numbers this installation
/// can't read (S10c): stored under another data key, or there is no key
/// here. They are restored all the same, as ciphertext. A count only.
fn unreadable_accounts_warning(data: &BackupData, readable: &[i32]) -> Option<String> {
    let n = common::company_account::unreadable_here(
        data.company_accounts.as_deref().unwrap_or_default(),
        readable,
    );
    (n > 0).then(|| {
        let why = if !readable.is_empty() {
            "were stored under another data key than this installation's"
        } else {
            "are encrypted, and this installation has no data key"
        };
        format!(
            "{} in this backup {why}. They are restored as they are and can't be shown \
             until the key they were stored under is set here.",
            common::company_account::how_many(n)
        )
    })
}

/// `readable`: the fingerprints of this installation's data keys (none
/// without one; two during a rotation).
fn warnings_about(data: &BackupData, readable: &[i32]) -> Vec<String> {
    let mut warnings = Vec::new();
    warnings.extend(loose_tasks_warning(&data.tasks));
    warnings.extend(shared_emails_warning(&data.people));
    warnings.extend(companies_warning(data));
    warnings.extend(company_links_warning(data));
    warnings.extend(company_accounts_warning(data));
    warnings.extend(unreadable_accounts_warning(data, readable));
    warnings.extend(restorable_dependencies(data).warning());
    warnings.extend(edge_rules_warning(data));
    warnings.extend(folded_links_warnings(data));
    warnings.extend(webhooks_warning(data.webhooks_switched_off()));
    warnings.extend(attachments_left_out_warning(data.attachments_left_out()));
    warnings
}

/// The restore preview's line about attachments whose storage key the app
/// never makes (`common::backup::attachment_key_fits`): a count only.
fn attachments_left_out_warning(n: usize) -> Option<String> {
    (n > 0).then(|| {
        format!(
            "{n} attachment(s) in this backup have a storage key this app never makes: \
             they will be left out."
        )
    })
}

/// A JSON parse error as it may be logged: where it failed and what kind of
/// error it was. Never its message: serde_json quotes the value it could not
/// read, and an archive's values are people's notes and contact details
/// (review of 2026-12-03).
fn parse_error(e: &serde_json::Error) -> String {
    format!(
        "parse data.json failed ({:?} at line {}, column {})",
        e.classify(),
        e.line(),
        e.column()
    )
}

/// The restore preview's line about them: a count, never a title.
fn loose_tasks_warning(tasks: &[common::backup::BackupTask]) -> Option<String> {
    let n = loose_tasks(tasks);
    (n > 0).then(|| {
        format!(
            "{n} task(s) in this backup have no Project: a task needs one now, so they will \
             come back as captures. A finished one is marked Done or Cancelled."
        )
    })
}

/// Only archives this release can read restore (#222): its own format,
/// format 4, whose attachment files sit under their node and file name
/// (#281), and format 3, whose captures are also notes without a node
/// (#234). Checked before
/// anything else, so an unreadable archive costs no pre-restore snapshot
/// and never reaches the parser, which would fail on its data with a 500.
fn check_format(manifest: &BackupManifest) -> Result<(), ApiError> {
    let (oldest, wanted) = (
        common::backup::OLDEST_RESTORABLE,
        common::backup::SCHEMA_VERSION,
    );
    let range = format!("format {oldest} to {wanted}");
    match manifest.schema_version {
        v if (oldest..=wanted).contains(&v) => Ok(()),
        v if v < oldest => Err(ApiError::Validation(format!(
            "This backup was made by an older version of Ember Trove (format {v}). \
             This release restores {range} only."
        ))),
        v => Err(ApiError::Validation(format!(
            "This backup was made by a newer version of Ember Trove (format {v}). \
             This release restores {range} only."
        ))),
    }
}

/// The restore preview's warning about links in the archive that break the
/// data model (#224): counts per Data health rule, never titles or ids.
/// `None` when every link fits.
fn edge_rules_warning(data: &BackupData) -> Option<String> {
    let kinds = data
        .nodes
        .iter()
        .map(|n| (n.id.0, n.node_type.clone()))
        .collect();
    let edges: Vec<_> = data
        .edges
        .iter()
        .map(|e| (e.source_id.0, e.target_id.0, e.edge_type.clone()))
        .collect();
    rules_warning(&common::data_health::graph_rule_counts(&kinds, &edges))
}

fn rules_warning(counts: &[(common::data_health::RuleId, usize)]) -> Option<String> {
    if counts.is_empty() {
        return None;
    }
    let list = counts
        .iter()
        .map(|(rule, n)| format!("{} ({n})", rule.title()))
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "Some links in this backup break the data model: {list}. \
         They are restored as they are, and the Data health page lists them."
    ))
}

/// The restore preview's notes on what restore folds (#226, #228): related
/// links stored both ways become one (041's rule), and a node with several
/// homes keeps its oldest (042's). Folded links are kept aside in
/// `edges_removed_041` / `_042`. Counts only.
fn folded_links_warnings(data: &BackupData) -> Vec<String> {
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    let (edges, merged) = common::edge::fold_related_pairs(data.edges.clone());
    let (_, extra_homes) = common::edge::fold_homes(edges);
    let mut out = Vec::new();
    if !merged.is_empty() {
        let n = merged.len();
        out.push(format!(
            "{n} related link{} in this backup {} stored both ways; \
             each pair is restored as one link.",
            plural(n),
            if n == 1 { "is" } else { "are" },
        ));
    }
    if !extra_homes.is_empty() {
        let n = extra_homes.len();
        out.push(format!(
            "{n} home link{} in this backup would give a node a second home; \
             each node keeps its oldest home.",
            plural(n),
        ));
    }
    out
}

/// The restore preview's note on webhooks that may come back switched off
/// (`BackupWebhook::restored_active`). A count only.
fn webhooks_warning(switched_off: usize) -> Option<String> {
    (switched_off > 0).then(|| {
        let (s, it, is, its) = if switched_off == 1 {
            ("", "it", "is", "its")
        } else {
            ("s", "they", "are", "their")
        };
        format!(
            "{switched_off} active webhook{s} in this backup may be restored switched off. A \
             backup never holds a webhook's address or signing secret: {it} keep{v} them only \
             if {it} still exist{v} here. Otherwise {it} {is} off until {its} owner enters \
             them again.",
            v = if switched_off == 1 { "s" } else { "" },
        )
    })
}

fn add_bytes_to_archive<W: Write>(
    builder: &mut Builder<W>,
    path: &str,
    data: &[u8],
) -> Result<(), ApiError> {
    let mut header = tar::Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    builder
        .append_data(&mut header, path, data)
        // No path in the message: an attachment's holds its file name.
        .map_err(|e| ApiError::Internal(format!("tar append failed: {e}")))?;
    Ok(())
}

// ── create_backup ──────────────────────────────────────────────────────────────

/// Opens the transaction a backup reads in: `REPEATABLE READ`, so every
/// table is read as of one instant, and `READ ONLY`. Read in separate
/// queries, a node created or a tag deleted between two of them left rows
/// pointing at nothing, and restoring that archive failed on its foreign
/// keys (#281). The snapshot is taken by the first query run on it.
pub(crate) async fn begin_snapshot(
    pool: &sqlx::PgPool,
) -> Result<sqlx::Transaction<'static, sqlx::Postgres>, ApiError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::Internal(format!("begin backup snapshot failed: {e}")))?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(|e| ApiError::Internal(format!("set backup snapshot isolation failed: {e}")))?;
    Ok(tx)
}

/// Everything an archive's `data.json` holds, all owners (the backup is
/// admin-run), read on the caller's connection: [`begin_snapshot`]'s, so
/// the lists agree with each other.
pub(crate) async fn read_snapshot(conn: &mut sqlx::PgConnection) -> Result<BackupData, ApiError> {
    let nodes = repo::node::list_all_on(&mut *conn).await?;
    let tags = repo::tag::list_all_on(&mut *conn).await?;
    let notes: Vec<BackupNote> = repo::note::list_all_on(&mut *conn)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    // Captures (#234).
    let captures = repo::capture::list_all_on(&mut *conn).await?;
    // Each as the archive holds a task (`BackupTask`): word for word what
    // `Task` writes, so the format is unchanged.
    let tasks: Vec<common::backup::BackupTask> = repo::task::list_all_on(&mut *conn)
        .await?
        .into_iter()
        .map(Into::into)
        .collect();
    // Project Briefs (#282), all owners, in the same snapshot as their nodes.
    // Which task waits for which (S5d), between the live tasks above.
    let task_dependencies = repo::task_dependency::list_all_on(&mut *conn).await?;
    let mentions = repo::mention::list_all_on(&mut *conn).await?;
    // Ids of people merged into another (S8c), in the same snapshot as
    // the people and the mention rows they explain.
    let person_aliases = repo::mention::aliases_all_on(&mut *conn).await?;
    let briefs = repo::brief::list_all_on(&mut *conn).await?;
    // Focus (#282), every account's, in the same snapshot as its nodes.
    let focus = repo::project_focus::list_all_on(&mut *conn).await?;
    let edges = repo::edge::list_all_on(&mut *conn).await?;
    let attachments = repo::attachment::list_all_on(&mut *conn).await?;
    let node_links = repo::node_link::list_all_on(&mut *conn).await?;
    let favorites = repo::favorite::list_all_on(&mut *conn).await?;
    let permissions = repo::permission::list_all_on(&mut *conn, None).await?;
    let node_versions = repo::node_version::list_all_on(&mut *conn).await?;
    let node_positions = repo::graph::list_positions_on(&mut *conn, None).await?;
    // People (#147): third-party contact details.
    let (people, node_people) = repo::person::list_all_on(&mut *conn).await?;
    // Companies (S10a): organisations' contact details and key links.
    let companies = repo::company::list_all_on(&mut *conn).await?;
    // Their links to people (S10b).
    let person_companies = repo::company_link::list_all_on(&mut *conn).await?;
    // Their account numbers (S10c): the ciphertext as stored. The backup
    // never has the data key and never opens one.
    let company_accounts = repo::company_account::list_all_on(&mut *conn).await?;
    // Events (S11a), on nodes and on none, in the nodes' own snapshot.
    let events = repo::event::list_all_on(&mut *conn).await?;
    // And the People they name: each account's own rows.
    let event_people = repo::event::list_all_people_on(&mut *conn).await?;
    // Where each account put its People, Companies and Tasks (S13).
    let graph_vertex_positions = repo::graph::list_all_vertex_positions_on(&mut *conn)
        .await?
        .into_iter()
        .map(|(owner_id, position)| common::backup::BackupVertexPosition { owner_id, position })
        .collect();
    // Each account's own vaults (#417, part B): names and addresses only.
    let vault_providers = repo::vault::list_all_on(&mut *conn).await?;
    // Who each Waiting task waits on (#455).
    let task_waiting = repo::task_waiting::list_all_on(&mut *conn).await?;
    // Which note debriefs which call (#460).
    let debrief_links = repo::note::list_debrief_links_on(&mut *conn).await?;
    // Activity (#208): the History record (ONTOLOGY §10).
    let activity = repo::activity::list_all_on(&mut *conn).await?;
    // Format 5 (#281): what a restore onto an empty database used to lose.
    let node_templates = repo::template::list_on(&mut *conn, None).await?;
    let search_presets = repo::search_presets::list_all_on(&mut *conn).await?;
    let editor_prefs = repo::editor_pref::list_all_on(&mut *conn).await?;
    // Without their signing secrets: the query never reads them.
    let webhooks = repo::webhook::list_all_for_backup(&mut *conn).await?;

    Ok(BackupData {
        nodes,
        edges,
        tags,
        notes,
        tasks,
        attachments,
        node_links,
        favorites,
        permissions,
        node_versions,
        node_positions,
        people,
        node_people,
        activity,
        captures,
        node_templates: Some(node_templates),
        search_presets: Some(search_presets),
        editor_prefs: Some(editor_prefs),
        webhooks: Some(webhooks),
        briefs,
        focus: Some(focus),
        task_dependencies,
        mentions,
        person_aliases,
        companies: Some(companies),
        person_companies: Some(person_companies),
        company_accounts: Some(company_accounts),
        events: Some(events),
        event_people: Some(event_people),
        graph_vertex_positions: Some(graph_vertex_positions),
        vault_providers: Some(vault_providers),
        task_waiting: Some(task_waiting),
        debrief_links: Some(debrief_links),
    })
}

/// Packs a manifest, the data and every attachment's bytes into a tar.gz,
/// in memory. A file the store can't return is skipped with a warning; its
/// row is still in `data`.
async fn build_archive(
    manifest: &BackupManifest,
    data: &BackupData,
    store: &dyn ObjectStore,
) -> Result<Vec<u8>, ApiError> {
    let manifest_bytes = serde_json::to_vec_pretty(manifest)
        .map_err(|e| ApiError::Internal(format!("manifest serialise failed: {e}")))?;
    let data_bytes = serde_json::to_vec_pretty(data)
        .map_err(|e| ApiError::Internal(format!("data serialise failed: {e}")))?;

    let gz_buf: Vec<u8> = Vec::new();
    let enc = GzEncoder::new(gz_buf, Compression::default());
    let mut builder = Builder::new(enc);

    add_bytes_to_archive(&mut builder, "manifest.json", &manifest_bytes)?;
    add_bytes_to_archive(&mut builder, "data.json", &data_bytes)?;

    // Each attachment under its own id (#281): two on one node can share a
    // file name, and the old node-and-name path made them one entry name.
    for att in &data.attachments {
        match store.get(&att.s3_key).await {
            Ok(file_bytes) => {
                let archive_path = common::backup::attachment_entry_path(att.id);
                add_bytes_to_archive(&mut builder, &archive_path, &file_bytes)?;
            }
            Err(e) => {
                // The attachment's id, never its key: the key holds the file
                // name, and this command's output can reach the release log.
                tracing::warn!(
                    attachment_id = %att.id,
                    "attachment fetch failed during backup, skipping: {e}"
                );
            }
        }
    }

    let enc = builder
        .into_inner()
        .map_err(|e| ApiError::Internal(format!("tar finish failed: {e}")))?;
    enc.finish()
        .map_err(|e| ApiError::Internal(format!("gzip finish failed: {e}")))
}

/// Collect all owner data, pack it into a tar.gz archive, upload to S3,
/// and record the job in `backup_jobs`.
pub async fn create_backup(
    state: &AppState,
    owner_id: &str,
    comment: Option<&str>,
) -> Result<BackupJob, ApiError> {
    // Every table as of one instant (#281). The transaction only reads, so
    // there is nothing to commit, and it ends before the files are fetched:
    // a snapshot shouldn't stay open across slow storage calls.
    let mut tx = begin_snapshot(&state.pool).await?;
    let data = read_snapshot(&mut tx).await?;
    tx.rollback()
        .await
        .map_err(|e| ApiError::Internal(format!("end backup snapshot failed: {e}")))?;

    let entity_counts = EntityCounts {
        nodes: data.nodes.len() as u32,
        edges: data.edges.len() as u32,
        tags: data.tags.len() as u32,
        notes: data.notes.len() as u32,
        tasks: data.tasks.len() as u32,
        attachments: data.attachments.len() as u32,
        people: data.people.len() as u32,
        activity: data.activity.len() as u32,
        captures: data.captures.len() as u32,
        companies: data.companies.as_ref().map_or(0, Vec::len) as u32,
    };

    let job_id = Uuid::new_v4();
    let manifest = BackupManifest {
        schema_version: common::backup::SCHEMA_VERSION,
        created_at: Timestamp::now(),
        created_by: owner_id.to_string(),
        entity_counts: entity_counts.clone(),
    };

    let gz_bytes = build_archive(&manifest, &data, state.object_store.as_ref()).await?;

    let size_bytes = gz_bytes.len() as i64;
    let s3_key = format!("backups/{job_id}.tar.gz");

    state
        .object_store
        .put(&s3_key, Bytes::from(gz_bytes), "application/gzip")
        .await
        .map_err(|e| ApiError::Storage(format!("backup upload failed: {e}")))?;

    let job = state
        .backup
        .create(
            owner_id,
            &s3_key,
            size_bytes,
            entity_counts.nodes as i32,
            entity_counts.edges as i32,
            entity_counts.tags as i32,
            entity_counts.notes as i32,
            entity_counts.tasks as i32,
            entity_counts.attachments as i32,
            comment,
        )
        .await
        .map_err(ApiError::from)?;

    Ok(job)
}

// ── delete and prune ───────────────────────────────────────────────────────────

/// Delete one backup: its archive, then its row. An archive holds everyone's
/// data, so it must never outlive its row unnoticed: if the store refuses,
/// the key goes to the `object_deletions` outbox (the daily drain retries
/// it), and if even that fails, the row stays so the backup is still listed.
pub async fn delete_backup(
    backups: &dyn BackupRepo,
    store: &dyn ObjectStore,
    outbox: &dyn ObjectDeletionRepo,
    id: Uuid,
) -> Result<(), ApiError> {
    let job = backups.get(id).await.map_err(ApiError::from)?;
    if let Err(e) = store.delete(&job.s3_key).await {
        tracing::warn!(%id, "backup archive delete failed, queued for retry: {e}");
        outbox.enqueue(&job.s3_key).await.map_err(ApiError::from)?;
    }
    backups.delete(id).await.map_err(ApiError::from)
}

/// Delete the automatic backups past the newest `keep`
/// (`common::backup::automatic_to_prune`); an admin's are never touched.
/// One already gone (an admin deleted it meanwhile) counts as deleted.
/// Returns how many were deleted.
pub async fn prune_automatic(
    backups: &dyn BackupRepo,
    store: &dyn ObjectStore,
    outbox: &dyn ObjectDeletionRepo,
    keep: usize,
) -> Result<usize, ApiError> {
    let jobs = backups.list_all().await.map_err(ApiError::from)?;
    let doomed = common::backup::automatic_to_prune(&jobs, keep);
    for id in &doomed {
        match delete_backup(backups, store, outbox, *id).await {
            Ok(()) | Err(ApiError::NotFound(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(doomed.len())
}

// ── preview_restore ────────────────────────────────────────────────────────────

/// Download and parse the backup archive, returning a preview without executing
/// any changes.
///
/// `_owner_id` is the sub of the admin previewing the restore.  It is no
/// longer used to restrict which backups the caller may preview — any
/// admin may preview any backup — but is retained in the signature for
/// symmetry with `execute_restore` and potential future auditing.
pub async fn preview_restore(
    state: &AppState,
    job_id: Uuid,
    _owner_id: &str,
) -> Result<BackupPreview, ApiError> {
    let job = state.backup.get(job_id).await.map_err(ApiError::from)?;

    let archive_bytes = state
        .object_store
        .get(&job.s3_key)
        .await
        .map_err(|e| ApiError::Storage(format!("download backup failed: {e}")))?;

    let manifest = extract_manifest(&archive_bytes)?;
    // Say so before the admin ever reaches Confirm.
    check_format(&manifest)?;

    let mut warnings = Vec::new();
    let mut entity_counts = manifest.entity_counts;

    // Warn about current data that will be replaced.
    let current_nodes = state.nodes.list_all().await.map_err(ApiError::from)?;
    if !current_nodes.is_empty() {
        warnings.push(format!(
            "{} existing node(s) and all associated data will be deleted before restore.",
            current_nodes.len()
        ));
    }

    if let Some(w) = activity_warning(&entity_counts) {
        warnings.push(w);
    }
    // Restore never refuses old data (owner decision, #224); it says what
    // the archive's links break, in counts only.
    // An unreadable data.json fails the restore itself later; the preview
    // still shows, saying it couldn't check.
    match extract_data(&archive_bytes) {
        Ok(data) => {
            entity_counts = counts_as_restored(entity_counts, &data.notes, &data.tasks);
            let readable: Vec<i32> = state
                .data_key
                .as_deref()
                .map(crate::data_key::Keyring::fingerprints)
                .unwrap_or_default();
            warnings.extend(warnings_about(&data, &readable));
        }
        Err(e) => {
            // `extract_data`'s error holds no archive value (`parse_error`).
            tracing::warn!("restore preview couldn't read data.json: {e}");
            warnings.push(
                "This backup's data couldn't be read to check its links; the restore may fail."
                    .to_string(),
            );
        }
    }

    warnings.push(
        "A pre-restore snapshot backup will be created automatically before any changes are made."
            .to_string(),
    );

    Ok(BackupPreview {
        job_id,
        created_at: manifest.created_at,
        entity_counts,
        warnings,
    })
}

// ── execute_restore ────────────────────────────────────────────────────────────

/// Execute a restore:
/// 1. Create an automatic pre-restore snapshot attributed to the admin
///    who triggered the restore.
/// 2. Download and parse the backup archive.
/// 3. Inside a DB transaction: delete existing data, insert backup data.
/// 4. Re-upload attachment files to S3 (best-effort).
///
/// `owner_id` is the sub of the admin running the restore — used only as
/// the `created_by` field on the pre-restore snapshot so an audit trail
/// records who initiated the destructive operation.  It does not restrict
/// which backups the caller may restore: any admin may restore any
/// backup.
pub async fn execute_restore(
    state: &AppState,
    job_id: Uuid,
    owner_id: &str,
) -> Result<(), ApiError> {
    let job = state.backup.get(job_id).await.map_err(ApiError::from)?;

    let download = || async {
        state
            .object_store
            .get(&job.s3_key)
            .await
            .map_err(|e| ApiError::Storage(format!("download backup failed: {e}")))
    };

    // The format first (#222): an archive this release can't restore costs
    // no snapshot and never reaches the data parser. The archive is dropped
    // again before the snapshot, which builds a second full archive in
    // memory: holding both could exhaust a small VM mid-restore.
    check_format(&extract_manifest(&download().await?)?)?;

    // Auto snapshot before restore, attributed to the admin who triggered it.
    create_backup(state, owner_id, Some("auto: pre-restore snapshot")).await?;

    let archive_bytes = download().await?;
    let (manifest, data, attachment_files) = extract_full(&archive_bytes)?;
    // Again on the manifest the parse used: an archive with two manifests
    // can't pass the first check with one and restore with the other.
    check_format(&manifest)?;

    // Run all DB changes in a single transaction.
    let mut tx = state
        .pool
        .begin()
        .await
        .map_err(|e| ApiError::Internal(format!("begin transaction failed: {e}")))?;

    restore_into(&mut tx, &data).await?;

    tx.commit()
        .await
        .map_err(|e| ApiError::Internal(format!("commit restore transaction failed: {e}")))?;

    // Re-upload attachment files to S3 (best-effort — non-fatal).
    upload_restored_files(
        state.object_store.as_ref(),
        &data.attachments,
        &attachment_files,
    )
    .await;

    Ok(())
}

/// Puts an archive's attachment files back under their rows' keys. Each
/// file goes to the attachment `match_attachment_entries` names for it and
/// to no other: restore used to take the first attachment with the same
/// node and file name, so one file's bytes could land under another's key
/// (#281). Best effort: a failed upload is logged, not fatal. Returns how
/// many files were uploaded.
async fn upload_restored_files(
    store: &dyn ObjectStore,
    attachments: &[Attachment],
    files: &[(String, Vec<u8>)],
) -> usize {
    let entries: Vec<(&str, u64)> = files
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.len() as u64))
        .collect();
    let matched = common::backup::match_attachment_entries(attachments, &entries);

    let (mut uploaded, mut unmatched) = (0usize, 0usize);
    for ((_, bytes), index) in files.iter().zip(matched) {
        let Some(att) = index.and_then(|i| attachments.get(i)) else {
            unmatched += 1;
            continue;
        };
        // SECURITY: never write to a key the app doesn't make: it could be
        // a backup's, or another node's file (`attachment_key_fits`).
        if !common::backup::attachment_key_fits(att) {
            continue;
        }
        match store
            .put(
                &att.s3_key,
                Bytes::copy_from_slice(bytes),
                &att.content_type,
            )
            .await
        {
            Ok(()) => uploaded += 1,
            // The attachment's id, never its key: the key holds the file name.
            Err(e) => tracing::warn!(
                attachment_id = %att.id,
                "re-upload attachment to S3 failed (non-fatal): {e}"
            ),
        }
    }
    if unmatched > 0 {
        tracing::warn!(
            unmatched,
            "restore: archive files that can't be told apart were not uploaded"
        );
    }
    uploaded
}

/// Switches the email rule's trigger off or on for the rest of the
/// restore's transaction (`people_email_identity`, migration 056).
/// `SET LOCAL`, never `SET`: the connection goes back to the pool, and a
/// plain `SET` would leave the rule off for whoever gets it next.
async fn set_restoring_people(conn: &mut sqlx::PgConnection, on: bool) -> Result<(), ApiError> {
    let sql = if on {
        "SET LOCAL ember.restoring_people = 'on'"
    } else {
        "SET LOCAL ember.restoring_people = 'off'"
    };
    sqlx::query(sql)
        .execute(&mut *conn)
        .await
        .map(|_| ())
        .map_err(|e| ApiError::Internal(format!("set restoring_people failed: {e}")))
}

/// Gives every node's owner an Owner grant where they hold none: migration
/// 071's statement, run by every restore after the archive's grants.
const OWNER_GRANTS: &str = "INSERT INTO permissions (node_id, subject_id, role, granted_by) \
     SELECT id, owner_id, 'owner'::permission_role, owner_id FROM nodes \
     ON CONFLICT (node_id, subject_id) DO NOTHING";

/// Replaces every user's data with an archive's, on the caller's
/// transaction: nothing is visible until it commits, and any failure rolls
/// the whole restore back. Split out of [`execute_restore`] (#208) so the
/// database half of a restore can be tested end to end.
pub(crate) async fn restore_into(
    conn: &mut sqlx::PgConnection,
    data: &BackupData,
) -> Result<(), ApiError> {
    // Focus (#282) hangs on its project, so deleting the nodes cascades the
    // live entries away. An archive that carries Focus replaces them. An
    // older one (`None`) never held any, so the live entries are read here
    // and those whose project the archive brings back are put back below:
    // the rule for a list an older archive lacks (`BackupData`).
    // Before any row (S8c): a restore deletes the nodes, and so the rows
    // that hang on them, before it reaches the people. A merge of two
    // people goes the other way round. Each holding what the other waits
    // for would end one of them, perhaps this one; so a merge shares this
    // key and a restore takes it alone (`repo::person_merge`).
    sqlx::query(repo::person_merge::RESTORE_LOCK)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("restore lock failed: {e}")))?;

    let focus: Cow<'_, [BackupFocus]> = match &data.focus {
        Some(list) => Cow::Borrowed(list),
        None => Cow::Owned(repo::project_focus::list_all_on(&mut *conn).await?),
    };

    // Links between people and companies (S10b) hang on the people, and
    // deleting the people cascades the live ones away. An archive that
    // carries links replaces them; an older one never held any, so the
    // live ones are read here and put back below where they still fit.
    let links: Cow<'_, [common::company_link::LinkRecord]> = match &data.person_companies {
        Some(list) => Cow::Borrowed(list),
        None => Cow::Owned(repo::company_link::list_all_on(&mut *conn).await?),
    };

    // Account numbers (S10c) hang on the companies, and replacing the
    // companies cascades the live ones away. An archive that carries
    // them replaces them; an older one never held any, so the live ones
    // are read here and put back below where their company still is.
    let accounts: Cow<'_, [common::company_account::AccountRecord]> = match &data.company_accounts {
        Some(list) => Cow::Borrowed(list),
        None => Cow::Owned(repo::company_account::list_all_on(&mut *conn).await?),
    };

    // Events (S11a): one on a node goes with the node, below. An archive
    // that carries events replaces them; an older one never held any, so
    // the live ones are read here and put back where they still fit.
    let events: Cow<'_, [common::event::Event]> = match &data.events {
        Some(list) => Cow::Borrowed(list),
        None => Cow::Owned(repo::event::list_all_on(&mut *conn).await?),
    };

    // The People events name (S11a) hang on the events and on the
    // people, and both are replaced below. An archive that carries the
    // rows replaces them; an older one never held any, so the live ones
    // are read here and put back where both ends are still there.
    let event_people: Cow<'_, [common::event::EventPersonRecord]> = match &data.event_people {
        Some(list) => Cow::Borrowed(list),
        None => Cow::Owned(repo::event::list_all_people_on(&mut *conn).await?),
    };

    // Who a Waiting task waits on (#455) hangs on the tasks, replaced
    // below. An older archive never held any: the live rows are read here.
    let task_waiting: Cow<'_, [common::task_waiting::WaitingRecord]> = match &data.task_waiting {
        Some(list) => Cow::Borrowed(list),
        None => Cow::Owned(repo::task_waiting::list_all_on(&mut *conn).await?),
    };

    // Which note debriefs which call (#460) hangs on the notes and the
    // events, both replaced below. An older archive never held any: the
    // live links are read here.
    let debrief_links: Cow<'_, [common::debrief::DebriefLink]> = match &data.debrief_links {
        Some(list) => Cow::Borrowed(list),
        None => Cow::Owned(repo::note::list_debrief_links_on(&mut *conn).await?),
    };

    // Kept places in the graph (S13) hang on people, companies and tasks,
    // all replaced below. An archive that carries them replaces them; an
    // older one never held any, so the live ones are read here and put
    // back where their vertex is still there.
    let vertex_positions: Cow<'_, [common::backup::BackupVertexPosition]> =
        match &data.graph_vertex_positions {
            Some(list) => Cow::Borrowed(list),
            None => Cow::Owned(
                repo::graph::list_all_vertex_positions_on(&mut *conn)
                    .await?
                    .into_iter()
                    .map(
                        |(owner_id, position)| common::backup::BackupVertexPosition {
                            owner_id,
                            position,
                        },
                    )
                    .collect(),
            ),
        };

    // Delete all nodes (CASCADE removes edges, notes, tasks, attachments, permissions).
    // The attachment trigger queues every live file for deletion (#239);
    // the archive's own come back under their old keys and leave the queue
    // again at the end.
    sqlx::query("DELETE FROM nodes")
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("delete nodes failed: {e}")))?;

    // Delete all tags.
    sqlx::query("DELETE FROM tags")
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("delete tags failed: {e}")))?;

    // Delete user favorites (both node-based and URL-based — we'll restore all).
    sqlx::query("DELETE FROM user_favorites")
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("delete favorites failed: {e}")))?;

    // What no node holds, which the cascade above never reached: the
    // captures (#234) and the people registry (#281: memberships went with
    // the nodes, the people themselves did not). A restore used to leave
    // them, so the live database's own survived next to the archive's.
    // (Every task has a node since S5c, so the cascade took them all.)
    //
    // S8a: no one writes a person while the registry is being replaced.
    // A save that landed between this delete and the inserts below saw
    // none of the archive's people, so the email rule (migration 056)
    // had nothing to refuse it by, and it made a pair with one of them.
    // Writers wait for the restore and are judged against what it
    // restored; readers are not held up.
    sqlx::query("LOCK TABLE people IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("lock people failed: {e}")))?;
    for (what, sql) in [
        ("captures", "DELETE FROM captures"),
        ("people", "DELETE FROM people"),
    ] {
        sqlx::query(sql)
            .execute(&mut *conn)
            .await
            .map_err(|e| ApiError::Internal(format!("delete {what} failed: {e}")))?;
    }

    // Insert tags first (nodes may reference them via node_tags).
    for tag in &data.tags {
        sqlx::query(
            r#"
            INSERT INTO tags (id, owner_id, name, color, created_at)
            VALUES ($1, $2, $3, $4, $5)
            ON CONFLICT (id) DO UPDATE
                SET name = EXCLUDED.name,
                    color = EXCLUDED.color
            "#,
        )
        .bind(tag.id.0)
        .bind(&tag.owner_id)
        .bind(&tag.name)
        .bind(&tag.color)
        .bind(tag.created_at)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert tag failed: {e}")))?;
    }

    // Insert nodes.
    for node in &data.nodes {
        let node_type_str = node.node_type.as_str();
        let status_str = node.status.as_str();
        let (body, project_status) = restored_project_status(node);
        // S6a: the state the archive carries, or, for an archive older than
        // format 10, the one the restored label says. Never one on a node
        // that is not a Project (`common::project_state::restored`).
        let (project_state, project_state_at) = common::project_state::restored(
            &node.node_type,
            node.project_state,
            node.project_state_at,
            project_status.as_deref(),
        );
        sqlx::query(
            r#"
            INSERT INTO nodes
                (id, owner_id, node_type, title, slug, body, metadata, status, pinned, created_at,
                 updated_at, project_status, project_state, project_state_at)
            VALUES ($1, $2, $3::node_type, $4, $5, $6, $7, $8::node_status, $9, $10, $11, $12,
                    $13, $14)
            ON CONFLICT (id) DO UPDATE
                SET title = EXCLUDED.title,
                    body  = EXCLUDED.body,
                    slug  = EXCLUDED.slug,
                    metadata = EXCLUDED.metadata,
                    status = EXCLUDED.status,
                    pinned = EXCLUDED.pinned,
                    project_status = EXCLUDED.project_status,
                    -- Only a damaged archive names an id twice. The kind
                    -- that was stored first stays (it is not in this
                    -- list), so the state must follow that kind, or the
                    -- row fails `nodes_project_state_only_on_projects`
                    -- and the whole restore with it.
                    project_state = CASE WHEN nodes.node_type = 'project'
                        THEN COALESCE(EXCLUDED.project_state, nodes.project_state) END,
                    project_state_at = CASE
                        WHEN nodes.node_type <> 'project' THEN NULL
                        WHEN EXCLUDED.project_state IS NULL THEN nodes.project_state_at
                        ELSE EXCLUDED.project_state_at END
            "#,
        )
        .bind(node.id.0)
        .bind(&node.owner_id)
        .bind(node_type_str)
        .bind(&node.title)
        .bind(&node.slug)
        .bind(&body)
        .bind(&node.metadata)
        .bind(status_str)
        .bind(node.pinned)
        .bind(node.created_at)
        .bind(node.updated_at)
        .bind(&project_status)
        .bind(project_state.map(|s| s.as_str()))
        .bind(project_state_at)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert node failed: {e}")))?;

        // Re-attach tags.
        for tag in &node.tags {
            sqlx::query(
                "INSERT INTO node_tags (node_id, tag_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
            )
            .bind(node.id.0)
            .bind(tag.id.0)
            .execute(&mut *conn)
            .await
            .map_err(|e| ApiError::Internal(format!("insert node_tag failed: {e}")))?;
        }
    }

    // Insert edges. `related_to` is unordered (#226): an archive from before
    // migration 041 may hold both directions, which the unique index
    // refuses, so they are merged by the migration's rule first.
    // The database holds one related link per pair (041) and one home per
    // node (042); an archive from before may hold more. Fold them by the
    // migrations' own rules and archive the rest the same way, so no label
    // or link is lost (#226, #228).
    let (edges, merged) = common::edge::fold_related_pairs(data.edges.clone());
    let (edges, extra_homes) = common::edge::fold_homes(edges);
    for (table, edge) in merged
        .iter()
        .map(|e| ("edges_removed_041", e))
        .chain(extra_homes.iter().map(|e| ("edges_removed_042", e)))
    {
        // `table` is one of the two literals above, never input.
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {table} (id, source_id, target_id, edge_type, label, created_at) \
             VALUES ($1, $2, $3, $4::edge_type, $5, $6)"
        )))
        .bind(edge.id.0)
        .bind(edge.source_id.0)
        .bind(edge.target_id.0)
        .bind(edge.edge_type.as_str())
        .bind(&edge.label)
        .bind(edge.created_at)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("archive folded edge failed: {e}")))?;
    }
    for edge in &edges {
        let edge_type_str = edge.edge_type.as_str();
        sqlx::query(
            r#"
            INSERT INTO edges (id, source_id, target_id, edge_type, label, created_at)
            VALUES ($1, $2, $3, $4::edge_type, $5, $6)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(edge.id.0)
        .bind(edge.source_id.0)
        .bind(edge.target_id.0)
        .bind(edge_type_str)
        .bind(&edge.label)
        .bind(edge.created_at)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert edge failed: {e}")))?;
    }

    // Captures (#234): the archive's own, plus, from a format-3 archive,
    // its notes without a node (`capture::from_nodeless_note`, 043's rule),
    // plus its tasks without one (`capture::from_nodeless_task`, 054's
    // rule; S5c). Which tasks those are is read from each task, never from
    // the archive's format number: an archive of any format up to this
    // release's may hold one.
    let captures = data
        .captures
        .iter()
        .cloned()
        .chain(
            data.notes
                .iter()
                .filter_map(common::capture::from_nodeless_note),
        )
        .chain(
            data.tasks
                .iter()
                .filter_map(common::capture::from_nodeless_task),
        );
    for capture in captures {
        sqlx::query(
            "INSERT INTO captures (id, owner_id, body, color, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (id) DO NOTHING",
        )
        .bind(capture.id.0)
        .bind(&capture.owner_id)
        .bind(&capture.body)
        .bind(capture.color.as_str())
        .bind(capture.created_at)
        .bind(capture.updated_at)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert capture failed: {e}")))?;
    }

    // Insert notes (each on its node; the nodeless ones became captures).
    for note in &data.notes {
        let Some(node_id) = note.node_id else {
            continue;
        };
        sqlx::query(
            r#"
            INSERT INTO node_notes
                (id, node_id, owner_id, body, color, created_at, updated_at, edited_at,
                 dated_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        // color + updated_at are restored too: they used to fall back to
        // 'default' / NOW(), losing note colours and edit times.
        .bind(note.id.0)
        .bind(node_id.0)
        .bind(&note.owner_id)
        .bind(&note.body)
        .bind(&note.color)
        .bind(note.created_at)
        .bind(note.updated_at)
        // Format 11 carries it. An older archive doesn't: the note counts
        // as edited by the rule migration 052 applied (S6d).
        .bind(note.restored_edited_at())
        // Format 29. An older archive has none.
        .bind(note.restorable_dated_at(Timestamp::now()))
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert note failed: {e}")))?;
    }

    // Insert tasks. An archive from before S5b may have said that a task
    // repeats, and which task scheduled which: neither is read any more
    // (`BackupData`), so each comes back as a one-time task, the rule
    // migration 053 applied. A task with no node is not a task any more
    // (S5c): it went in with the captures above.
    for task in &data.tasks {
        let Some(node_id) = task.node_id else {
            continue;
        };
        let status_str = task.status.as_str();
        let priority_str = task.priority.as_str();
        sqlx::query(
            r#"
            INSERT INTO node_tasks
                (id, node_id, owner_id, title, status, priority, focus_date, due_date,
                 sort_order, created_at, updated_at, completed_at, decision_since)
            VALUES ($1, $2, $3, $4, $5::task_status, $6::task_priority, $7, $8,
                    $9, $10, $11, $12, $13)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(task.id.0)
        .bind(node_id.0)
        .bind(&task.owner_id)
        .bind(&task.title)
        .bind(status_str)
        .bind(priority_str)
        .bind(task.focus_date)
        .bind(task.due_date)
        .bind(task.sort_order)
        .bind(task.created_at)
        .bind(task.updated_at)
        // Format 9 (S5a). An older archive has none, and none is made up.
        .bind(task.restorable_completed_at())
        // Format 28 (#467): on an Open task only. An older archive has none.
        .bind(task.restorable_decision_since())
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert task failed: {e}")))?;
    }

    // Insert which task waits for which (S5d, format 13; an older archive
    // has none). After the tasks: each link needs both of its tasks. The
    // table is empty here: its rows went with the tasks, which went with
    // the nodes. A loop is never inserted (`restorable_dependencies`).
    for link in restorable_dependencies(data).kept {
        sqlx::query(
            r#"
            INSERT INTO task_dependencies (task_id, depends_on_id, created_at)
            VALUES ($1, $2, $3)
            ON CONFLICT DO NOTHING
            "#,
        )
        .bind(link.task_id.0)
        .bind(link.depends_on_id.0)
        .bind(link.created_at)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert task dependency failed: {e}")))?;
    }

    // Insert attachment metadata rows: only those whose storage key is the
    // one the upload route makes for them (`attachment_key_fits`). The
    // preview counts the rest.
    let left_out = data.attachments_left_out();
    if left_out > 0 {
        tracing::warn!(
            left_out,
            "restore: attachments with a foreign storage key left out"
        );
    }
    for att in data
        .attachments
        .iter()
        .filter(|a| common::backup::attachment_key_fits(a))
    {
        sqlx::query(
            r#"
            INSERT INTO attachments
                (id, node_id, filename, content_type, size_bytes, s3_key, created_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(att.id.0)
        .bind(att.node_id.0)
        .bind(&att.filename)
        .bind(&att.content_type)
        .bind(att.size_bytes)
        .bind(&att.s3_key)
        .bind(att.created_at)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert attachment metadata failed: {e}")))?;
    }

    // ── Schema v2 entities ──────────────────────────────────────────────────

    // Insert node links: only web addresses, the rule a link is saved with
    // since 2026-11-10. An older or edited archive may hold `javascript:`,
    // which the page would put in an `href` (review of 2026-12-03).
    for link in data
        .node_links
        .iter()
        .filter(|l| common::node_link::is_web_url(&l.url))
    {
        sqlx::query(
            r#"
            INSERT INTO node_links (id, node_id, name, url, created_at)
            VALUES ($1, $2, $3, $4, $5)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(link.id.0)
        .bind(link.node_id.0)
        .bind(&link.name)
        .bind(&link.url)
        .bind(link.created_at)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert node_link failed: {e}")))?;
    }

    // Insert favorites.
    for fav in &data.favorites {
        sqlx::query(
            r#"
            INSERT INTO user_favorites (id, owner_id, node_id, url, label, position, created_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(fav.id.0)
        .bind(&fav.owner_id)
        .bind(fav.node_id.map(|n| n.0))
        .bind(&fav.url)
        .bind(&fav.label)
        .bind(fav.position)
        .bind(fav.created_at)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert favorite failed: {e}")))?;
    }

    // Insert permissions.
    for perm in &data.permissions {
        let role_str = perm.role.as_str();
        sqlx::query(
            r#"
            INSERT INTO permissions (id, node_id, subject_id, role, granted_by, created_at)
            VALUES ($1, $2, $3, $4::permission_role, $5, $6)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(perm.id.0)
        .bind(perm.node_id.0)
        .bind(&perm.subject_id)
        .bind(role_str)
        .bind(&perm.granted_by)
        .bind(perm.created_at)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert permission failed: {e}")))?;
    }
    // Every node's owner holds an Owner grant, whatever the archive holds
    // (migration 071's rule): rights are read from `permissions`, and an
    // archive without the row left its owner listed every node and refused
    // by every node route.
    sqlx::query(OWNER_GRANTS)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert owner grants failed: {e}")))?;

    // Insert node versions.
    for ver in &data.node_versions {
        sqlx::query(
            r#"
            INSERT INTO node_versions (id, node_id, body, created_by, created_at)
            VALUES ($1, $2, $3, $4, $5)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(ver.id.0)
        .bind(ver.node_id.0)
        .bind(&ver.body)
        .bind(&ver.created_by)
        .bind(ver.created_at)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert node_version failed: {e}")))?;
    }

    // Insert graph positions.
    for pos in &data.node_positions {
        sqlx::query(
            r#"
            INSERT INTO node_positions (node_id, x, y)
            VALUES ($1, $2, $3)
            ON CONFLICT (node_id) DO UPDATE SET x = EXCLUDED.x, y = EXCLUDED.y
            "#,
        )
        .bind(pos.node_id.0)
        .bind(pos.x)
        .bind(pos.y)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert node_position failed: {e}")))?;
    }

    // Insert people (#147), then their memberships (they need both the
    // node and the person rows). Owners are kept as stored, like nodes.
    //
    // S8a: the database refuses a person whose address another of the
    // account's people lists (migration 056). An archive may hold such
    // pairs, from before the rule, and a restore brings back what it
    // holds: so the rule is off for these inserts and no others. SET
    // LOCAL ends with this transaction; it is switched back right after
    // the loop so nothing later in the restore runs without the rule.
    set_restoring_people(&mut *conn, true).await?;
    for p in &data.people {
        // S11b: an archive is a file someone can edit. A birthday that is
        // no day is left out; it must not fail the restore on a CHECK.
        let born = repo::person::birthday_cols(p.restorable_birthday());
        sqlx::query(
            r#"
            INSERT INTO people
                (id, owner_id, display_name, company, position, emails, phones,
                 addresses, notes, created_at, updated_at,
                 birth_month, birth_day, birth_year)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
            ON CONFLICT (id) DO UPDATE
                SET display_name = EXCLUDED.display_name, company = EXCLUDED.company,
                    position = EXCLUDED.position, emails = EXCLUDED.emails,
                    phones = EXCLUDED.phones, addresses = EXCLUDED.addresses,
                    notes = EXCLUDED.notes, birth_month = EXCLUDED.birth_month,
                    birth_day = EXCLUDED.birth_day, birth_year = EXCLUDED.birth_year
            "#,
        )
        .bind(p.id.0)
        .bind(&p.owner_id)
        .bind(&p.display_name)
        .bind(&p.company)
        .bind(&p.position)
        .bind(sqlx::types::Json(&p.emails))
        .bind(sqlx::types::Json(&p.phones))
        .bind(sqlx::types::Json(&p.addresses))
        .bind(&p.notes)
        .bind(p.created_at)
        .bind(p.updated_at)
        .bind(born.0)
        .bind(born.1)
        .bind(born.2)
        .execute(&mut *conn)
        .await
        // Never include the row: it's someone's contact details.
        .map_err(|e| ApiError::Internal(format!("insert person failed: {e}")))?;
    }
    set_restoring_people(&mut *conn, false).await?;
    // A membership comes back only where the person belongs to the node's
    // owner: the only membership the API makes (a node's owner adds their
    // own person). An edited archive could otherwise put one account's
    // person on another's node (review of 2026-12-03).
    for m in &data.node_people {
        sqlx::query(
            r#"
            INSERT INTO node_people (id, node_id, person_id, role, note, created_at)
            SELECT $1, $2, $3, $4, $5, $6
            WHERE EXISTS (
                SELECT 1 FROM people p JOIN nodes n ON n.id = $2
                WHERE p.id = $3 AND p.owner_id = n.owner_id
            )
            ON CONFLICT DO NOTHING
            "#,
        )
        .bind(m.id.0)
        .bind(m.node_id.0)
        .bind(m.person_id.0)
        .bind(&m.role)
        .bind(&m.note)
        .bind(m.created_at)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert membership failed: {e}")))?;
    }
    // Ids of people merged into another (S8c), after the people. Only
    // the sound ones (`BackupData::restorable_aliases`); an older archive
    // has none, and the live ones went with the people deleted above.
    for alias in data.restorable_aliases() {
        sqlx::query(
            "INSERT INTO person_aliases (old_id, person_id, merged_at) VALUES ($1, $2, $3) \
             ON CONFLICT DO NOTHING",
        )
        .bind(alias.old_id.0)
        .bind(alias.person_id.0)
        .bind(alias.merged_at)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert alias failed: {e}")))?;
    }
    // Mentions of people in text (S9), after the people, the nodes and
    // the notes they hang on. Only rows the archive's own text and people
    // back up (`BackupData::restorable_mentions`).
    for m in data.restorable_mentions() {
        let (table, column, id) = match (m.node_id, m.note_id, m.task_id, m.brief_node_id) {
            (Some(node), None, None, None) => ("node_mentions", "node_id", node.0),
            (None, Some(note), None, None) => ("note_mentions", "note_id", note.0),
            (None, None, Some(task), None) => ("task_mentions", "task_id", task.0),
            // A Brief's rows go in after the Briefs, below.
            _ => continue,
        };
        // SECURITY: `table` and `column` are the two literals above.
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {table} ({column}, person_id) VALUES ($1, $2) ON CONFLICT DO NOTHING"
        )))
        .bind(id)
        .bind(m.person_id.0)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert mention failed: {e}")))?;
    }

    restore_account_settings(conn, data).await?;

    // Activity last (#208): every row needs its node. Deleting the nodes
    // above cascaded the old log away, so this brings History back.
    let restored_nodes: HashSet<Uuid> = data.nodes.iter().map(|n| n.id.0).collect();
    restore_activity(conn, &data.activity, &restored_nodes).await?;

    // Project Briefs (#282). A Brief whose node isn't in the archive is
    // skipped rather than failing the FK. A backup reads one snapshot now
    // (#281), so that can only be a hand-built or damaged archive.
    for b in data
        .briefs
        .iter()
        .filter(|b| restored_nodes.contains(&b.node_id.0))
    {
        sqlx::query(
            r#"
            INSERT INTO project_briefs
                (node_id, headline, pitch, points, author_id, stated_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            ON CONFLICT (node_id) DO UPDATE
                SET headline = EXCLUDED.headline, pitch = EXCLUDED.pitch,
                    points = EXCLUDED.points, author_id = EXCLUDED.author_id,
                    stated_at = EXCLUDED.stated_at, updated_at = EXCLUDED.updated_at
            "#,
        )
        .bind(b.node_id.0)
        .bind(&b.headline)
        .bind(&b.pitch)
        .bind(&b.points)
        .bind(&b.author_id)
        .bind(b.stated_at)
        .bind(b.updated_at)
        .execute(&mut *conn)
        .await
        // Never include the row: it's user content.
        .map_err(|e| ApiError::Internal(format!("insert brief failed: {e}")))?;
    }
    // A Brief's mentions (#426, slice 2), now that the Briefs are in.
    // Only rows `restorable_mentions` lets through: on a restored node
    // whose Brief's text holds the token.
    for m in data.restorable_mentions() {
        let (None, None, None, Some(node)) = (m.node_id, m.note_id, m.task_id, m.brief_node_id)
        else {
            continue;
        };
        sqlx::query(
            "INSERT INTO brief_mentions (node_id, person_id) VALUES ($1, $2) \
             ON CONFLICT DO NOTHING",
        )
        .bind(node.0)
        .bind(m.person_id.0)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("insert mention failed: {e}")))?;
    }

    // Focus (#282). An entry whose project isn't in the archive is skipped:
    // a live entry kept across an older archive, or a damaged one.
    for f in focus
        .iter()
        .filter(|f| restored_nodes.contains(&f.node_id.0))
    {
        sqlx::query(
            r#"
            INSERT INTO project_focus (subject_id, node_id, position, why_now, added_at)
            VALUES ($1, $2, $3, $4, $5)
            ON CONFLICT (subject_id, node_id) DO NOTHING
            "#,
        )
        .bind(&f.subject_id)
        .bind(f.node_id.0)
        .bind(f.position)
        .bind(&f.why_now)
        .bind(f.added_at)
        .execute(&mut *conn)
        .await
        // Never include the row: the why-line is private.
        .map_err(|e| ApiError::Internal(format!("insert focus failed: {e}")))?;
    }

    restore_events(&mut *conn, &events, &restored_nodes).await?;
    restore_event_people(&mut *conn, &event_people).await?;
    restore_companies(&mut *conn, data).await?;
    restore_company_links(&mut *conn, &links).await?;
    restore_company_accounts(&mut *conn, &accounts, data.company_accounts.is_some()).await?;
    restore_vaults(&mut *conn, data).await?;
    restore_task_waiting(&mut *conn, &task_waiting).await?;
    restore_debrief_links(&mut *conn, &debrief_links).await?;

    // Kept places (S13), last: their people, companies and tasks are all
    // back by now. Each comes back only where its vertex is there and, for
    // a person or a company, is the place's own account's. Any left from
    // before (a company an older archive did not replace) give way.
    sqlx::query("DELETE FROM graph_vertex_positions")
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("delete graph positions failed: {e}")))?;
    for p in vertex_positions.iter() {
        repo::graph::insert_restored_vertex_position_on(&mut *conn, &p.owner_id, &p.position)
            .await?;
    }

    // The archive's files are back under their old keys: keep them out of
    // the deletion queue (the drain also skips any key a row names).
    sqlx::query("DELETE FROM object_deletions d USING attachments a WHERE a.s3_key = d.s3_key")
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("unqueue restored files failed: {e}")))?;

    Ok(())
}

/// Replaces the accounts' own vaults (#417, part B; format 23) when the
/// archive carries them. An older archive has `None`, and the live ones
/// stay: nothing a restore replaces holds a vault.
///
/// SECURITY: only what `common::vault::restorable` lets through comes back
/// (an address the page must not open, or a slug that would take over a
/// preset's words, is left out), and the error never carries the
/// driver's detail, which can quote an address.
async fn restore_vaults(conn: &mut sqlx::PgConnection, data: &BackupData) -> Result<(), ApiError> {
    let Some(vaults) = &data.vault_providers else {
        return Ok(());
    };
    sqlx::query("DELETE FROM vault_providers")
        .execute(&mut *conn)
        .await
        .map_err(|_| ApiError::Internal("delete vaults failed".into()))?;
    for record in common::vault::restorable(vaults) {
        repo::vault::insert_restored_on(&mut *conn, &record).await?;
    }
    Ok(())
}

/// Replaces the companies registry (S10a, format 16) when the archive
/// carries one. An older archive has `None`, and the live companies stay:
/// no node holds a company, so nothing else in a restore touches them.
///
/// No table lock, unlike people: no rule compares one company with
/// another, so a save that lands while this runs is only a company kept
/// or an edit that finds its row gone.
///
/// SECURITY: each goes through `Company::restorable` (an address the
/// page must not link is left out), and the error never carries the
/// driver's detail, which can quote a row.
async fn restore_companies(
    conn: &mut sqlx::PgConnection,
    data: &BackupData,
) -> Result<(), ApiError> {
    let Some(companies) = &data.companies else {
        return Ok(());
    };
    sqlx::query("DELETE FROM companies")
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("delete companies failed: {e}")))?;
    for c in companies {
        // Cloned: the archive is borrowed, and what goes in is the
        // filtered copy.
        repo::company::insert_restored_on(&mut *conn, &c.clone().restorable()).await?;
    }
    Ok(())
}

/// Puts back the links between people and companies (S10b, format 17):
/// the archive's, or for an older archive the ones that were live. The
/// table is empty here, since the people were deleted. Only a link whose
/// two ends are there now, both of the link's own account, comes back
/// (`common::company_link::restorable`): the ends are read from the
/// database as the restore has left it, never taken from the archive's
/// word.
///
/// SECURITY: an archive is a file someone can edit. A link from one
/// account's person to another's company is left out here, and the
/// foreign keys of migration 060 would refuse it besides.
async fn restore_company_links(
    conn: &mut sqlx::PgConnection,
    links: &[common::company_link::LinkRecord],
) -> Result<(), ApiError> {
    use common::id::{CompanyId, PersonId};
    if links.is_empty() {
        return Ok(());
    }
    let people: std::collections::HashMap<PersonId, String> =
        sqlx::query_as::<_, (Uuid, String)>("SELECT id, owner_id FROM people")
            .fetch_all(&mut *conn)
            .await
            .map_err(|e| ApiError::Internal(format!("read restored people failed: {e}")))?
            .into_iter()
            .map(|(id, owner)| (PersonId(id), owner))
            .collect();
    let companies: std::collections::HashMap<CompanyId, String> =
        sqlx::query_as::<_, (Uuid, String)>("SELECT id, owner_id FROM companies")
            .fetch_all(&mut *conn)
            .await
            .map_err(|e| ApiError::Internal(format!("read restored companies failed: {e}")))?
            .into_iter()
            .map(|(id, owner)| (CompanyId(id), owner))
            .collect();
    for link in common::company_link::restorable(links, &people, &companies) {
        repo::company_link::insert_restored_on(&mut *conn, &link).await?;
    }
    Ok(())
}

/// Puts back the People events name (S11a), after the people and the
/// events. Every restore has emptied them by then: the people are
/// always replaced, and the rows go with them. Only a row whose event
/// is there now, of a person who is there and belongs to the row's own
/// account, comes back (`common::event::restorable_people`), read from
/// the database as the restore has left it.
///
/// SECURITY: an archive is a file someone can edit. A row that puts one
/// account's person under another account's name is left out here, and
/// refused by migration 063's foreign key besides.
async fn restore_event_people(
    conn: &mut sqlx::PgConnection,
    rows: &[common::event::EventPersonRecord],
) -> Result<(), ApiError> {
    use common::id::{EventId, PersonId};
    if rows.is_empty() {
        return Ok(());
    }
    let events: HashSet<EventId> = sqlx::query_scalar::<_, Uuid>("SELECT id FROM events")
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("read restored events failed: {e}")))?
        .into_iter()
        .map(EventId)
        .collect();
    let people: std::collections::HashMap<PersonId, String> =
        sqlx::query_as::<_, (Uuid, String)>("SELECT id, owner_id FROM people")
            .fetch_all(&mut *conn)
            .await
            .map_err(|e| ApiError::Internal(format!("read restored people failed: {e}")))?
            .into_iter()
            .map(|(id, owner)| (PersonId(id), owner))
            .collect();
    for row in common::event::restorable_people(rows, &events, &people) {
        repo::event::insert_restored_person_on(&mut *conn, &row).await?;
    }
    Ok(())
}

/// Sets which note debriefs which call (#460), after the notes and the
/// events: what `common::debrief::restorable_links` lets through, read
/// against the database as the restore has left it (the event on the
/// note's own node).
async fn restore_debrief_links(
    conn: &mut sqlx::PgConnection,
    links: &[common::debrief::DebriefLink],
) -> Result<(), ApiError> {
    use common::id::{EventId, NodeId, NoteId};
    let failed = |what: &'static str| {
        move |e: sqlx::Error| ApiError::Internal(format!("{what} failed: {e}"))
    };
    if links.is_empty() {
        return Ok(());
    }
    let notes: std::collections::HashMap<NoteId, NodeId> = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT id, node_id FROM node_notes WHERE deleted_at IS NULL",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(failed("read restored notes"))?
    .into_iter()
    .map(|(n, node)| (NoteId(n), NodeId(node)))
    .collect();
    let events: std::collections::HashMap<EventId, NodeId> = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT id, node_id FROM events WHERE node_id IS NOT NULL",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(failed("read restored events"))?
    .into_iter()
    .map(|(e, node)| (EventId(e), NodeId(node)))
    .collect();
    // The link is no change to the note: its `updated_at` stays the
    // archive's. On for these statements only, in this transaction.
    let keep = |on: &'static str| {
        sqlx::query("SELECT set_config('ember.keep_updated_at', $1, true)").bind(on)
    };
    keep("on")
        .execute(&mut *conn)
        .await
        .map_err(failed("keep the notes' dates"))?;
    for l in common::debrief::restorable_links(links, &notes, &events) {
        sqlx::query("UPDATE node_notes SET debrief_of = $2 WHERE id = $1")
            .bind(l.note_id.0)
            .bind(l.event_id.0)
            .execute(&mut *conn)
            .await
            .map_err(failed("link a restored note to its call"))?;
    }
    keep("off")
        .execute(&mut *conn)
        .await
        .map_err(failed("keep the notes' dates"))?;
    Ok(())
}

/// Puts back who each Waiting task waits on (#455), after the tasks,
/// the people and the companies: what `common::task_waiting::restorable`
/// lets through, read against the database as the restore has left it.
///
/// SECURITY: an archive is a file someone can edit. A party of another
/// account than the row's is dropped here (the day stays), and refused by
/// migration 078's keys besides.
async fn restore_task_waiting(
    conn: &mut sqlx::PgConnection,
    rows: &[common::task_waiting::WaitingRecord],
) -> Result<(), ApiError> {
    use common::id::{CompanyId, PersonId, TaskId};
    let failed = |what: &'static str| {
        move |e: sqlx::Error| ApiError::Internal(format!("{what} failed: {e}"))
    };
    sqlx::query("DELETE FROM task_waiting")
        .execute(&mut *conn)
        .await
        .map_err(failed("delete task waiting"))?;
    if rows.is_empty() {
        return Ok(());
    }
    let tasks: HashSet<TaskId> = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM node_tasks WHERE status = 'waiting' AND deleted_at IS NULL",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(failed("read restored tasks"))?
    .into_iter()
    .map(TaskId)
    .collect();
    let owned = |sql: &'static str| sqlx::query_as::<_, (Uuid, String)>(sql);
    let people: std::collections::HashMap<PersonId, String> =
        owned("SELECT id, owner_id FROM people")
            .fetch_all(&mut *conn)
            .await
            .map_err(failed("read restored people"))?
            .into_iter()
            .map(|(id, o)| (PersonId(id), o))
            .collect();
    let companies: std::collections::HashMap<CompanyId, String> =
        owned("SELECT id, owner_id FROM companies")
            .fetch_all(&mut *conn)
            .await
            .map_err(failed("read restored companies"))?
            .into_iter()
            .map(|(id, o)| (CompanyId(id), o))
            .collect();
    for r in common::task_waiting::restorable(rows, &tasks, &people, &companies) {
        // The error names the statement, never the row.
        sqlx::query(
            "INSERT INTO task_waiting (task_id, since, owner_id, person_id, company_id) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(r.task_id.0)
        .bind(r.since)
        .bind(&r.owner_id)
        .bind(r.person_id.map(|p| p.0))
        .bind(r.company_id.map(|c| c.0))
        .execute(&mut *conn)
        .await
        .map_err(failed("insert task waiting"))?;
    }
    Ok(())
}

/// Replace every event with `events` (S11a): the archive's, or the live
/// ones read before the nodes went, when the archive is from before
/// events. The nodes' cascade has taken those on nodes; this takes the
/// rest, which hang on nothing, and puts back what
/// `common::event::restorable` lets through.
async fn restore_events(
    conn: &mut sqlx::PgConnection,
    events: &[common::event::Event],
    restored_nodes: &HashSet<Uuid>,
) -> Result<(), ApiError> {
    sqlx::query("DELETE FROM events")
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::Internal(format!("delete events failed: {e}")))?;
    let nodes: HashSet<common::id::NodeId> = restored_nodes
        .iter()
        .map(|id| common::id::NodeId(*id))
        .collect();
    for event in common::event::restorable(events, &nodes) {
        // The repo's error names the statement, never the row.
        repo::event::insert_restored_on(&mut *conn, &event).await?;
    }
    Ok(())
}

/// Puts the account numbers back (S10c), after the companies. `replace`
/// is whether the archive carries them: then the live ones go first.
/// Otherwise the list is the live ones as they were before the restore,
/// and those whose company was not replaced are still there (the insert
/// leaves them alone).
///
/// Only a number on a company that is there now, of the record's own
/// account, comes back (`common::company_account::restorable`): the
/// companies are read from the database as the restore has left it.
///
/// SECURITY: the bytes are ciphertext and are stored as they are; nothing
/// here has or needs the data key. An archive is a file someone can
/// edit: bytes sealed for another row or account are refused by the key
/// when they are opened, and a record on another account's company is
/// left out here and refused by migration 061's foreign key besides.
async fn restore_company_accounts(
    conn: &mut sqlx::PgConnection,
    accounts: &[common::company_account::AccountRecord],
    replace: bool,
) -> Result<(), ApiError> {
    use common::id::CompanyId;
    if replace {
        sqlx::query("DELETE FROM company_accounts")
            .execute(&mut *conn)
            .await
            .map_err(|e| ApiError::Internal(format!("delete account numbers failed: {e}")))?;
    }
    if accounts.is_empty() {
        return Ok(());
    }
    let companies: std::collections::HashMap<CompanyId, String> =
        sqlx::query_as::<_, (Uuid, String)>("SELECT id, owner_id FROM companies")
            .fetch_all(&mut *conn)
            .await
            .map_err(|e| ApiError::Internal(format!("read restored companies failed: {e}")))?
            .into_iter()
            .map(|(id, owner)| (CompanyId(id), owner))
            .collect();
    for record in common::company_account::restorable(accounts, &companies) {
        repo::company_account::insert_restored_on(&mut *conn, &record).await?;
    }
    Ok(())
}

/// Replaces what an account keeps outside its nodes: templates, saved
/// searches, editor prefs and webhooks (format 5, #281). Each list is
/// replaced only when the archive carries it. An older archive has `None`,
/// and the live rows stay, as they did before backups held them.
async fn restore_account_settings(
    conn: &mut sqlx::PgConnection,
    data: &BackupData,
) -> Result<(), ApiError> {
    if let Some(templates) = &data.node_templates {
        sqlx::query("DELETE FROM node_templates")
            .execute(&mut *conn)
            .await
            .map_err(|e| ApiError::Internal(format!("delete templates failed: {e}")))?;
        for t in templates {
            sqlx::query(
                r#"
                INSERT INTO node_templates
                    (id, name, description, node_type, body, is_default, created_by,
                     created_at, updated_at)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                "#,
            )
            .bind(t.id.0)
            .bind(&t.name)
            .bind(&t.description)
            .bind(t.node_type.as_str())
            .bind(&t.body)
            .bind(t.is_default)
            .bind(&t.created_by)
            .bind(t.created_at)
            .bind(t.updated_at)
            .execute(&mut *conn)
            .await
            .map_err(|e| ApiError::Internal(format!("insert template failed: {e}")))?;
        }
    }

    if let Some(presets) = &data.search_presets {
        sqlx::query("DELETE FROM search_presets")
            .execute(&mut *conn)
            .await
            .map_err(|e| ApiError::Internal(format!("delete search presets failed: {e}")))?;
        for p in presets {
            sqlx::query(
                r#"
                INSERT INTO search_presets
                    (id, owner_id, name, query, fuzzy, published_only, tag_ids, tag_op,
                     created_at)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                "#,
            )
            .bind(p.id.0)
            .bind(&p.owner_id)
            .bind(&p.name)
            .bind(&p.query)
            .bind(p.fuzzy)
            .bind(p.published_only)
            .bind(&p.tag_ids)
            .bind(&p.tag_op)
            .bind(p.created_at)
            .execute(&mut *conn)
            .await
            .map_err(|e| ApiError::Internal(format!("insert search preset failed: {e}")))?;
        }
    }

    if let Some(prefs) = &data.editor_prefs {
        sqlx::query("DELETE FROM editor_prefs")
            .execute(&mut *conn)
            .await
            .map_err(|e| ApiError::Internal(format!("delete editor prefs failed: {e}")))?;
        for p in prefs {
            sqlx::query(
                "INSERT INTO editor_prefs (owner_id, entity_kind, entity_id, height, collapsed) \
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(&p.owner_id)
            .bind(&p.entity_kind)
            .bind(p.entity_id)
            .bind(p.height)
            .bind(p.collapsed)
            .execute(&mut *conn)
            .await
            .map_err(|e| ApiError::Internal(format!("insert editor pref failed: {e}")))?;
        }
    }

    if let Some(webhooks) = &data.webhooks {
        // An archive holds neither a webhook's address nor its secret
        // (`BackupWebhook`). A webhook that is still here, under the same
        // id and owner, keeps its own; the rest come back switched off.
        // SECURITY: these never leave this function, and never reach a log.
        let live: std::collections::HashMap<Uuid, (String, String, Option<String>)> =
            sqlx::query_as::<_, (Uuid, String, String, Option<String>)>(
                "DELETE FROM webhooks RETURNING id, owner_id, url, secret",
            )
            .fetch_all(&mut *conn)
            .await
            .map_err(|_| ApiError::Internal("delete webhooks failed".to_string()))?
            .into_iter()
            .map(|(id, owner, url, secret)| (id, (owner, url, secret)))
            .collect();
        for w in webhooks {
            let kept = live
                .get(&w.id.0)
                .filter(|(owner, ..)| *owner == w.owner_id && w.url.is_none());
            let (url, secret, active) = match (kept, &w.url) {
                (Some((_, url, secret)), _) => (
                    url.as_str(),
                    secret.as_deref(),
                    w.restored_active_over_live(secret.is_some()),
                ),
                // An older archive's own address; it never held a secret.
                // Only one the create route would take (review of
                // 2026-12-03): an edited archive is no way round it.
                (None, Some(url)) if crate::routes::webhooks::restorable_address(url) => {
                    (url.as_str(), None, w.restored_active())
                }
                // No address, or one refused above: switched off until its
                // owner enters one.
                (None, _) => (common::backup::WEBHOOK_URL_NOT_IN_BACKUP, None, false),
            };
            sqlx::query(
                r#"
                INSERT INTO webhooks
                    (id, owner_id, url, secret, events, is_active, created_at, updated_at)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                "#,
            )
            .bind(w.id.0)
            .bind(&w.owner_id)
            .bind(url)
            .bind(secret)
            .bind(&w.events)
            .bind(active)
            .bind(w.created_at)
            .bind(w.updated_at)
            .execute(&mut *conn)
            .await
            // Never the row or the driver's message: an address can carry
            // a token, and a failed statement may quote its values.
            .map_err(|_| ApiError::Internal("insert webhook failed".to_string()))?;
        }
    }
    Ok(())
}

/// Re-inserts a backup's activity rows in one statement (the log only
/// grows, so it's batched rather than one INSERT per row). Rows whose node
/// isn't being restored are skipped: until format 5 a backup read each table
/// in its own query, so a node created mid-backup could leave activity
/// behind without its node, and that row would fail the FK and abort the
/// whole restore. Actions are inserted verbatim, known to this build or not.
/// Returns how many rows were inserted.
pub(crate) async fn restore_activity(
    conn: &mut sqlx::PgConnection,
    records: &[ActivityRecord],
    restored_nodes: &HashSet<Uuid>,
) -> Result<u64, ApiError> {
    let kept: Vec<&ActivityRecord> = records
        .iter()
        .filter(|r| restored_nodes.contains(&r.node_id.0))
        .collect();
    let skipped = records.len() - kept.len();
    if skipped > 0 {
        tracing::warn!(
            skipped,
            "restore: skipping activity rows whose node is not in the backup"
        );
    }
    if kept.is_empty() {
        return Ok(0);
    }
    let ids: Vec<Uuid> = kept.iter().map(|r| r.id.0).collect();
    let node_ids: Vec<Uuid> = kept.iter().map(|r| r.node_id.0).collect();
    let subjects: Vec<&str> = kept.iter().map(|r| r.subject_id.as_str()).collect();
    let actions: Vec<&str> = kept.iter().map(|r| r.action.as_str()).collect();
    let metadata: Vec<&serde_json::Value> = kept.iter().map(|r| &r.metadata).collect();
    let created: Vec<Timestamp> = kept.iter().map(|r| r.created_at).collect();
    let done = sqlx::query(
        r#"
        INSERT INTO activity_log (id, node_id, subject_id, action, metadata, created_at)
        SELECT * FROM UNNEST($1::uuid[], $2::uuid[], $3::text[], $4::text[], $5::jsonb[],
                             $6::timestamptz[])
        ON CONFLICT (id) DO NOTHING
        "#,
    )
    .bind(&ids)
    .bind(&node_ids)
    .bind(&subjects)
    .bind(&actions)
    .bind(&metadata)
    .bind(&created)
    .execute(&mut *conn)
    .await
    .map_err(|e| ApiError::Internal(format!("insert activity failed: {e}")))?;
    Ok(done.rows_affected())
}

// ── Archive parsing helpers ────────────────────────────────────────────────────

fn extract_manifest(archive_bytes: &[u8]) -> Result<BackupManifest, ApiError> {
    serde_json::from_slice(&read_entry(archive_bytes, "manifest.json")?)
        .map_err(|e| ApiError::Internal(format!("parse manifest.json failed: {e}")))
}

/// Parse only `data.json`, for the restore preview: attachment entries are
/// skipped unread, so a preview never holds their bytes.
fn extract_data(archive_bytes: &[u8]) -> Result<BackupData, ApiError> {
    serde_json::from_slice(&read_entry(archive_bytes, "data.json")?)
        .map_err(|e| ApiError::Internal(parse_error(&e)))
}

/// Decompression-bomb guard: the most one archive entry may expand to.
const MAX_ENTRY_BYTES: u64 = 512 * 1024 * 1024; // 512 MiB per file

/// The bytes of the first entry called `name`, read with the per-entry
/// bound; every other entry is skipped unread.
fn read_entry(archive_bytes: &[u8], name: &str) -> Result<Vec<u8>, ApiError> {
    use flate2::read::GzDecoder;
    use std::io::Read;

    let mut archive = tar::Archive::new(GzDecoder::new(archive_bytes));
    let entries = archive
        .entries()
        .map_err(|e| ApiError::Internal(format!("read archive entries failed: {e}")))?;
    for entry in entries {
        let mut entry =
            entry.map_err(|e| ApiError::Internal(format!("read archive entry failed: {e}")))?;
        let matches = entry
            .path()
            .map_err(|e| ApiError::Internal(format!("archive entry path failed: {e}")))?
            .as_os_str()
            == name;
        if !matches {
            continue;
        }
        let mut buf = Vec::new();
        (&mut entry)
            .take(MAX_ENTRY_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| ApiError::Internal(format!("read {name} failed: {e}")))?;
        if buf.len() as u64 > MAX_ENTRY_BYTES {
            return Err(ApiError::Validation(
                "backup archive entry exceeds the size limit".to_string(),
            ));
        }
        return Ok(buf);
    }
    Err(ApiError::Internal(format!(
        "{name} not found in backup archive"
    )))
}

/// Parse the archive and return (manifest, data, attachment_files).
/// `attachment_files` is a Vec of (archive_path, raw_bytes).
#[allow(clippy::type_complexity)]
fn extract_full(
    archive_bytes: &[u8],
) -> Result<(BackupManifest, BackupData, Vec<(String, Vec<u8>)>), ApiError> {
    use flate2::read::GzDecoder;
    use std::io::Read;

    // Decompression-bomb guards: bound per-entry and cumulative extracted size
    // so a malicious/corrupted archive can't OOM the API during restore.
    const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB total

    let gz = GzDecoder::new(archive_bytes);
    let mut archive = tar::Archive::new(gz);
    let entries = archive
        .entries()
        .map_err(|e| ApiError::Internal(format!("read archive entries failed: {e}")))?;

    let mut manifest_bytes: Option<Vec<u8>> = None;
    let mut data_bytes: Option<Vec<u8>> = None;
    let mut attachment_files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut total_bytes: u64 = 0;

    for entry in entries {
        let mut entry =
            entry.map_err(|e| ApiError::Internal(format!("read archive entry failed: {e}")))?;
        let path = entry
            .path()
            .map_err(|e| ApiError::Internal(format!("archive entry path failed: {e}")))?
            .to_string_lossy()
            .to_string();

        // Read at most MAX_ENTRY_BYTES + 1 so an oversized entry is detected
        // without materialising the whole thing.
        let mut buf = Vec::new();
        (&mut entry)
            .take(MAX_ENTRY_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| ApiError::Internal(format!("read entry '{path}' failed: {e}")))?;
        if buf.len() as u64 > MAX_ENTRY_BYTES {
            return Err(ApiError::Validation(
                "backup archive entry exceeds the size limit".to_string(),
            ));
        }
        total_bytes = total_bytes.saturating_add(buf.len() as u64);
        if total_bytes > MAX_TOTAL_BYTES {
            return Err(ApiError::Validation(
                "backup archive exceeds the total size limit".to_string(),
            ));
        }

        if path == "manifest.json" {
            manifest_bytes = Some(buf);
        } else if path == "data.json" {
            data_bytes = Some(buf);
        } else if path.starts_with("attachments/") {
            // Reject path traversal before the key is ever used as an S3 key.
            if path.contains("..") {
                return Err(ApiError::Validation(
                    "backup archive contains an invalid path".to_string(),
                ));
            }
            attachment_files.push((path, buf));
        }
    }

    let manifest: BackupManifest = serde_json::from_slice(
        &manifest_bytes
            .ok_or_else(|| ApiError::Internal("manifest.json missing from archive".to_string()))?,
    )
    .map_err(|e| ApiError::Internal(format!("parse manifest.json failed: {e}")))?;

    let data: BackupData = serde_json::from_slice(
        &data_bytes
            .ok_or_else(|| ApiError::Internal("data.json missing from archive".to_string()))?,
    )
    .map_err(|e| ApiError::Internal(parse_error(&e)))?;

    Ok((manifest, data, attachment_files))
}

// ── Type-conversion helpers (duplicated from repo to avoid pub re-export) ──────

// Suppress unused import warning — NodeId is used in type annotation context via the trait.
const _: fn() = || {
    let _: NodeId = NodeId(Uuid::nil());
};

#[cfg(test)]
mod tests {
    use super::*;
    use common::node::{Node, NodeStatus, NodeType};

    fn node(node_type: NodeType, body: &str, project_status: Option<&str>) -> Node {
        Node {
            id: NodeId(Uuid::new_v4()),
            owner_id: "o".into(),
            node_type,
            title: "t".into(),
            slug: "t".into(),
            body: Some(body.into()),
            metadata: serde_json::json!({}),
            status: NodeStatus::Draft,
            project_status: project_status.map(str::to_string),
            project_state: None,
            project_state_at: None,
            tags: vec![],
            pinned: false,
            created_at: Timestamp::now(),
            updated_at: Timestamp::now(),
            edge_count: 0,
        }
    }

    #[test]
    fn an_old_backups_project_status_moves_out_of_the_body() {
        let n = node(
            NodeType::Project,
            "## Status\n\n- Active\n\n## Goals\n",
            None,
        );
        assert_eq!(
            restored_project_status(&n),
            (Some("## Goals\n".into()), Some("Active".into()))
        );
    }

    #[test]
    fn a_new_backups_status_is_kept_and_an_invalid_one_dropped() {
        let body = "## Status\n\n- Active\n";
        let n = node(NodeType::Project, body, Some("Done"));
        assert_eq!(
            restored_project_status(&n),
            (Some(body.into()), Some("Done".into()))
        );
        let bad = node(NodeType::Project, body, Some(&"x".repeat(41)));
        assert_eq!(restored_project_status(&bad), (Some(body.into()), None));
    }

    #[test]
    fn other_types_are_restored_as_they_were() {
        let n = node(NodeType::Article, "## Status\n\nActive\n", None);
        assert_eq!(
            restored_project_status(&n),
            (Some("## Status\n\nActive\n".into()), None)
        );
    }

    #[test]
    fn a_format_3_preview_counts_nodeless_notes_as_captures() {
        let at = Timestamp::now();
        let note = |n: u128, node: Option<u128>| BackupNote {
            id: common::id::NoteId(Uuid::from_u128(n)),
            node_id: node.map(|m| common::id::NodeId(Uuid::from_u128(m))),
            owner_id: "alice".into(),
            body: "an idea".into(),
            color: "default".into(),
            created_at: at,
            updated_at: at,
            edited_at: None,
            dated_at: None,
        };
        let counts = EntityCounts {
            nodes: 1,
            edges: 0,
            tags: 0,
            notes: 3,
            tasks: 0,
            attachments: 0,
            people: 0,
            activity: 0,
            captures: 0,
            companies: 0,
        };
        let notes = [note(1, None), note(2, Some(9)), note(3, None)];
        let out = counts_as_restored(counts.clone(), &notes, &[]);
        assert_eq!((out.notes, out.captures), (1, 2));
        // Format 4: every note has a node, nothing moves.
        let out = counts_as_restored(counts, &notes[1..2], &[]);
        assert_eq!((out.notes, out.captures), (3, 0));
    }

    fn task(n: u128, node: Option<u128>) -> common::backup::BackupTask {
        let at = Timestamp::now();
        common::backup::BackupTask {
            id: common::id::TaskId(Uuid::from_u128(n)),
            node_id: node.map(|m| NodeId(Uuid::from_u128(m))),
            owner_id: "alice".into(),
            title: "call the bank".into(),
            status: common::task::TaskStatus::Open,
            priority: common::task::TaskPriority::Medium,
            focus_date: None,
            due_date: None,
            sort_order: 0,
            created_at: at,
            updated_at: at,
            completed_at: None,
            decision_since: None,
        }
    }

    /// S5c: a task with no Project in an archive comes back as a capture
    /// (`capture::from_nodeless_task`), so the preview counts it there and
    /// says so.
    #[test]
    fn a_preview_counts_tasks_with_no_project_as_captures_and_says_so() {
        let counts = EntityCounts {
            nodes: 1,
            edges: 0,
            tags: 0,
            notes: 0,
            tasks: 3,
            attachments: 0,
            people: 0,
            activity: 0,
            captures: 4,
            companies: 0,
        };
        let tasks = [task(1, None), task(2, Some(9)), task(3, None)];
        let out = counts_as_restored(counts.clone(), &[], &tasks);
        assert_eq!((out.tasks, out.captures), (1, 6));
        let warning = loose_tasks_warning(&tasks).expect("two have no Project");
        assert!(warning.starts_with("2 task(s)"), "{warning}");
        assert!(warning.contains("captures"), "{warning}");
        assert!(!warning.contains("call the bank"), "counts only: {warning}");

        // Every task on a node: nothing moves, nothing is said.
        let out = counts_as_restored(counts, &[], &tasks[1..2]);
        assert_eq!((out.tasks, out.captures), (3, 4));
        assert_eq!(loose_tasks_warning(&tasks[1..2]), None);
    }

    #[test]
    fn the_preview_warns_when_a_backup_has_no_activity_history() {
        let mut counts = EntityCounts {
            nodes: 3,
            edges: 0,
            tags: 0,
            notes: 0,
            tasks: 0,
            attachments: 0,
            people: 0,
            activity: 0,
            captures: 0,
            companies: 0,
        };
        assert!(
            activity_warning(&counts).is_some_and(|w| w.contains("Activity")),
            "an archive without the log warns"
        );
        counts.activity = 12;
        assert_eq!(activity_warning(&counts), None, "one with it doesn't");
    }

    #[test]
    fn folded_pairs_and_homes_are_counted_not_named() {
        let edge = |n: u128, s: u128, t: u128, edge_type: &str| {
            serde_json::json!({
                "id": Uuid::from_u128(n), "source_id": Uuid::from_u128(s),
                "target_id": Uuid::from_u128(t), "edge_type": edge_type,
                "label": null, "created_at": "2026-01-01T00:00:00Z",
            })
        };
        let data = |edges: Vec<serde_json::Value>| -> BackupData {
            serde_json::from_value(serde_json::json!({
                "nodes": [], "edges": edges, "tags": [], "notes": [],
                "tasks": [], "attachments": [],
            }))
            .expect("backup data")
        };
        assert!(folded_links_warnings(&data(vec![edge(1, 7, 8, "related_to")])).is_empty());
        assert_eq!(
            folded_links_warnings(&data(vec![
                edge(1, 7, 8, "related_to"),
                edge(2, 8, 7, "related_to"),
                edge(3, 5, 9, "contains"),
                edge(4, 6, 9, "contains"),
                edge(5, 7, 9, "contains"),
            ])),
            vec![
                "1 related link in this backup is stored both ways; \
                 each pair is restored as one link."
                    .to_string(),
                "2 home links in this backup would give a node a second home; \
                 each node keeps its oldest home."
                    .to_string(),
            ]
        );
    }

    /// S10a: an archive from before format 16 holds no companies, and a
    /// restore of it leaves the live ones alone. The preview says so; for
    /// an archive that carries the list, even an empty one, it says nothing.
    #[test]
    fn the_preview_says_when_a_backup_is_from_before_companies() {
        let data = |extra: serde_json::Value| -> BackupData {
            let mut json = serde_json::json!({
                "nodes": [], "edges": [], "tags": [], "notes": [],
                "tasks": [], "attachments": [],
            });
            if !extra.is_null() {
                json["companies"] = extra;
            }
            serde_json::from_value(json).expect("backup data")
        };
        let said = warnings_about(&data(serde_json::Value::Null), &[]);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("stay as they are"), "{said:?}");
        // S10b: companies and no links is format 16. The links made since
        // are kept where they fit, and the preview says that instead.
        let said = warnings_about(&data(serde_json::json!([])), &[]);
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].contains("linked to Companies"), "{said:?}");
        assert!(said[1].contains("account numbers"), "{said:?}");
        // Format 17 carries both lists, even empty: nothing is said.
        let mut current = data(serde_json::json!([]));
        current.person_companies = Some(Vec::new());
        // Formats 16 and 17 hold no account numbers: the preview says the
        // ones here now are kept.
        let said = warnings_about(&current, &[]);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("account numbers"), "{said:?}");
        // Format 18 carries all three lists, even empty: nothing is said.
        current.company_accounts = Some(Vec::new());
        assert!(warnings_about(&current, &[]).is_empty());
    }

    /// S8a (§7.1): an archive may hold people who share an address, from
    /// before the rule. The preview says how many, and nothing else:
    /// SECURITY: no name and no address.
    #[test]
    fn the_preview_counts_people_who_share_an_address_and_names_none() {
        let person = |n: u128, owner: &str, name: &str, emails: &[&str]| {
            serde_json::json!({
                "id": Uuid::from_u128(n), "owner_id": owner, "display_name": name,
                "company": null, "position": null, "phones": [], "addresses": [], "notes": null,
                "emails": emails.iter().map(|e| serde_json::json!({ "value": e })).collect::<Vec<_>>(),
                "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
            })
        };
        let data = |people: Vec<serde_json::Value>| -> BackupData {
            serde_json::from_value(serde_json::json!({
                "nodes": [], "edges": [], "tags": [], "notes": [],
                "tasks": [], "attachments": [], "people": people,
                "companies": [], "person_companies": [],
                "company_accounts": [],
            }))
            .expect("backup data")
        };
        // Nobody shares: nothing is said.
        let apart = data(vec![
            person(1, "a", "Ada", &["ada@example.com"]),
            person(2, "b", "Bea", &["ada@example.com"]),
        ]);
        assert!(
            warnings_about(&apart, &[]).is_empty(),
            "{:?}",
            warnings_about(&apart, &[])
        );
        // Two of one account do: the preview, as a whole, says so.
        let pair = data(vec![
            person(1, "a", "Ada Lovelace", &["ada@example.com"]),
            person(2, "a", "A. L.", &[" ADA@example.com"]),
            person(3, "a", "Charles", &["cb@example.com"]),
        ]);
        let said = warnings_about(&pair, &[]);
        assert_eq!(
            said,
            vec![
                "2 people in this backup share an email address with another person. They \
                 will come back as they are, and Data health will list them."
                    .to_string()
            ]
        );
        assert!(
            !said[0].contains('@') && !said[0].contains("Ada"),
            "{said:?}"
        );
    }

    #[test]
    fn the_edge_rules_warning_carries_rule_names_and_counts_only() {
        use common::data_health::RuleId;
        assert_eq!(rules_warning(&[]), None, "a clean graph says nothing");
        let w = rules_warning(&[(RuleId::DependsOnArea, 2), (RuleId::ContainsCycle, 1)])
            .expect("a warning");
        assert_eq!(
            w,
            format!(
                "Some links in this backup break the data model: {} (2), {} (1). \
                 They are restored as they are, and the Data health page lists them.",
                RuleId::DependsOnArea.title(),
                RuleId::ContainsCycle.title()
            )
        );
    }

    #[test]
    fn only_this_releases_backup_format_restores() {
        let manifest = |v: u32| BackupManifest {
            schema_version: v,
            created_at: Timestamp::now(),
            created_by: "admin".into(),
            entity_counts: EntityCounts {
                nodes: 0,
                edges: 0,
                tags: 0,
                notes: 0,
                tasks: 0,
                attachments: 0,
                people: 0,
                activity: 0,
                captures: 0,
                companies: 0,
            },
        };
        assert!(check_format(&manifest(common::backup::SCHEMA_VERSION)).is_ok());
        let old = check_format(&manifest(2));
        assert!(
            matches!(&old, Err(ApiError::Validation(m)) if m.contains("older version") && m.contains("format 2")),
            "got {old:?}"
        );
        assert!(
            matches!(check_format(&manifest(common::backup::SCHEMA_VERSION + 1)), Err(ApiError::Validation(m)) if m.contains("newer"))
        );
        // The formats before the attachment paths changed still restore.
        assert!(check_format(&manifest(3)).is_ok() && check_format(&manifest(4)).is_ok());
    }

    /// An object store in memory.
    #[derive(Default)]
    struct MemStore(std::sync::Mutex<std::collections::HashMap<String, Bytes>>);

    impl MemStore {
        fn holding(files: &[(&str, &[u8])]) -> Self {
            let store = Self::default();
            for (key, bytes) in files {
                store
                    .0
                    .lock()
                    .unwrap()
                    .insert((*key).to_string(), Bytes::copy_from_slice(bytes));
            }
            store
        }

        fn at(&self, key: &str) -> Option<Bytes> {
            self.0.lock().unwrap().get(key).cloned()
        }
    }

    #[async_trait::async_trait]
    impl ObjectStore for MemStore {
        async fn put(
            &self,
            key: &str,
            data: Bytes,
            _content_type: &str,
        ) -> Result<(), common::EmberTroveError> {
            self.0.lock().unwrap().insert(key.to_string(), data);
            Ok(())
        }
        async fn get(&self, key: &str) -> Result<Bytes, common::EmberTroveError> {
            self.at(key)
                .ok_or_else(|| common::EmberTroveError::NotFound("no such object".into()))
        }
        async fn delete(&self, key: &str) -> Result<(), common::EmberTroveError> {
            self.0.lock().unwrap().remove(key);
            Ok(())
        }
        async fn presigned_url(
            &self,
            _key: &str,
            _expires_secs: u32,
        ) -> Result<String, common::EmberTroveError> {
            Err(common::EmberTroveError::Internal("not in tests".into()))
        }
    }

    fn manifest_at(schema_version: u32) -> BackupManifest {
        BackupManifest {
            schema_version,
            created_at: Timestamp::now(),
            created_by: "admin".into(),
            entity_counts: EntityCounts {
                nodes: 0,
                edges: 0,
                tags: 0,
                notes: 0,
                tasks: 0,
                attachments: 2,
                people: 0,
                activity: 0,
                captures: 0,
                companies: 0,
            },
        }
    }

    /// Two attachments on one node with the same file name, as two pasted
    /// images are, each under its own key.
    fn two_with_one_name(sizes: (i64, i64)) -> Vec<Attachment> {
        let node = Uuid::new_v4();
        [
            (format!("{node}/{}/image.png", Uuid::new_v4()), sizes.0),
            (format!("{node}/{}/image.png", Uuid::new_v4()), sizes.1),
        ]
        .into_iter()
        .map(|(key, size)| Attachment {
            id: common::id::AttachmentId(Uuid::new_v4()),
            node_id: NodeId(node),
            filename: "image.png".into(),
            content_type: "image/png".into(),
            size_bytes: size,
            s3_key: key,
            created_at: Timestamp::now(),
        })
        .collect()
    }

    #[tokio::test]
    async fn two_files_with_one_name_come_back_under_their_own_keys() {
        // #281: restore sent both entries to the first attachment's key, so
        // that key ended up with the second file and the second key with none.
        let attachments = two_with_one_name((5, 7));
        let (first, second) = (attachments[0].s3_key.clone(), attachments[1].s3_key.clone());
        let live = MemStore::holding(&[(first.as_str(), b"first"), (second.as_str(), b"second!")]);
        let data = BackupData {
            attachments,
            ..BackupData::default()
        };
        let archive = build_archive(&manifest_at(common::backup::SCHEMA_VERSION), &data, &live)
            .await
            .expect("archive");

        let (_, read, files) = extract_full(&archive).expect("reads back");
        assert_eq!(files.len(), 2, "one entry per attachment");
        assert_ne!(files[0].0, files[1].0, "each under its own path");
        assert!(
            files.iter().all(|(path, _)| !path.contains("image.png")),
            "no file name in an archive path"
        );

        let restored = MemStore::default();
        let uploaded = upload_restored_files(&restored, &read.attachments, &files).await;
        assert_eq!(uploaded, 2);
        assert_eq!(restored.at(&first).as_deref(), Some(&b"first"[..]));
        assert_eq!(restored.at(&second).as_deref(), Some(&b"second!"[..]));
    }

    #[tokio::test]
    async fn an_old_archive_with_a_shared_path_restores_each_file_once() {
        // A format-4 archive already written: both files sit under one path,
        // in the order of `attachments`, and are the same length.
        let attachments = two_with_one_name((6, 6));
        let (first, second) = (attachments[0].s3_key.clone(), attachments[1].s3_key.clone());
        let shared = format!("attachments/{}/image.png", attachments[0].node_id.0);
        let data = BackupData {
            attachments,
            ..BackupData::default()
        };
        let mut builder = Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
        let manifest = serde_json::to_vec(&manifest_at(4)).unwrap();
        let json = serde_json::to_vec(&data).unwrap();
        for (path, bytes) in [
            ("manifest.json", manifest.as_slice()),
            ("data.json", json.as_slice()),
            (shared.as_str(), b"first!".as_slice()),
            (shared.as_str(), b"second".as_slice()),
        ] {
            add_bytes_to_archive(&mut builder, path, bytes).unwrap();
        }
        let archive = builder.into_inner().unwrap().finish().unwrap();

        let (_, read, files) = extract_full(&archive).expect("reads back");
        let restored = MemStore::default();
        let uploaded = upload_restored_files(&restored, &read.attachments, &files).await;
        assert_eq!(uploaded, 2);
        assert_eq!(restored.at(&first).as_deref(), Some(&b"first!"[..]));
        assert_eq!(restored.at(&second).as_deref(), Some(&b"second"[..]));
    }

    #[tokio::test]
    async fn a_file_that_cannot_be_told_apart_is_not_uploaded() {
        // An old archive that lost one of two same-named, same-length files:
        // the one entry could be either, so neither key is written.
        let attachments = two_with_one_name((6, 6));
        let shared = format!("attachments/{}/image.png", attachments[0].node_id.0);
        let files = vec![(shared, b"which?".to_vec())];
        let restored = MemStore::default();
        assert_eq!(
            upload_restored_files(&restored, &attachments, &files).await,
            0
        );
        assert!(restored.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn no_file_is_written_to_a_key_the_app_never_makes() {
        // Review of 2026-12-03: an edited archive pointed an attachment at a
        // backup's key. Its bytes must not land there.
        let mut attachments = two_with_one_name((5, 5));
        attachments[1].s3_key = "backups/some-job.tar.gz".into();
        let files: Vec<(String, Vec<u8>)> = attachments
            .iter()
            .map(|a| {
                (
                    common::backup::attachment_entry_path(a.id),
                    b"bytes".to_vec(),
                )
            })
            .collect();
        let restored = MemStore::default();
        assert_eq!(
            upload_restored_files(&restored, &attachments, &files).await,
            1
        );
        assert!(restored.at("backups/some-job.tar.gz").is_none());
        assert!(restored.at(&attachments[0].s3_key).is_some());
        assert_eq!(
            attachments_left_out_warning(1).as_deref(),
            Some(
                "1 attachment(s) in this backup have a storage key this app never makes: \
                 they will be left out."
            )
        );
    }

    #[test]
    fn a_parse_error_names_where_it_failed_never_the_value() {
        let e = serde_json::from_str::<Vec<u32>>(r#"["ada@example.com"]"#).unwrap_err();
        let said = parse_error(&e);
        assert!(!said.contains("ada@example.com"), "{said}");
        assert!(said.contains("line 1"), "{said}");
    }

    #[test]
    fn the_preview_counts_webhooks_restored_switched_off() {
        assert_eq!(webhooks_warning(0), None);
        let one = webhooks_warning(1).expect("warns");
        assert!(
            one.starts_with("1 active webhook in this backup may be restored switched off")
                && one.contains("it keeps them only if it still exists here")
                && one.contains("it is off until its owner"),
            "{one}"
        );
        let two = webhooks_warning(2).expect("warns");
        assert!(
            two.starts_with("2 active webhooks in this backup may be restored switched off")
                && two.contains("they keep them only if they still exist here")
                && two.contains("they are off until their owner"),
            "{two}"
        );
    }

    /// S10c: the preview says how many of an archive's account numbers
    /// this installation can't read, and why. SECURITY: a count only: no
    /// label, no bytes, no company.
    #[test]
    fn the_preview_counts_account_numbers_another_key_holds() {
        let account = |n: u128, fingerprint: i32| {
            serde_json::json!({
                "id": Uuid::from_u128(n), "company_id": Uuid::from_u128(1),
                "owner_id": "ann", "label": "Customer no. SECRET-LABEL",
                "number": "ab".repeat(40), "key_fingerprint": fingerprint,
                "created_at": "2026-11-29T00:00:00Z", "updated_at": "2026-11-29T00:00:00Z",
            })
        };
        let data: BackupData = serde_json::from_value(serde_json::json!({
            "nodes": [], "edges": [], "tags": [], "notes": [], "tasks": [],
            "attachments": [], "companies": [], "person_companies": [],
            "company_accounts": [account(1, 7), account(2, 7), account(3, 8)],
        }))
        .expect("backup data");
        // This installation's key made two of the three.
        let said = warnings_about(&data, &[7]);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].starts_with("1 account number in this backup"),
            "{said:?}"
        );
        assert!(said[0].contains("another data key"), "{said:?}");
        // No key here: none can be read.
        let said = warnings_about(&data, &[]);
        assert!(
            said[0].starts_with("3 account numbers in this backup"),
            "{said:?}"
        );
        assert!(said[0].contains("no data key"), "{said:?}");
        for line in &said {
            assert!(
                !line.contains("SECRET-LABEL") && !line.contains("abab"),
                "{line}"
            );
        }
        // The key that made them all: nothing to say.
        let mut same = data;
        for a in same.company_accounts.iter_mut().flatten() {
            a.key_fingerprint = 7;
        }
        assert!(warnings_about(&same, &[7]).is_empty());
    }
}
