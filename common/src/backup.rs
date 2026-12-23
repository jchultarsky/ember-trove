use crate::when::{Date, Timestamp};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    activity::ActivityRecord,
    attachment::Attachment,
    edge::Edge,
    favorite::Favorite,
    graph::NodePosition,
    id::{AttachmentId, NodeId, WebhookId},
    node::Node,
    node_link::NodeLink,
    node_version::NodeVersion,
    note::Note,
    permission::Permission,
    person::{MembershipRecord, Person},
    search::SearchPreset,
    tag::Tag,
    task::{Task, TaskPriority, TaskStatus},
    template::NodeTemplate,
};

/// Entity count summary embedded in the manifest and returned for previews.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct EntityCounts {
    pub nodes: u32,
    pub edges: u32,
    pub tags: u32,
    pub notes: u32,
    pub tasks: u32,
    pub attachments: u32,
    /// People in the registry (#147). 0 for archives made before them.
    #[serde(default)]
    pub people: u32,
    /// Activity-log rows (#208). 0 for archives made before backups
    /// carried the log; restoring one of those leaves Activity empty.
    #[serde(default)]
    pub activity: u32,
    /// Inbox captures (#234). 0 for archives made before them.
    #[serde(default)]
    pub captures: u32,
    /// Companies (S10a, #368). 0 for archives made before them.
    #[serde(default)]
    pub companies: u32,
}

/// The archive format this release writes.
/// 3 (#222): node kinds lost `resource` (merged into `reference`), so a
/// format-2 archive can name a kind that no longer exists. Older archives
/// are refused with a clear message rather than half-read (owner decision,
/// 2026-10-31); a rollback goes through the server snapshot instead.
/// 4 (#234): captures have their own list, and every note has a node.
/// 5 (#281): an attachment's bytes are stored under its id
/// ([`attachment_entry_path`]), no longer under its node and file name,
/// which two attachments can share. The archive also carries templates,
/// saved searches, editor prefs, webhooks (without their secrets) and
/// recurrence links. An older release would restore a format-5 archive
/// without any attachment bytes, so the number moves and it refuses.
/// 6 (#282): the archive carries Project Briefs. An older release would
/// restore it without them and say nothing, so the number moves
/// (`.claude/rules/api.md`, "What a backup holds").
/// 7 (owner decision, 2026-11-10): a webhook's address is no longer in the
/// archive ([`BackupWebhook`]). An older release needs it to restore a
/// webhook at all, so the number moves and it refuses.
/// 8 (#282): the archive carries each account's Focus ([`BackupFocus`]).
/// An older release would restore it without them and say nothing, so the
/// number moves.
/// 9 (S5a, #314): a task carries its completion date, and may be
/// `waiting`. An older release would drop the dates and can't read the new
/// state, so the number moves. Archives of 3 to 8 still restore: their
/// tasks have no completion date, and `in_progress` reads as open.
/// 10 (S6a, #320): a Project carries its declared state and the date it
/// was declared. An older release would drop both and restore every
/// closed or parked project as if nothing had been declared, so the
/// number moves. Archives of 3 to 9 still restore: a project's state is
/// read from its label, once (`project_state::restored`).
/// 11 (S6d): a note carries the date its words were last changed
/// (`edited_at`). An older release would drop it and show no note as
/// edited, so the number moves. Archives of 3 to 10 still restore: whether
/// a note counts as edited is read from its two older dates, by the rule
/// migration 052 applied (`note::legacy_edited_at`).
/// 12 (S5b, #332): tasks no longer repeat, so a task carries no
/// `recurrence` and the archive no `recurrence_links`. The number moves
/// because what an archive holds changed (`.claude/rules/api.md`, "What a
/// backup holds"), not because an older release would misread it: it
/// would restore every task, as it is, with no rule. Archives of 3 to 11
/// still restore: both are read past, and a task that repeated comes back
/// as a one-time task, the rule migration 053 applied.
/// Still 12 after S5c (#335), on purpose: a task always has a node now,
/// but an archive holds the same things in the same places, only never a
/// task without one. So the release before can restore an archive made
/// by this one, which keeps a way back after a rollback. The other way
/// round, a task with no node in an archive of **any** format, this one's
/// included, restores as a capture (`capture::from_nodeless_task`,
/// migration 054's rule): that is read from the task, never from this
/// number.
/// 13 (S5d, #338): the archive carries the dependencies between tasks
/// (`task_dependencies`). An older release would restore it without them
/// and say nothing, so the number moves. Archives of 3 to 12 still
/// restore: they have none, and since every restore replaces the tasks,
/// none is left behind.
/// 14 (S9, #360): the archive carries the mentions of people in text
/// (`mentions`): which mention tokens are real, which can't be worked
/// out again from the text (it depends on who saved it). An older
/// release would restore the text without them, and every mention would
/// show as unresolved with nothing said, so the number moves. Archives
/// of 3 to 13 still restore: no text in them holds a mention.
/// 15 (S8c, #363): the archive carries the aliases a merge of two people
/// leaves (`person_aliases`): a mention token with the id of the person
/// who went stands for the one kept. An older release would restore the
/// people and the text without them, and those mentions would show as
/// unresolved with nothing said, so the number moves. Archives of 3 to
/// 14 still restore: none holds an alias, and since every restore
/// replaces the people, none is left behind.
/// 16 (S10a, #368): the archive carries the companies registry
/// (`companies`), in full (owner decision, 2026-11-28: key links
/// included, as it carries people's contact details). An older release
/// would restore it without them and say nothing, so the number moves.
/// Archives of 3 to 15 still restore: none holds a company, and the
/// live ones are then left as they are ([`BackupData::companies`]).
/// 17 (S10b, #373): the archive carries the links between people and
/// companies (`person_companies`). An older release would restore the
/// people and the companies without them and say nothing, and a person
/// whose company line became a link would come back with neither, so
/// the number moves. Archives of 3 to 16 still restore: none holds a
/// link, and the live ones are kept where both their ends are still
/// there afterwards ([`BackupData::person_companies`]).
/// 18 (S10c, #376): the archive carries companies' account numbers
/// (`company_accounts`), **as ciphertext** (owner decision, 2026-11-29):
/// they restore only where the data key they were stored under is set.
/// An older release would restore the companies without them and say
/// nothing, so the number moves. Archives of 3 to 17 still restore: none
/// holds an account number, and the live ones are kept where their
/// company is still there afterwards ([`BackupData::company_accounts`]).
/// 19 (S11a, #379): the archive carries events (`events`). An older
/// release would restore the nodes without their events, delete the
/// live ones with the nodes and say nothing, so the number moves.
/// Archives of 3 to 18 still restore: none holds an event, and the live
/// ones are kept where their node is still there afterwards, or where
/// they are on no node ([`BackupData::events`]).
/// 20 (S11a, #379): the archive carries the People events name
/// (`event_people`). An older release would restore events without
/// them and say nothing, so the number moves. Archives of 3 to 19 still
/// restore: none holds one, and the live ones are kept where their
/// event and their person are both there afterwards
/// ([`BackupData::event_people`]).
/// 21 (S11b, #383): a person carries a birthday. An older release would
/// restore the people without it and say nothing, so the number moves.
/// Archives of 3 to 20 still restore: their people have none, and come
/// back with none, as every other field of a restored person is the
/// archive's.
/// 22 (S13, #390): the archive carries where each account put its People,
/// Companies and Tasks in its graph (`graph_vertex_positions`). An older
/// release would restore without them and say nothing, so the number
/// moves. Archives of 3 to 21 still restore: none holds one, and the live
/// ones are kept where their vertex is there afterwards
/// ([`BackupData::graph_vertex_positions`]).
/// 23 (#417, part B): the archive carries each account's own vaults
/// (`vault_providers`). An older release would restore without them and
/// say nothing, so the number moves. Archives of 3 to 22 still restore:
/// none holds one, and the live ones are left as they are
/// ([`BackupData::vault_providers`]).
/// 24 (#426, slice 1): a mention row can be a task title's
/// (`BackupMention::task_id`). An older release would read such a row as
/// one with no text and drop it, so the number moves. Archives of 3 to
/// 23 still restore: none holds one.
/// 25 (#426, slice 2): a mention row can be a Brief's
/// (`BackupMention::brief_node_id`), for the same reason. Archives of 3
/// to 24 still restore: none holds one.
/// 26 (#455): the archive carries who each Waiting task waits on and
/// since when (`task_waiting`). An older release would restore without
/// them and say nothing, so the number moves. Archives of 3 to 25 still
/// restore: none holds one, and the live ones are kept where their task
/// is back and still Waiting ([`BackupData::task_waiting`]).
/// 27 (#460): the archive carries which note debriefs which call
/// (`debrief_links`). An older release would restore the notes unlinked,
/// and the weekly review would ask again about every call, so the number
/// moves. Archives of 3 to 26 still restore: none holds one, and the live
/// links are kept where both ends are back ([`BackupData::debrief_links`]).
/// 28 (#467): a task carries its decision flag (`decision_since`). An
/// older release would restore it unflagged and say nothing, so the
/// number moves. Archives of 3 to 27 still restore, with no flag.
/// 29: a note carries the date its author gave it (`dated_at`). An older
/// release would put the note back where it was written and say nothing,
/// so the number moves. Archives of 3 to 28 still restore: their notes
/// stand where they were written.
pub const SCHEMA_VERSION: u32 = 29;

/// The oldest format this release restores. Format 3 differs from 4 only
/// in holding captures as notes without a node, which restore converts
/// losslessly (`capture::from_nodeless_note`), so the backups taken just
/// before 3.5.0 stay restorable. Formats 3 and 4 keep their attachment
/// bytes under the old paths, which [`match_attachment_entries`] still reads.
pub const OLDEST_RESTORABLE: u32 = 3;

/// Where an attachment's bytes sit in a format-5 archive: under its id,
/// which is unique. The path holds no file name.
pub fn attachment_entry_path(id: AttachmentId) -> String {
    format!("attachments/{}", id.0)
}

/// Whether an attachment's storage key is the one the upload route makes
/// for it: `<its node's id>/<a uuid>/<file name>`, the name with no
/// separator, no control character, and not `.` or `..`.
///
/// SECURITY (review of 2026-12-03): an archive is a file someone can edit,
/// and a restore stores this key, writes the archive's bytes to it, and
/// serves it to everyone who can view the node. Backups share the store
/// (`backups/<job>.tar.gz`), so an unchecked key could overwrite a backup,
/// hand every account's data to a node's viewers, or have a backup or
/// another node's file deleted with the attachment. Restore leaves out an
/// attachment whose key doesn't fit, and uploads nothing to it.
#[must_use]
pub fn attachment_key_fits(a: &Attachment) -> bool {
    let Some(rest) = a.s3_key.strip_prefix(&format!("{}/", a.node_id.0)) else {
        return false;
    };
    let Some((folder, name)) = rest.split_once('/') else {
        return false;
    };
    Uuid::parse_str(folder).is_ok_and(|u| u.hyphenated().to_string() == folder)
        && !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\'])
        && !name.chars().any(char::is_control)
}

/// Where formats 3 and 4 put an attachment's bytes. Two attachments on one
/// node with the same file name share this path (#281).
fn legacy_attachment_entry_path(a: &Attachment) -> String {
    format!("attachments/{}/{}", a.node_id.0, a.filename)
}

/// For each file entry of an archive, given as `(path, byte length)` in
/// archive order, the index of the attachment whose bytes it holds, or
/// `None` when that can't be told. Restore uploads only what this names,
/// so one attachment's bytes never land under another's key (#281).
///
/// - A format-5 path names the attachment by id.
/// - An old path can be shared by several attachments. The backup wrote
///   their entries in the order of `attachments`, so when every one of them
///   has an entry they pair up in order. When some are missing (the backup
///   skips a file it couldn't fetch), an entry is matched only if its length
///   fits exactly one attachment still unmatched.
pub fn match_attachment_entries(
    attachments: &[Attachment],
    entries: &[(&str, u64)],
) -> Vec<Option<usize>> {
    use std::collections::HashMap;

    let by_id: HashMap<String, usize> = attachments
        .iter()
        .enumerate()
        .map(|(i, a)| (attachment_entry_path(a.id), i))
        .collect();
    let mut sharing_path: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, a) in attachments.iter().enumerate() {
        sharing_path
            .entry(legacy_attachment_entry_path(a))
            .or_default()
            .push(i);
    }

    let mut matched: Vec<Option<usize>> = vec![None; entries.len()];
    let mut old_entries: Vec<(&str, Vec<usize>)> = Vec::new();
    for (e, (path, _)) in entries.iter().enumerate() {
        if let Some(&a) = by_id.get(*path) {
            matched[e] = Some(a);
        } else if let Some(group) = old_entries.iter_mut().find(|(p, _)| p == path) {
            group.1.push(e);
        } else {
            old_entries.push((path, vec![e]));
        }
    }

    for (path, group) in old_entries {
        let Some(candidates) = sharing_path.get(path) else {
            continue;
        };
        if group.len() == candidates.len() {
            for (&e, &a) in group.iter().zip(candidates) {
                matched[e] = Some(a);
            }
            continue;
        }
        let mut free: Vec<usize> = candidates.clone();
        for e in group {
            let fits: Vec<usize> = free
                .iter()
                .copied()
                .filter(|&a| u64::try_from(attachments[a].size_bytes).ok() == Some(entries[e].1))
                .collect();
            if let [only] = fits[..] {
                matched[e] = Some(only);
                free.retain(|&a| a != only);
            }
        }
    }
    matched
}

/// One owner's saved editor state for a task or a note, as an archive holds
/// it: `EditorPref` plus the owner, which the API never sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupEditorPref {
    pub owner_id: String,
    /// `"task"` or `"note"`.
    pub entity_kind: String,
    pub entity_id: Uuid,
    #[serde(default)]
    pub height: Option<i32>,
    #[serde(default)]
    pub collapsed: bool,
}

/// One project in one account's Focus (#282), as an archive holds it:
/// `project_focus::FocusItem` plus the account and the stored position,
/// which the API never sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupFocus {
    pub subject_id: String,
    pub node_id: NodeId,
    pub position: i32,
    #[serde(default)]
    pub why_now: Option<String>,
    pub added_at: Timestamp,
}

/// A webhook as an archive holds it. SECURITY: there is no `secret` field,
/// on purpose (owner decision, 2026-11-09): an admin can download an
/// archive, and a signing secret is a credential, not content. The archive
/// records only that one was set.
///
/// Nor is its address written (owner decision, 2026-11-10): many webhook
/// addresses are credentials in themselves (a Slack-style URL posts for
/// whoever holds it, and so does a random host name), and there is no
/// telling which. `url` is read from a format-5 or -6 archive, which holds
/// it, and is never serialised.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupWebhook {
    pub id: WebhookId,
    pub owner_id: String,
    /// `None` from this release's archives; the address from an older one.
    #[serde(default, skip_serializing)]
    pub url: Option<String>,
    pub events: Vec<String>,
    pub is_active: bool,
    /// The webhook signed its payloads. Its secret is not in the archive.
    #[serde(default)]
    pub had_secret: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// The address a webhook is restored with when the archive holds none and
/// no live webhook has its id. `.invalid` never resolves (RFC 2606), and
/// the webhook comes back switched off: its owner enters the real address.
pub const WEBHOOK_URL_NOT_IN_BACKUP: &str = "https://address-not-in-backup.invalid/";

impl BackupWebhook {
    /// Whether the webhook delivers when it is restored **from the archive
    /// alone**. It comes back switched off when the archive lacks what it
    /// needs: its address, or the secret it signed with (it would send
    /// unsigned payloads to a receiver that expects signed ones). Its owner
    /// enters them again and switches it on.
    pub fn restored_active(&self) -> bool {
        self.is_active && !self.had_secret && self.url.is_some()
    }

    /// Whether it delivers when a live webhook with its id is still there
    /// to take the address and secret from (`live_has_secret`): then only a
    /// secret that has since been removed keeps it off.
    pub fn restored_active_over_live(&self, live_has_secret: bool) -> bool {
        self.is_active && (!self.had_secret || live_has_secret)
    }
}

/// A note as an archive holds it. Before format 4 a note could have no
/// node; those are captures now (#234). Everything a `Note` has, with an
/// optional node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupNote {
    pub id: crate::id::NoteId,
    #[serde(default)]
    pub node_id: Option<crate::id::NodeId>,
    pub owner_id: String,
    pub body: String,
    #[serde(default = "default_color")]
    pub color: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// When the note's words were last changed (format 11). Three cases,
    /// so a double option: absent in an archive from before the field,
    /// null for a note that was never edited, or the date. Read through
    /// [`BackupNote::restored_edited_at`], never directly: "absent" and
    /// "null" mean different things.
    #[serde(
        default,
        deserialize_with = "crate::task::deser_double_opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub edited_at: Option<Option<Timestamp>>,
    /// The date its author gave the note (format 29). Absent when it has
    /// none, and in every older archive: the two mean the same. Read
    /// through [`BackupNote::restorable_dated_at`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dated_at: Option<Timestamp>,
}

impl BackupNote {
    /// The date to restore: what the API would have taken
    /// (`note::date_refusal`), else none. An archive is a file someone can
    /// edit; a date that can't be is left out, and the note stands where it
    /// was written.
    #[must_use]
    pub fn restorable_dated_at(&self, now: Timestamp) -> Option<Timestamp> {
        self.dated_at
            .filter(|at| crate::note::date_refusal(*at, now).is_none())
    }

    /// The `edited_at` to restore (`note::restored_edited_at`).
    #[must_use]
    pub fn restored_edited_at(&self) -> Option<Timestamp> {
        crate::note::restored_edited_at(self.edited_at, self.created_at, self.updated_at)
    }
}

fn default_color() -> String {
    "default".to_string()
}

impl From<Note> for BackupNote {
    fn from(n: Note) -> Self {
        Self {
            id: n.id,
            node_id: Some(n.node_id),
            owner_id: n.owner_id,
            body: n.body,
            color: n.color,
            created_at: n.created_at,
            updated_at: n.updated_at,
            // Always written, null included: this release knows.
            edited_at: Some(n.edited_at),
            dated_at: n.dated_at,
        }
    }
}

/// A task as an archive holds it. Until S5c (migration 054) a task could
/// have no node; an archive made before then, of any format, may hold
/// one, and restore lands it as a capture
/// (`capture::from_nodeless_task`). Everything a [`Task`] has, in the same
/// words and order, with an optional node: what is written for a task is
/// exactly what `Task` itself would write, so the format stays 12.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupTask {
    pub id: crate::id::TaskId,
    #[serde(default)]
    pub node_id: Option<crate::id::NodeId>,
    pub owner_id: String,
    pub title: String,
    pub status: TaskStatus,
    pub priority: TaskPriority,
    pub focus_date: Option<Date>,
    pub due_date: Option<Date>,
    pub sort_order: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// Format 9 (S5a). An older archive has none, and none is made up.
    #[serde(default)]
    pub completed_at: Option<Timestamp>,
    /// Format 28 (#467). An older archive has none.
    #[serde(default)]
    pub decision_since: Option<Date>,
}

impl BackupTask {
    /// The completion date a restore writes: the archived one, and only
    /// for a done task. The database refuses a date on any other state
    /// (migration 050), and one such row in a hand-edited archive must not
    /// fail the whole restore.
    #[must_use]
    pub fn restorable_completed_at(&self) -> Option<Timestamp> {
        self.completed_at
            .filter(|_| self.status == TaskStatus::Done)
    }

    /// The decision flag a restore writes: the archived one, and only for
    /// an Open task (migration 081's CHECK). A hand-edited archive's flag
    /// on another state is dropped, not a failed restore.
    #[must_use]
    pub fn restorable_decision_since(&self) -> Option<Date> {
        self.decision_since
            .filter(|_| self.status == TaskStatus::Open)
    }
}

impl From<Task> for BackupTask {
    fn from(t: Task) -> Self {
        Self {
            id: t.id,
            node_id: Some(t.node_id),
            owner_id: t.owner_id,
            title: t.title,
            status: t.status,
            priority: t.priority,
            focus_date: t.focus_date,
            due_date: t.due_date,
            sort_order: t.sort_order,
            created_at: t.created_at,
            updated_at: t.updated_at,
            completed_at: t.completed_at,
            decision_since: t.decision_since,
        }
    }
}

/// Top-level manifest written as `manifest.json` inside the archive.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BackupManifest {
    /// Monotonically increasing format version; see [`SCHEMA_VERSION`].
    pub schema_version: u32,
    pub created_at: Timestamp,
    pub created_by: String,
    pub entity_counts: EntityCounts,
}

/// A recorded backup job stored in `backup_jobs`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BackupJob {
    pub id: Uuid,
    pub created_by: String,
    pub created_at: Timestamp,
    pub size_bytes: i64,
    pub s3_key: String,
    pub node_count: i32,
    pub edge_count: i32,
    pub tag_count: i32,
    pub note_count: i32,
    pub task_count: i32,
    pub attachment_count: i32,
    /// Optional user-provided comment describing the purpose of this backup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// `created_by` of a backup the server makes on its own: the
/// `ember-trove-api backup create` command, which the release workflow runs
/// after each deploy. A Cognito subject is a UUID, so it can't collide.
pub const AUTOMATIC_ACTOR: &str = "automatic";

/// How many automatic backups are kept. Each new one deletes the older ones
/// beyond this. Backups an admin makes are never deleted this way: each
/// holds a full copy, deleted accounts' data included, until someone
/// removes it, so the automatic ones must not pile up.
pub const AUTOMATIC_KEPT: usize = 10;

/// The fewest automatic backups an admin may choose to keep: at least the
/// newest one always stays.
pub const AUTOMATIC_KEPT_MIN: u16 = 1;
/// The most: a bound on disk use, not a quota (an admin's own backups are
/// never counted or deleted).
pub const AUTOMATIC_KEPT_MAX: u16 = 100;

/// How many automatic backups this installation keeps (Admin → Backup).
/// Optional: until an admin chooses, it is [`AUTOMATIC_KEPT`]. The choice
/// is applied by the next automatic backup, never at the moment it is
/// saved, so a slip of the keyboard deletes nothing on the spot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BackupSettings {
    /// The number kept: the admin's choice, or the default.
    pub automatic_kept: u16,
    /// Whether an admin chose it (`false`: the default is in force).
    pub chosen: bool,
    /// The default, so the page can say what "not chosen" means.
    pub default_kept: u16,
}

/// A change to [`BackupSettings`]: a number, or `null` to go back to the
/// default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BackupSettingsInput {
    pub automatic_kept: Option<u16>,
}

/// The default as a `u16`. `AUTOMATIC_KEPT` is 10: the cast can't truncate.
#[allow(clippy::cast_possible_truncation)]
const DEFAULT_KEPT: u16 = AUTOMATIC_KEPT as u16;

impl BackupSettings {
    /// The settings from what is stored: `None` (no choice) or the stored
    /// number. A stored number outside the range (only a hand-edited
    /// database holds one) reads as no choice, so a bad row never deletes
    /// more than the default would.
    #[must_use]
    pub fn from_stored(stored: Option<i32>) -> Self {
        let chosen = stored
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| (AUTOMATIC_KEPT_MIN..=AUTOMATIC_KEPT_MAX).contains(n));
        Self {
            automatic_kept: chosen.unwrap_or(DEFAULT_KEPT),
            chosen: chosen.is_some(),
            default_kept: DEFAULT_KEPT,
        }
    }

    /// How many to keep, as the pruning reads it.
    #[must_use]
    pub fn kept(&self) -> usize {
        usize::from(self.automatic_kept)
    }
}

impl BackupSettingsInput {
    /// The number to store (`None`: back to the default), or why not. The
    /// message names the range, never anything else.
    pub fn checked(&self) -> Result<Option<u16>, String> {
        match self.automatic_kept {
            Some(n) if !(AUTOMATIC_KEPT_MIN..=AUTOMATIC_KEPT_MAX).contains(&n) => Err(format!(
                "keep between {AUTOMATIC_KEPT_MIN} and {AUTOMATIC_KEPT_MAX} automatic backups"
            )),
            other => Ok(other),
        }
    }
}

impl BackupJob {
    /// Made by the server, not by an admin.
    pub fn is_automatic(&self) -> bool {
        self.created_by == AUTOMATIC_ACTOR
    }
}

/// The automatic backups past the newest `keep`, oldest last. Backups an
/// admin made are never listed, whatever their age.
pub fn automatic_to_prune(jobs: &[BackupJob], keep: usize) -> Vec<Uuid> {
    let mut automatic: Vec<&BackupJob> = jobs.iter().filter(|j| j.is_automatic()).collect();
    automatic.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
    automatic.into_iter().skip(keep).map(|j| j.id).collect()
}

/// Full data payload written as `data.json` inside the archive.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BackupData {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub tags: Vec<Tag>,
    pub notes: Vec<BackupNote>,
    pub tasks: Vec<BackupTask>,
    /// Attachment metadata only; raw bytes are stored as separate entries in the archive.
    pub attachments: Vec<Attachment>,
    // ── Added in schema_version 2 ─────────────────────────────────────────
    /// External links attached to nodes.
    #[serde(default)]
    pub node_links: Vec<NodeLink>,
    /// Sidebar favorites (both node-pinned and URL bookmarks).
    #[serde(default)]
    pub favorites: Vec<Favorite>,
    /// Sharing permissions.
    #[serde(default)]
    pub permissions: Vec<Permission>,
    // `share_tokens` was here until public share links were removed (#147).
    // Older archives still carry it; serde ignores the unknown field, so they
    // restore without their (now meaningless) tokens.
    /// Node body version history.
    #[serde(default)]
    pub node_versions: Vec<NodeVersion>,
    /// Graph canvas positions.
    #[serde(default)]
    pub node_positions: Vec<NodePosition>,
    // ── People (#147) ─────────────────────────────────────────────────────
    /// The registry: third parties' contact details, so archives need the
    /// same care as node bodies.
    #[serde(default)]
    pub people: Vec<Person>,
    /// Memberships: a person in a node's context.
    #[serde(default)]
    pub node_people: Vec<MembershipRecord>,
    // ── Activity (S1, #208) ───────────────────────────────────────────────
    /// The activity log: History (ONTOLOGY §10) can't be rebuilt, so a
    /// restore must bring it back. Archives made before this have none and
    /// restore with an empty log, as they always did.
    #[serde(default)]
    pub activity: Vec<ActivityRecord>,
    // ── Captures (format 4, #234) ─────────────────────────────────────────
    /// The Inbox's unprocessed input (ONTOLOGY §9.1). A format-3 archive
    /// has none here: its captures are its notes without a node.
    #[serde(default)]
    pub captures: Vec<crate::capture::Capture>,
    // ── Format 5 (#281) ───────────────────────────────────────────────────
    // `None` means the archive is older and never carried the list. Restore
    // then leaves the live rows alone, as it always did; `Some`, even when
    // empty, replaces them.
    /// Node templates, all owners.
    #[serde(default)]
    pub node_templates: Option<Vec<NodeTemplate>>,
    /// Saved searches, all owners.
    #[serde(default)]
    pub search_presets: Option<Vec<SearchPreset>>,
    /// Editor heights and collapsed notes, all owners.
    #[serde(default)]
    pub editor_prefs: Option<Vec<BackupEditorPref>>,
    /// Webhooks, all owners, without their signing secrets.
    #[serde(default)]
    pub webhooks: Option<Vec<BackupWebhook>>,
    // `recurrence_links` (which task scheduled which occurrence) was here
    // from format 5 until tasks stopped repeating (S5b, format 12). Older
    // archives still carry it, and a task's `recurrence`; serde ignores
    // both, so their repeating tasks restore as one-time tasks.
    // ── Format 6: Project Briefs (#282) ───────────────────────────────────
    /// Each project's current Brief. Replaced Briefs are History entries
    /// and travel in `activity`. A Brief belongs to its node, so restoring
    /// an older archive (which has none) leaves no Brief behind: the nodes
    /// it hung on are replaced.
    #[serde(default)]
    pub briefs: Vec<crate::brief::ProjectBrief>,
    // ── Format 8: Focus (#282) ────────────────────────────────────────────
    /// Every account's Focus. `None` in an older archive: restore then
    /// keeps the live entries whose project the archive brings back.
    #[serde(default)]
    pub focus: Option<Vec<BackupFocus>>,
    // ── Format 13: task dependencies (S5d, #338) ──────────────────────────
    /// Which task waits for which, between tasks the archive holds. A
    /// plain list like `briefs`: a link hangs on its two tasks, every
    /// restore replaces the tasks, so an older archive (which has none)
    /// leaves no link behind. Restore leaves out a link with a missing
    /// end, and loops (`task_dependency::without_loops`).
    #[serde(default)]
    pub task_dependencies: Vec<crate::task_dependency::TaskDependency>,
    // ── Format 14: mentions of people in text (S9, #360) ──────────────────
    /// Which mentions in the bodies and notes are real
    /// (`node_mentions`, `note_mentions`). A plain list like `briefs`: a
    /// row hangs on its node or note and on its person, and every restore
    /// replaces those. Restore puts back only what
    /// [`BackupData::restorable_mentions`] lets through.
    #[serde(default)]
    pub mentions: Vec<crate::mention::BackupMention>,
    // ── Format 15: aliases of merged people (S8c, #363) ───────────────────
    /// Ids of people who were merged into another (`person_aliases`). A
    /// plain list like `mentions`: an alias hangs on the person kept,
    /// and every restore replaces the people. Restore puts back only
    /// what [`BackupData::restorable_aliases`] lets through.
    #[serde(default)]
    pub person_aliases: Vec<crate::mention::BackupAlias>,
    // ── Format 16: companies (S10a, #368) ─────────────────────────────────
    /// The companies registry, all owners, in full. No node holds a
    /// company, so no restore reaches the live ones through a cascade:
    /// `None` (an archive from before format 16) leaves them alone, and
    /// `Some`, even when empty, replaces them. The rule for a list an
    /// older archive lacks, as for templates.
    ///
    /// SECURITY: organisations' contact details and key links, some of
    /// which are addresses that open something by themselves. An archive
    /// needs the care it already needs for people.
    #[serde(default)]
    pub companies: Option<Vec<crate::company::Company>>,
    // ── Format 17: people's links to companies (S10b, #373) ───────────────
    /// Every link between a person and a company, all owners. A link
    /// hangs on a person, and every restore replaces the people, so the
    /// cascade empties the live links whatever the archive holds. `Some`
    /// replaces them with the archive's. `None` (an archive from before
    /// format 17) never held any: the live ones are read before the
    /// people are deleted and put back where the person and the company
    /// are both there after the restore (the rule Focus follows).
    /// Either way only what `company_link::restorable` lets through
    /// comes back: both ends of one account.
    #[serde(default)]
    pub person_companies: Option<Vec<crate::company_link::LinkRecord>>,
    // ── Format 18: companies' account numbers (S10c, #376) ────────────────
    /// Every account number, all owners, **as the ciphertext the database
    /// holds**: the backup has no data key and opens none. An account
    /// number hangs on a company, so replacing the companies cascades
    /// the live ones away. `Some` replaces them with the archive's.
    /// `None` (an archive from before format 18) never held any: the
    /// live ones are read before the companies are replaced and put back
    /// where their company is there after the restore. Either way only
    /// what `company_account::restorable` lets through comes back.
    ///
    /// SECURITY: never a number in the clear, in any format. An admin
    /// who downloads an archive can't read one, and a restore onto an
    /// installation with another key brings back rows it can't show.
    #[serde(default)]
    pub company_accounts: Option<Vec<crate::company_account::AccountRecord>>,
    /// Every event, all owners (S11a). An event on a node goes with the
    /// node, and every restore replaces the nodes; one on no node hangs
    /// on nothing. `Some` replaces them all with the archive's. `None`
    /// (an archive from before format 19) never held any: the live ones
    /// are read before the nodes are replaced and put back where their
    /// node is there after the restore, or where they have none. Either
    /// way only what `event::restorable` lets through comes back.
    #[serde(default)]
    pub events: Option<Vec<crate::event::Event>>,
    /// The People events name, all owners (S11a): each row is one
    /// account's own person on an event. A row hangs on its event and on
    /// its person, and every restore replaces the people, so the cascade
    /// empties the live ones. `Some` replaces them with the archive's.
    /// `None` (an archive from before format 20) never held any: the
    /// live ones are read before anything is deleted and put back where
    /// both ends are there after the restore. Either way only what
    /// `event::restorable_people` lets through comes back.
    #[serde(default)]
    pub event_people: Option<Vec<crate::event::EventPersonRecord>>,
    /// Where each account put its People, Companies and Tasks in its graph
    /// (S13, format 22). They hang on the people, the companies and the
    /// tasks, which a restore replaces, so the cascade empties the live
    /// ones. `Some` replaces them with the archive's. `None` (an archive
    /// from before format 22) never held any: the live ones are read
    /// before anything is deleted and put back where their vertex is
    /// there after the restore (and, for a person or a company, is the
    /// place's own account's).
    #[serde(default)]
    pub graph_vertex_positions: Option<Vec<BackupVertexPosition>>,
    // ── Format 23: an account's own vaults (#417, part B) ─────────────────
    /// Every account's vaults: a name and a web address, never a secret.
    /// Nothing hangs on a vault, and no node holds one (a reference holds
    /// only its slug). `Some` replaces them with the archive's, as
    /// `vault::restorable` lets through. `None` (an archive from before
    /// format 23) never held any, and the live ones stay.
    #[serde(default)]
    pub vault_providers: Option<Vec<crate::vault::VaultRecord>>,
    // ── Format 26: who a Waiting task waits on (#455) ─────────────────────
    /// Each Waiting task's day and party. A row hangs on its task, which
    /// every restore replaces, so the cascade empties the live ones.
    /// `Some` replaces them with the archive's; `None` (an archive from
    /// before format 26) never held any: the live ones are read before
    /// anything is deleted and put back. Either way only what
    /// `task_waiting::restorable` lets through comes back.
    #[serde(default)]
    pub task_waiting: Option<Vec<crate::task_waiting::WaitingRecord>>,
    // ── Format 27: which note debriefs which call (#460) ──────────────────
    /// A link hangs on a note and an event, which every restore replaces.
    /// `Some` sets the archive's; `None` (an archive from before format
    /// 27) never held any: the live ones are read before anything is
    /// deleted and put back. Either way only what
    /// `debrief::restorable_links` lets through.
    #[serde(default)]
    pub debrief_links: Option<Vec<crate::debrief::DebriefLink>>,
}

/// One account's kept place for a vertex of its graph (S13).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BackupVertexPosition {
    pub owner_id: String,
    #[serde(flatten)]
    pub position: crate::graph::VertexPosition,
}

impl BackupData {
    /// The archive's aliases as a restore lands them (S8c): each old id
    /// once, pointing at a person the archive holds, and never an id
    /// that is itself a person in the archive (an alias is the id of
    /// someone who is gone).
    ///
    /// SECURITY: an alias makes a token name a person. One that points
    /// at nobody, or that would turn a living person's id into another's,
    /// must not come back from an archive.
    #[must_use]
    pub fn restorable_aliases(&self) -> Vec<crate::mention::BackupAlias> {
        use std::collections::HashSet;
        let people: HashSet<_> = self.people.iter().map(|p| p.id).collect();
        let mut seen = HashSet::new();
        self.person_aliases
            .iter()
            .filter(|a| {
                people.contains(&a.person_id)
                    && !people.contains(&a.old_id)
                    && seen.insert(a.old_id)
            })
            .cloned()
            .collect()
    }

    /// The archive's mentions as a restore lands them (S9): each once,
    /// and only a row that
    /// - names a person the archive holds,
    /// - sits on a node body, a note or a task title the archive holds
    ///   (exactly one of the three; a task restored as a task, on a node),
    ///   whose text has a mention token for that person, or for an id
    ///   that is an alias of theirs (S8c), and
    /// - for a note, is of the note's author's own person: a note has one
    ///   writer, so that rule can be checked again here.
    ///
    /// SECURITY: a row is what names a person to a text's readers. An
    /// archive is written by the server, but a row that no text backs
    /// must not come back from one all the same.
    #[must_use]
    pub fn restorable_mentions(&self) -> Vec<crate::mention::BackupMention> {
        use crate::mention::mentioned_ids;
        use std::collections::HashMap;
        let owners: HashMap<_, &str> = self
            .people
            .iter()
            .map(|p| (p.id, p.owner_id.as_str()))
            .collect();
        let bodies: HashMap<_, Vec<_>> = self
            .nodes
            .iter()
            .map(|n| (n.id, mentioned_ids(n.body.as_deref().unwrap_or_default())))
            .collect();
        let notes: HashMap<_, (&str, Vec<_>)> = self
            .notes
            .iter()
            .filter(|n| n.node_id.is_some())
            .map(|n| (n.id, (n.owner_id.as_str(), mentioned_ids(&n.body))))
            .collect();
        // A task with no node comes back as a capture, not a task: its
        // title is then no task's, and its rows have nowhere to go.
        let titles: HashMap<_, Vec<_>> = self
            .tasks
            .iter()
            .filter(|t| t.node_id.is_some())
            .map(|t| (t.id, mentioned_ids(&t.title)))
            .collect();
        // A Brief comes back only on a restored node (`api::backup`).
        let restored: std::collections::HashSet<_> = self.nodes.iter().map(|n| n.id).collect();
        let briefs: HashMap<_, Vec<_>> = self
            .briefs
            .iter()
            .filter(|b| restored.contains(&b.node_id))
            .map(|b| (b.node_id, mentioned_ids(&b.fields().text())))
            .collect();
        // The ids a text may hold for each person: their own, and the
        // ids of people merged into them.
        let mut stands_for: HashMap<crate::id::PersonId, crate::id::PersonId> = HashMap::new();
        for alias in self.restorable_aliases() {
            stands_for.insert(alias.old_id, alias.person_id);
        }
        let holds = |ids: &[crate::id::PersonId], person: crate::id::PersonId| {
            ids.iter()
                .any(|id| *id == person || stands_for.get(id) == Some(&person))
        };
        let mut kept: Vec<crate::mention::BackupMention> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for m in &self.mentions {
            let Some(owner) = owners.get(&m.person_id) else {
                continue;
            };
            let backed = match (m.node_id, m.note_id, m.task_id, m.brief_node_id) {
                (Some(node), None, None, None) => {
                    bodies.get(&node).is_some_and(|ids| holds(ids, m.person_id))
                }
                (None, Some(note), None, None) => notes
                    .get(&note)
                    .is_some_and(|(author, ids)| author == owner && holds(ids, m.person_id)),
                (None, None, Some(task), None) => {
                    titles.get(&task).is_some_and(|ids| holds(ids, m.person_id))
                }
                (None, None, None, Some(node)) => {
                    briefs.get(&node).is_some_and(|ids| holds(ids, m.person_id))
                }
                _ => false,
            };
            if backed
                && seen.insert((
                    m.node_id,
                    m.note_id,
                    m.task_id,
                    m.brief_node_id,
                    m.person_id,
                ))
            {
                kept.push(m.clone());
            }
        }
        kept
    }
}

impl BackupData {
    /// How many webhooks come back switched off when nothing live can fill
    /// in what the archive lacks ([`BackupWebhook::restored_active`]).
    pub fn webhooks_switched_off(&self) -> usize {
        self.webhooks
            .iter()
            .flatten()
            .filter(|w| w.is_active && !w.restored_active())
            .count()
    }

    /// How many attachments a restore leaves out because their storage key
    /// is not one the app makes ([`attachment_key_fits`]).
    pub fn attachments_left_out(&self) -> usize {
        self.attachments
            .iter()
            .filter(|a| !attachment_key_fits(a))
            .count()
    }
}

/// Returned by the preview endpoint before a restore is confirmed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BackupPreview {
    pub job_id: Uuid,
    pub created_at: Timestamp,
    pub entity_counts: EntityCounts,
    /// Human-readable warnings the user should acknowledge before restoring.
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::when::Duration;

    fn attachment_keyed(node: Uuid, key: &str) -> Attachment {
        Attachment {
            id: AttachmentId(Uuid::new_v4()),
            node_id: crate::id::NodeId(node),
            filename: "a.png".into(),
            content_type: "image/png".into(),
            size_bytes: 1,
            s3_key: key.into(),
            created_at: Timestamp::now(),
        }
    }

    #[test]
    fn only_a_key_the_upload_route_makes_is_restored() {
        let node = Uuid::new_v4();
        let other = Uuid::new_v4();
        let folder = Uuid::new_v4();
        let fits = |key: String| attachment_key_fits(&attachment_keyed(node, &key));
        assert!(fits(format!("{node}/{folder}/scan 1.png")));
        for bad in [
            "backups/0b7c4f1e-0000-4000-8000-000000000000.tar.gz".to_string(),
            format!("{other}/{folder}/a.png"),
            format!("{node}/{folder}/../../backups/x.tar.gz"),
            format!("{node}/{folder}/sub/a.png"),
            format!("{node}/{folder}/a\\b.png"),
            format!("{node}/{folder}/.."),
            format!("{node}/{folder}/"),
            format!("{node}/{folder}/a\nb"),
            format!("{node}/not-a-uuid/a.png"),
            format!("{node}/{}/a.png", folder.simple()),
            format!("{node}/a.png"),
            format!("/{node}/{folder}/a.png"),
        ] {
            assert!(!fits(bad.clone()), "{bad:?}");
        }
        let data = BackupData {
            attachments: vec![
                attachment_keyed(node, &format!("{node}/{folder}/a.png")),
                attachment_keyed(node, "backups/x.tar.gz"),
            ],
            ..BackupData::default()
        };
        assert_eq!(data.attachments_left_out(), 1);
    }

    /// Format 11: a note's `edited_at` has three cases in an archive, and
    /// each restores differently. An archive from before the field must
    /// not be read as "never edited", and one that says "never edited"
    /// must not get the old rule applied over it.
    #[test]
    fn a_notes_edited_date_survives_an_archive_three_ways() {
        let note = |edited: &str| {
            let json = format!(
                r#"{{
                    "id": "00000000-0000-0000-0000-000000000001",
                    "node_id": "00000000-0000-0000-0000-000000000002",
                    "owner_id": "alice", "body": "x",
                    "created_at": "2026-01-01T00:00:00Z",
                    "updated_at": "2026-01-01T00:10:00Z"{edited}
                }}"#
            );
            serde_json::from_str::<BackupNote>(&json).expect("a note")
        };
        let updated = "2026-01-01T00:10:00Z".parse::<Timestamp>().expect("date");
        // Absent (formats 3 to 10): the legacy rule, here "edited".
        let old = note("");
        assert_eq!(old.edited_at, None);
        assert_eq!(old.restored_edited_at(), Some(updated));
        // Null: never edited, although `updated_at` moved (a recolour).
        let never = note(r#", "edited_at": null"#);
        assert_eq!(never.edited_at, Some(None));
        assert_eq!(never.restored_edited_at(), None);
        // A date: kept.
        let edited = note(r#", "edited_at": "2026-01-01T00:05:00Z""#);
        let at = "2026-01-01T00:05:00Z".parse::<Timestamp>().expect("date");
        assert_eq!(edited.restored_edited_at(), Some(at));

        // What this release writes always says which: null is written.
        let written = serde_json::to_value(&never).expect("json");
        assert!(
            written
                .get("edited_at")
                .is_some_and(serde_json::Value::is_null)
        );
        let from_note = BackupNote::from(Note {
            id: never.id,
            node_id: crate::id::NodeId(uuid::Uuid::from_u128(2)),
            owner_id: "alice".into(),
            body: "x".into(),
            color: "default".into(),
            created_at: never.created_at,
            updated_at: never.updated_at,
            edited_at: None,
            dated_at: Some(at),
            via_token: false,
            via_token_name: None,
        });
        assert_eq!(from_note.edited_at, Some(None));
        // Format 29: the date its author gave it. An older archive has none.
        assert_eq!(old.dated_at, None);
        assert_eq!(from_note.restorable_dated_at(updated), Some(at));
        // One the API would refuse (an edited archive) is left out.
        let before = at - crate::when::Duration::hours(1);
        assert_eq!(from_note.restorable_dated_at(before), None);
    }

    #[test]
    fn an_archive_with_repeating_tasks_restores_them_as_one_time_tasks() {
        // S5b (ONTOLOGY §9): formats 3 to 11 may carry a task's repeat rule
        // and, from format 5, which task scheduled which. Both are read
        // past, the rule migration 053 applied, and never written again.
        let json = r#"{
            "nodes": [], "edges": [], "tags": [], "notes": [], "attachments": [],
            "tasks": [{
                "id": "00000000-0000-0000-0000-000000000001",
                "node_id": null, "owner_id": "alice", "title": "water the plants",
                "status": "done", "priority": "medium",
                "focus_date": null, "due_date": "2026-11-01",
                "recurrence": "weekly", "sort_order": 0,
                "created_at": "2026-01-01T00:00:00Z",
                "updated_at": "2026-01-02T00:00:00Z",
                "completed_at": "2026-01-02T00:00:00Z"
            }, {
                "id": "00000000-0000-0000-0000-000000000002",
                "node_id": null, "owner_id": "alice", "title": "water the plants",
                "status": "open", "priority": "medium",
                "focus_date": null, "due_date": "2026-11-08",
                "recurrence": "a rule no release ever had", "sort_order": 0,
                "created_at": "2026-01-02T00:00:00Z",
                "updated_at": "2026-01-02T00:00:00Z"
            }],
            "recurrence_links": [{
                "task_id": "00000000-0000-0000-0000-000000000002",
                "parent_id": "00000000-0000-0000-0000-000000000001"
            }]
        }"#;
        let data: BackupData = serde_json::from_str(json).expect("an older archive");
        assert_eq!(data.tasks.len(), 2, "both tasks, each on its own");
        assert_eq!(
            data.tasks[0].due_date.map(|d| d.to_string()).as_deref(),
            Some("2026-11-01")
        );
        assert!(data.tasks[0].completed_at.is_some());

        let written = serde_json::to_value(&data).expect("json");
        assert!(
            written.get("recurrence_links").is_none(),
            "no links are written"
        );
        for task in written["tasks"].as_array().expect("tasks") {
            assert!(task.get("recurrence").is_none(), "{task}");
        }
    }

    /// Format 14 (S9): the archive carries which mentions are real, and a
    /// restore takes back only rows its own text and people back up.
    #[test]
    fn an_archive_carries_mentions_and_a_restore_takes_only_backed_ones() {
        use crate::id::{NodeId, NoteId, PersonId};
        use crate::mention::{BackupMention, mention_token};
        let older: BackupData = serde_json::from_str(
            r#"{"nodes":[],"edges":[],"tags":[],"notes":[],"tasks":[],"attachments":[]}"#,
        )
        .expect("an older archive");
        assert!(older.mentions.is_empty());

        let id = |n: u128| uuid::Uuid::from_u128(n);
        let (ada, bo, gone) = (PersonId(id(1)), PersonId(id(2)), PersonId(id(3)));
        let (node, other_node) = (NodeId(id(10)), NodeId(id(11)));
        let (note, bobs_note) = (NoteId(id(20)), NoteId(id(21)));
        let text = format!(
            "{} {} {}",
            mention_token("Ada", ada),
            mention_token("Bo", bo),
            mention_token("Gone", gone)
        );
        let data: BackupData = serde_json::from_value(serde_json::json!({
            "nodes": [
                { "id": node, "owner_id": "alice", "node_type": "article", "title": "A",
                  "slug": "a", "body": text, "metadata": {}, "status": "draft", "tags": [], "pinned": false,
                  "edge_count": 0,
                  "created_at": "2026-11-18T00:00:00Z", "updated_at": "2026-11-18T00:00:00Z" },
                { "id": other_node, "owner_id": "alice", "node_type": "article", "title": "B",
                  "slug": "b", "body": "no mention", "metadata": {}, "status": "draft", "tags": [], "pinned": false,
                  "edge_count": 0,
                  "created_at": "2026-11-18T00:00:00Z", "updated_at": "2026-11-18T00:00:00Z" }
            ],
            "edges": [], "tags": [], "tasks": [], "attachments": [],
            "notes": [
                { "id": note, "node_id": node, "owner_id": "alice", "body": text,
                  "created_at": "2026-11-18T00:00:00Z", "updated_at": "2026-11-18T00:00:00Z" },
                { "id": bobs_note, "node_id": node, "owner_id": "bob", "body": text,
                  "created_at": "2026-11-18T00:00:00Z", "updated_at": "2026-11-18T00:00:00Z" }
            ],
            "people": [
                { "id": ada, "owner_id": "alice", "display_name": "Ada", "emails": [], "phones": [],
                  "created_at": "2026-11-18T00:00:00Z", "updated_at": "2026-11-18T00:00:00Z" },
                { "id": bo, "owner_id": "bob", "display_name": "Bo", "emails": [], "phones": [],
                  "created_at": "2026-11-18T00:00:00Z", "updated_at": "2026-11-18T00:00:00Z" }
            ],
            "mentions": [
                { "node_id": node, "person_id": ada },
                { "node_id": node, "person_id": ada },
                { "node_id": node, "person_id": bo },
                { "node_id": node, "person_id": gone },
                { "node_id": other_node, "person_id": ada },
                { "node_id": id(99), "person_id": ada },
                { "note_id": note, "person_id": ada },
                { "note_id": note, "person_id": bo },
                { "note_id": bobs_note, "person_id": bo },
                { "note_id": id(98), "person_id": ada },
                { "node_id": node, "note_id": note, "person_id": ada },
                { "person_id": ada }
            ]
        }))
        .expect("an archive");
        let body = |node, person| BackupMention {
            node_id: Some(node),
            note_id: None,
            task_id: None,
            brief_node_id: None,
            person_id: person,
        };
        let on_note = |note, person| BackupMention {
            node_id: None,
            note_id: Some(note),
            task_id: None,
            brief_node_id: None,
            person_id: person,
        };
        assert_eq!(
            data.restorable_mentions(),
            [
                // Once; and Bo's on Alice's body (a co-editor's) stays.
                body(node, ada),
                body(node, bo),
                // A note's rows are its author's people only.
                on_note(note, ada),
                on_note(bobs_note, bo),
            ],
            "not: a person the archive lacks, a text without the token, \
             a node or note it lacks, both or neither of node and note"
        );
        let written = serde_json::to_value(&data).expect("json");
        assert_eq!(
            written["mentions"][0],
            serde_json::json!({ "node_id": node, "person_id": ada })
        );
    }

    /// Format 24 (#426): a task title's rows come back only where the
    /// title holds the token, the person is in the archive and the task
    /// comes back as a task (one with no node becomes a capture).
    #[test]
    fn a_task_titles_mentions_come_back_only_where_backed() {
        use crate::id::{PersonId, TaskId};
        use crate::mention::{BackupMention, mention_token};
        let id = |n: u128| uuid::Uuid::from_u128(n);
        let ada = PersonId(id(1));
        let (task, plain, loose) = (TaskId(id(30)), TaskId(id(31)), TaskId(id(32)));
        let titled = format!("Call {}", mention_token("Ada", ada));
        let a_task = |tid: TaskId, node: Option<uuid::Uuid>, title: &str| {
            serde_json::json!({
                "id": tid, "node_id": node, "owner_id": "alice", "title": title,
                "status": "open", "priority": "medium", "focus_date": null,
                "due_date": null, "sort_order": 0,
                "created_at": "2026-12-01T00:00:00Z", "updated_at": "2026-12-01T00:00:00Z"
            })
        };
        let data: BackupData = serde_json::from_value(serde_json::json!({
            "nodes": [], "edges": [], "tags": [], "notes": [], "attachments": [],
            "tasks": [
                a_task(task, Some(id(10)), &titled),
                a_task(plain, Some(id(10)), "Call nobody"),
                a_task(loose, None, &titled),
            ],
            "people": [
                { "id": ada, "owner_id": "alice", "display_name": "Ada", "emails": [], "phones": [],
                  "created_at": "2026-12-01T00:00:00Z", "updated_at": "2026-12-01T00:00:00Z" }
            ],
            "mentions": [
                { "task_id": task, "person_id": ada },
                { "task_id": task, "person_id": ada },
                { "task_id": plain, "person_id": ada },
                { "task_id": loose, "person_id": ada },
                { "task_id": id(99), "person_id": ada },
                { "task_id": task, "person_id": id(2) },
                { "node_id": id(10), "task_id": task, "person_id": ada }
            ]
        }))
        .expect("an archive");
        assert_eq!(
            data.restorable_mentions(),
            [BackupMention {
                node_id: None,
                note_id: None,
                task_id: Some(task),
                brief_node_id: None,
                person_id: ada,
            }]
        );
        let written = serde_json::to_value(&data).expect("json");
        assert_eq!(
            written["mentions"][0],
            serde_json::json!({ "task_id": task, "person_id": ada })
        );
    }

    /// Format 25 (#426, slice 2): a Brief's mention comes back only where
    /// the Brief does, on a restored node, and its text holds the token.
    #[test]
    fn a_briefs_mentions_come_back_only_where_backed() {
        use crate::id::{NodeId, PersonId};
        use crate::mention::{BackupMention, mention_token};
        let id = |n: u128| uuid::Uuid::from_u128(n);
        let ada = PersonId(id(1));
        let (node, plain, unrestored) = (NodeId(id(10)), NodeId(id(11)), NodeId(id(12)));
        let token = mention_token("Ada", ada);
        let a_node = |nid: NodeId| {
            serde_json::json!({
                "id": nid, "owner_id": "alice", "node_type": "project", "title": nid.0.to_string(),
                "slug": nid.0.to_string(), "body": "", "metadata": {}, "status": "draft",
                "tags": [], "pinned": false, "edge_count": 0,
                "created_at": "2026-12-01T00:00:00Z", "updated_at": "2026-12-01T00:00:00Z"
            })
        };
        let a_brief = |nid: NodeId, point: &str| {
            serde_json::json!({
                "node_id": nid, "headline": null, "pitch": "", "points": [point],
                "author_id": "alice", "stated_at": "2026-12-01T00:00:00Z",
                "updated_at": "2026-12-01T00:00:00Z"
            })
        };
        let data: BackupData = serde_json::from_value(serde_json::json!({
            "nodes": [a_node(node), a_node(plain)],
            "edges": [], "tags": [], "notes": [], "attachments": [], "tasks": [],
            "briefs": [
                a_brief(node, &format!("Call {token}")),
                a_brief(plain, "Call nobody"),
                a_brief(unrestored, &format!("Call {token}")),
            ],
            "people": [
                { "id": ada, "owner_id": "alice", "display_name": "Ada", "emails": [], "phones": [],
                  "created_at": "2026-12-01T00:00:00Z", "updated_at": "2026-12-01T00:00:00Z" }
            ],
            "mentions": [
                { "brief_node_id": node, "person_id": ada },
                { "brief_node_id": node, "person_id": ada },
                { "brief_node_id": plain, "person_id": ada },
                { "brief_node_id": unrestored, "person_id": ada },
                { "brief_node_id": node, "person_id": id(2) },
                { "node_id": node, "brief_node_id": node, "person_id": ada }
            ]
        }))
        .expect("an archive");
        assert_eq!(
            data.restorable_mentions(),
            [BackupMention {
                node_id: None,
                note_id: None,
                task_id: None,
                brief_node_id: Some(node),
                person_id: ada,
            }]
        );
        let written = serde_json::to_value(&data).expect("json");
        assert_eq!(
            written["mentions"][0],
            serde_json::json!({ "brief_node_id": node, "person_id": ada })
        );
    }

    /// Format 15 (S8c): the archive carries the aliases a merge leaves,
    /// and a mention whose text holds the old id is still backed.
    #[test]
    fn an_archive_carries_aliases_and_a_restore_takes_only_sound_ones() {
        use crate::id::{NodeId, NoteId, PersonId};
        use crate::mention::{BackupAlias, BackupMention, mention_token};
        assert_eq!(SCHEMA_VERSION, 29);
        let older: BackupData = serde_json::from_str(
            r#"{"nodes":[],"edges":[],"tags":[],"notes":[],"tasks":[],"attachments":[],"mentions":[]}"#,
        )
        .expect("a format-14 archive");
        assert!(older.person_aliases.is_empty());
        assert!(older.restorable_aliases().is_empty());

        let id = |n: u128| uuid::Uuid::from_u128(n);
        // Ada was kept; `was` went into her. Bo is another account's.
        let (ada, bo, was, nobody) = (
            PersonId(id(1)),
            PersonId(id(2)),
            PersonId(id(3)),
            PersonId(id(4)),
        );
        let (node, plain) = (NodeId(id(10)), NodeId(id(11)));
        let note = NoteId(id(20));
        let old_token = mention_token("Ada B.", was);
        let when = "2026-11-19T00:00:00Z";
        let data: BackupData = serde_json::from_value(serde_json::json!({
            "nodes": [
                { "id": node, "owner_id": "alice", "node_type": "article", "title": "A",
                  "slug": "a", "body": old_token, "metadata": {}, "status": "draft", "tags": [],
                  "pinned": false, "edge_count": 0, "created_at": when, "updated_at": when },
                { "id": plain, "owner_id": "alice", "node_type": "article", "title": "B",
                  "slug": "b", "body": "no mention", "metadata": {}, "status": "draft", "tags": [],
                  "pinned": false, "edge_count": 0, "created_at": when, "updated_at": when }
            ],
            "edges": [], "tags": [], "tasks": [], "attachments": [],
            "notes": [
                { "id": note, "node_id": node, "owner_id": "alice", "body": old_token,
                  "created_at": when, "updated_at": when }
            ],
            "people": [
                { "id": ada, "owner_id": "alice", "display_name": "Ada", "emails": [], "phones": [],
                  "created_at": when, "updated_at": when },
                { "id": bo, "owner_id": "bob", "display_name": "Bo", "emails": [], "phones": [],
                  "created_at": when, "updated_at": when }
            ],
            "mentions": [
                { "node_id": node, "person_id": ada },
                { "note_id": note, "person_id": ada },
                { "node_id": plain, "person_id": ada },
                { "node_id": node, "person_id": bo }
            ],
            "person_aliases": [
                { "old_id": was, "person_id": ada, "merged_at": when },
                // The same old id again, for someone else.
                { "old_id": was, "person_id": bo, "merged_at": when },
                // To a person the archive lacks.
                { "old_id": id(5), "person_id": nobody, "merged_at": when },
                // The id of someone who is in the archive.
                { "old_id": bo, "person_id": ada, "merged_at": when }
            ]
        }))
        .expect("an archive");
        let when: Timestamp = when.parse().expect("a time");
        assert_eq!(
            data.restorable_aliases(),
            [BackupAlias {
                old_id: was,
                person_id: ada,
                merged_at: when
            }]
        );
        // The rows for Ada are backed by the old id in the text. Bo's is
        // not: the alias is Ada's, and the text holds no token of his.
        assert_eq!(
            data.restorable_mentions(),
            [
                BackupMention {
                    node_id: Some(node),
                    note_id: None,
                    task_id: None,
                    brief_node_id: None,
                    person_id: ada
                },
                BackupMention {
                    node_id: None,
                    note_id: Some(note),
                    task_id: None,
                    brief_node_id: None,
                    person_id: ada
                },
            ]
        );
        // Without the aliases, as an older release reads it: no row.
        let mut without = data.clone();
        without.person_aliases.clear();
        assert!(without.restorable_mentions().is_empty());
    }

    /// Format 13 (S5d): the archive carries which task waits for which.
    /// An older archive has no such list and reads as none.
    #[test]
    fn an_archive_carries_task_dependencies_and_an_older_one_has_none() {
        let older: BackupData = serde_json::from_str(
            r#"{"nodes":[],"edges":[],"tags":[],"notes":[],"tasks":[],"attachments":[]}"#,
        )
        .expect("an older archive");
        assert!(older.task_dependencies.is_empty());

        let link = crate::task_dependency::TaskDependency {
            task_id: crate::id::TaskId(uuid::Uuid::from_u128(1)),
            depends_on_id: crate::id::TaskId(uuid::Uuid::from_u128(2)),
            created_at: Timestamp::UNIX_EPOCH,
        };
        let data = BackupData {
            task_dependencies: vec![link.clone()],
            ..BackupData::default()
        };
        let written = serde_json::to_value(&data).expect("json");
        assert_eq!(
            written["task_dependencies"][0],
            serde_json::json!({
                "task_id": "00000000-0000-0000-0000-000000000001",
                "depends_on_id": "00000000-0000-0000-0000-000000000002",
                "created_at": "1970-01-01T00:00:00Z"
            })
        );
        let back: BackupData = serde_json::from_value(written).expect("reads back");
        assert_eq!(back.task_dependencies, vec![link]);
    }

    fn live_task() -> Task {
        serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::from_u128(1), "node_id": uuid::Uuid::from_u128(2),
            "owner_id": "alice", "title": "call the bank", "status": "done",
            "priority": "high", "focus_date": "2026-11-02", "due_date": "2026-11-03",
            "sort_order": 4, "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-02T00:00:00Z", "completed_at": "2026-01-02T00:00:00Z",
        }))
        .expect("a task")
    }

    /// S5c: the archive's task type differs from `Task` only in allowing
    /// no node. What it writes for a live task is, key for key, what
    /// `Task` writes, so an archive made by this release is one the
    /// release before reads (the format is still 12).
    #[test]
    fn an_archived_task_is_written_exactly_as_the_task_itself() {
        // Once with every optional field set, once with none: a field
        // left out when empty would differ only in the second.
        let full = live_task();
        let bare = Task {
            status: TaskStatus::Open,
            focus_date: None,
            due_date: None,
            completed_at: None,
            ..full.clone()
        };
        for task in [full, bare] {
            let as_task = serde_json::to_string(&task).expect("json");
            let archived = serde_json::to_string(&BackupTask::from(task.clone())).expect("json");
            assert_eq!(archived, as_task);
            // And what it wrote is a task again.
            let back: Task = serde_json::from_str(&archived).expect("a task");
            assert_eq!(back.node_id, task.node_id);
        }
    }

    #[test]
    fn an_archived_task_may_have_no_node_and_keeps_a_date_only_when_done() {
        // An archive made before S5c: `node_id` null, or (hand-edited)
        // missing. Format 8 or older: no `completed_at`, and `in_progress`.
        let old = |node: &str| -> BackupTask {
            serde_json::from_str(&format!(
                r#"{{"id": "00000000-0000-0000-0000-000000000001", {node}
                    "owner_id": "alice", "title": "old", "status": "in_progress",
                    "priority": "medium", "focus_date": null, "due_date": null,
                    "recurrence": null, "sort_order": 0,
                    "created_at": "2026-01-01T00:00:00Z",
                    "updated_at": "2026-01-01T00:00:00Z"}}"#
            ))
            .expect("an old archive's task")
        };
        for task in [old(r#""node_id": null,"#), old("")] {
            assert_eq!(task.node_id, None);
            assert_eq!(task.status, TaskStatus::Open);
            assert_eq!(task.completed_at, None);
        }

        // A restore keeps a completion date on a done task only.
        let at = Timestamp::now();
        let task = BackupTask::from(live_task());
        for (status, kept) in [
            (TaskStatus::Done, Some(at)),
            (TaskStatus::Open, None),
            (TaskStatus::Waiting, None),
            (TaskStatus::Cancelled, None),
        ] {
            let t = BackupTask {
                status,
                completed_at: Some(at),
                ..task.clone()
            };
            assert_eq!(t.restorable_completed_at(), kept, "{:?}", t.status);
        }
        let never_dated = BackupTask {
            completed_at: None,
            ..task
        };
        assert_eq!(
            never_dated.restorable_completed_at(),
            None,
            "a done task from before S5a keeps its empty date"
        );
    }

    /// #467: an older archive's tasks have no flag, and a restore keeps
    /// one only on an Open task (migration 081's CHECK).
    #[test]
    fn a_restore_keeps_a_decision_flag_on_an_open_task_only() {
        let day = crate::when::ymd(2026, 12, 13).expect("date");
        let task = BackupTask::from(live_task());
        let mut v = serde_json::to_value(&task).expect("json");
        v.as_object_mut().expect("object").remove("decision_since");
        let older: BackupTask = serde_json::from_value(v).expect("an older archive's task");
        assert_eq!(older.decision_since, None);
        for (status, kept) in [
            (TaskStatus::Open, Some(day)),
            (TaskStatus::Waiting, None),
            (TaskStatus::Done, None),
            (TaskStatus::Cancelled, None),
        ] {
            let t = BackupTask {
                status,
                decision_since: Some(day),
                ..task.clone()
            };
            assert_eq!(t.restorable_decision_since(), kept, "{:?}", t.status);
        }
    }

    #[test]
    fn an_archive_with_share_tokens_still_restores() {
        // Archives made before #147 carry `share_tokens`; the field is gone,
        // and restoring must not fail on it.
        let json = r#"{
            "nodes": [], "edges": [], "tags": [], "notes": [], "tasks": [],
            "attachments": [],
            "share_tokens": [{
                "id": "00000000-0000-0000-0000-000000000001",
                "node_id": "00000000-0000-0000-0000-000000000002",
                "token": "00000000-0000-0000-0000-000000000003",
                "created_by": "someone",
                "created_at": "2026-01-01T00:00:00Z",
                "expires_at": null
            }]
        }"#;
        let data: BackupData = serde_json::from_str(json).expect("old archive must parse");
        assert!(data.nodes.is_empty() && data.permissions.is_empty());
        assert!(data.activity.is_empty(), "no activity in an old archive");
        // What format 5 added is absent, not empty: restore must leave the
        // live templates, presets, prefs and webhooks alone.
        assert!(data.node_templates.is_none() && data.search_presets.is_none());
        assert!(data.editor_prefs.is_none() && data.webhooks.is_none());
        // Format 8's Focus too: absent, so restore keeps the live entries.
        assert!(data.focus.is_none());
    }

    #[test]
    fn an_archives_focus_is_absent_or_a_list_never_both() {
        let base = r#""nodes": [], "edges": [], "tags": [], "notes": [], "tasks": [],
            "attachments": []"#;
        let empty: BackupData =
            serde_json::from_str(&format!(r#"{{ {base}, "focus": [] }}"#)).expect("empty list");
        assert_eq!(empty.focus, Some(Vec::new()), "a list, even an empty one");
        let one: BackupData = serde_json::from_str(&format!(
            r#"{{ {base}, "focus": [{{
                "subject_id": "alice",
                "node_id": "00000000-0000-0000-0000-000000000002",
                "position": 3,
                "added_at": "2026-11-11T00:00:00Z"
            }}] }}"#
        ))
        .expect("one entry");
        let entry = &one.focus.as_deref().expect("a list")[0];
        assert_eq!((entry.subject_id.as_str(), entry.position), ("alice", 3));
        assert_eq!(entry.why_now, None, "the why-line is optional");
    }

    fn attachment(node: Uuid, name: &str, size: i64) -> Attachment {
        Attachment {
            id: AttachmentId(Uuid::new_v4()),
            node_id: NodeId(node),
            filename: name.into(),
            content_type: "image/png".into(),
            size_bytes: size,
            s3_key: format!("{node}/{}/{name}", Uuid::new_v4()),
            created_at: Timestamp::now(),
        }
    }

    #[test]
    fn two_attachments_with_one_name_have_their_own_entries() {
        // #281: two pasted `image.png` on one node.
        let node = Uuid::new_v4();
        let atts = [
            attachment(node, "image.png", 10),
            attachment(node, "image.png", 20),
        ];
        let (p0, p1) = (
            attachment_entry_path(atts[0].id),
            attachment_entry_path(atts[1].id),
        );
        assert_ne!(p0, p1);
        assert!(!p0.contains("image.png"), "no file name in the path");
        // Archive order doesn't matter for format-5 paths.
        let entries = [(p1.as_str(), 20), (p0.as_str(), 10)];
        assert_eq!(
            match_attachment_entries(&atts, &entries),
            vec![Some(1), Some(0)]
        );
    }

    #[test]
    fn an_old_archives_shared_path_pairs_up_in_order() {
        // Formats 3 and 4: both entries have the same path, in the order of
        // `attachments`. Restore used to send both to the first one's key.
        let node = Uuid::new_v4();
        let other = Uuid::new_v4();
        let atts = [
            attachment(node, "image.png", 10),
            attachment(other, "notes.pdf", 5),
            attachment(node, "image.png", 10),
        ];
        let shared = format!("attachments/{node}/image.png");
        let alone = format!("attachments/{other}/notes.pdf");
        let entries = [
            (shared.as_str(), 10),
            (alone.as_str(), 5),
            (shared.as_str(), 10),
        ];
        assert_eq!(
            match_attachment_entries(&atts, &entries),
            vec![Some(0), Some(1), Some(2)]
        );
    }

    #[test]
    fn a_missing_old_entry_is_matched_by_length_or_not_at_all() {
        let node = Uuid::new_v4();
        let shared = format!("attachments/{node}/image.png");
        // The backup skipped one of two files it couldn't fetch. The lengths
        // differ, so the one entry is the second attachment's.
        let atts = [
            attachment(node, "image.png", 10),
            attachment(node, "image.png", 20),
        ];
        assert_eq!(
            match_attachment_entries(&atts, &[(shared.as_str(), 20)]),
            vec![Some(1)]
        );
        // Same length: it could be either, so it is uploaded to neither.
        let same = [
            attachment(node, "image.png", 10),
            attachment(node, "image.png", 10),
        ];
        assert_eq!(
            match_attachment_entries(&same, &[(shared.as_str(), 10)]),
            vec![None]
        );
        // A length that fits nothing, and a path no attachment has.
        assert_eq!(
            match_attachment_entries(&atts, &[(shared.as_str(), 99), ("attachments/x/y", 1)]),
            vec![None, None]
        );
    }

    /// A webhook as a format-5 or -6 archive holds it: with its address.
    fn webhook(is_active: bool, had_secret: bool) -> BackupWebhook {
        BackupWebhook {
            id: WebhookId(Uuid::new_v4()),
            owner_id: "someone".into(),
            url: Some("https://example.com/hook".into()),
            events: vec!["node.created".into()],
            is_active,
            had_secret,
            created_at: Timestamp::now(),
            updated_at: Timestamp::now(),
        }
    }

    #[test]
    fn a_webhook_that_signed_comes_back_switched_off() {
        assert!(
            webhook(true, false).restored_active(),
            "unsigned: as it was"
        );
        assert!(
            !webhook(true, true).restored_active(),
            "signed: off until re-keyed"
        );
        assert!(!webhook(false, false).restored_active());
        assert!(!webhook(false, true).restored_active());
        let data = BackupData {
            webhooks: Some(vec![
                webhook(true, true),
                webhook(true, false),
                webhook(false, true),
            ]),
            ..BackupData::default()
        };
        assert_eq!(
            data.webhooks_switched_off(),
            1,
            "only the active signed one changes"
        );
        assert_eq!(BackupData::default().webhooks_switched_off(), 0);
    }

    /// SECURITY (owner decision, 2026-11-10): a webhook's address can be a
    /// credential, so it is never written, and a webhook without one comes
    /// back switched off unless a live one still has it.
    #[test]
    fn an_archived_webhook_has_no_address_and_comes_back_switched_off() {
        let hook = webhook(true, false);
        let json = serde_json::to_string(&hook).expect("serialises");
        assert!(!json.contains("example.com"), "{json}");
        assert!(!json.contains("url"), "{json}");

        let read: BackupWebhook = serde_json::from_str(&json).expect("parses");
        assert_eq!(read.url, None);
        assert!(!read.restored_active(), "no address: off");
        assert!(read.restored_active_over_live(false), "the live one has it");
        let data = BackupData {
            webhooks: Some(vec![read]),
            ..BackupData::default()
        };
        assert_eq!(data.webhooks_switched_off(), 1);

        // A signed one needs the live secret too; one that was off stays off.
        let signed = BackupWebhook {
            url: None,
            ..webhook(true, true)
        };
        assert!(signed.restored_active_over_live(true));
        assert!(!signed.restored_active_over_live(false));
        assert!(!webhook(false, false).restored_active_over_live(true));

        // An older archive holds the address, and it is still read.
        let older = r#"{"id":"00000000-0000-0000-0000-000000000001","owner_id":"o",
            "url":"https://example.com/hook","events":[],"is_active":true,
            "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z"}"#;
        let read: BackupWebhook = serde_json::from_str(older).expect("parses");
        assert_eq!(read.url.as_deref(), Some("https://example.com/hook"));
        assert!(read.restored_active());
        assert!(WEBHOOK_URL_NOT_IN_BACKUP.ends_with(".invalid/"));
    }

    #[test]
    fn an_archived_webhook_has_no_secret_field() {
        // The type is the guard: nothing can put a secret into data.json.
        let json = serde_json::to_value(webhook(true, true)).expect("serialises");
        let keys: Vec<&str> = json
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        assert!(
            !keys
                .iter()
                .any(|k| k.contains("secret") && *k != "had_secret"),
            "{keys:?}"
        );
        // An archive that somehow carries one is read without it.
        let with_secret = r#"{"id":"00000000-0000-0000-0000-000000000001","owner_id":"o",
            "url":"https://example.com","events":[],"is_active":true,"had_secret":true,
            "secret":"s3cr3t","created_at":"2026-01-01T00:00:00Z",
            "updated_at":"2026-01-01T00:00:00Z"}"#;
        let read: BackupWebhook = serde_json::from_str(with_secret).expect("parses");
        assert!(!format!("{read:?}").contains("s3cr3t"));
    }

    #[test]
    fn an_activity_action_this_build_does_not_know_still_parses() {
        // A newer release may have written an action this build has never
        // heard of; the archive must stay readable and keep it verbatim.
        let json = r#"{
            "nodes": [], "edges": [], "tags": [], "notes": [], "tasks": [],
            "attachments": [],
            "activity": [{
                "id": "00000000-0000-0000-0000-000000000001",
                "node_id": "00000000-0000-0000-0000-000000000002",
                "subject_id": "someone",
                "action": "an_action_from_the_future",
                "metadata": {"k": "v"},
                "created_at": "2026-01-01T00:00:00Z"
            }]
        }"#;
        let data: BackupData = serde_json::from_str(json).expect("archive must parse");
        assert_eq!(data.activity.len(), 1);
        assert_eq!(data.activity[0].action, "an_action_from_the_future");
    }

    fn job(created_by: &str, minutes_ago: i64) -> BackupJob {
        BackupJob {
            id: Uuid::new_v4(),
            created_by: created_by.into(),
            created_at: Timestamp::now() - Duration::minutes(minutes_ago),
            size_bytes: 1,
            s3_key: "backups/x.tar.gz".into(),
            node_count: 0,
            edge_count: 0,
            tag_count: 0,
            note_count: 0,
            task_count: 0,
            attachment_count: 0,
            comment: None,
        }
    }

    #[test]
    fn only_automatic_backups_past_the_newest_are_pruned() {
        // 12 automatic (0 = newest … 11 = oldest) and 2 by an admin, both
        // older than every automatic one.
        let automatic: Vec<BackupJob> = (0..12).map(|m| job(AUTOMATIC_ACTOR, m)).collect();
        let mut jobs = vec![job("f1eb2590-admin", 100), job("f1eb2590-admin", 200)];
        jobs.extend(automatic.iter().rev().cloned()); // order must not matter
        let pruned = automatic_to_prune(&jobs, 10);
        assert_eq!(pruned, vec![automatic[10].id, automatic[11].id]);
    }

    #[test]
    fn nothing_is_pruned_at_or_under_the_limit() {
        let jobs: Vec<BackupJob> = (0..10).map(|m| job(AUTOMATIC_ACTOR, m)).collect();
        assert!(automatic_to_prune(&jobs, AUTOMATIC_KEPT).is_empty());
        assert!(automatic_to_prune(&[], AUTOMATIC_KEPT).is_empty());
    }

    #[test]
    fn the_number_kept_is_the_admins_choice_within_its_range_or_the_default() {
        let none = BackupSettings::from_stored(None);
        assert_eq!((none.automatic_kept, none.chosen), (10, false));
        assert_eq!(none.kept(), AUTOMATIC_KEPT);
        let three = BackupSettings::from_stored(Some(3));
        assert_eq!(
            (three.kept(), three.chosen, three.default_kept),
            (3, true, 10)
        );
        // A row no route could write reads as no choice: never fewer kept.
        for bad in [0, -1, 101, i32::MAX, i32::MIN] {
            assert_eq!(BackupSettings::from_stored(Some(bad)), none, "{bad}");
        }
        let input = |n| BackupSettingsInput { automatic_kept: n };
        assert_eq!(input(None).checked(), Ok(None));
        assert_eq!(input(Some(1)).checked(), Ok(Some(1)));
        assert_eq!(input(Some(100)).checked(), Ok(Some(100)));
        for bad in [0, 101, u16::MAX] {
            assert_eq!(
                input(Some(bad)).checked(),
                Err("keep between 1 and 100 automatic backups".to_string())
            );
        }
    }

    #[test]
    fn an_admin_backup_is_not_automatic() {
        assert!(job(AUTOMATIC_ACTOR, 0).is_automatic());
        assert!(!job("f1eb2590-0091-70e4-d9b3-24e4a23d24d1", 0).is_automatic());
    }
}
