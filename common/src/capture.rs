//! Captures (ONTOLOGY §9.1, #234): transient, unclassified input held in
//! the Inbox until it is processed into exactly one destination or
//! deliberately deleted.
//!
//! A capture is owner-only, with no admin bypass (owner decision,
//! 2026-10-31): it is personal input that hasn't become anything yet. It
//! is in backups, and in no one else's lists, search, export or webhooks.

use crate::when::{Date, Strf, TimeOfDay, Timestamp};
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::backup::{BackupNote, BackupTask};
use crate::id::{CaptureId, NodeId, NoteId, TaskId};
use crate::node::NodeType;
use crate::task::{TaskPriority, TaskStatus};

/// The longest a capture may be, in characters (the database's CHECK).
pub const MAX_LEN: usize = 10_000;

/// The paper colour of a capture's sticky note (#273). The keys are the
/// notes' palette (`note::CreateNoteRequest::color`), so there is nothing
/// new to learn, but here it is a closed set: an unknown key is refused at
/// the door (a 422) instead of stored, and the database CHECK
/// (migration 045) holds the same list. `Default` is the classic sticky
/// yellow every capture had before, so existing captures keep their look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum CaptureColor {
    #[default]
    Default,
    Amber,
    Rose,
    Lime,
    Sky,
    Violet,
}

impl CaptureColor {
    /// Every colour, in the order the picker shows them.
    pub const ALL: [Self; 6] = [
        Self::Default,
        Self::Amber,
        Self::Rose,
        Self::Lime,
        Self::Sky,
        Self::Violet,
    ];

    /// The stored key (the same as the JSON one).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Amber => "amber",
            Self::Rose => "rose",
            Self::Lime => "lime",
            Self::Sky => "sky",
            Self::Violet => "violet",
        }
    }

    /// The colour stored under `key`. Anything else reads as the default
    /// paper: the database CHECK keeps other keys out, so this only
    /// matters for a hand-edited row.
    #[must_use]
    pub fn from_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|c| c.as_str() == key)
            .unwrap_or_default()
    }

    /// The colour's name, for the picker's accessible labels: colour is
    /// never the only signal (#240).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Yellow",
            Self::Amber => "Amber",
            Self::Rose => "Rose",
            Self::Lime => "Lime",
            Self::Sky => "Sky",
            Self::Violet => "Violet",
        }
    }
}

/// One capture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Capture {
    pub id: CaptureId,
    pub owner_id: String,
    pub body: String,
    /// The sticky note's paper (#273). Absent in archives made before it,
    /// which restore as the default yellow.
    #[serde(default)]
    pub color: CaptureColor,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// The people its text mentions, as its reader may be told them
    /// (#426, slice 3): only the **reader's own** People, worked out when
    /// the route answers (`MentionRepo::own_names`). Never stored, never
    /// in a backup.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<crate::mention::MentionName>,
}

/// `POST /captures` and `PATCH /captures/{id}`. The limit counts
/// characters, like the database's `char_length` CHECK; garde's plain
/// `length` counts bytes, which refused long non-ASCII captures.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, Validate)]
pub struct CaptureRequest {
    #[garde(length(chars, min = 1, max = MAX_LEN))]
    pub body: String,
    /// The paper colour (#273). Absent: the default yellow on create, and
    /// unchanged on an edit, so a client that only rewords (or predates
    /// colours) never resets it.
    #[garde(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<CaptureColor>,
}

/// The longest title a Task may have, in characters (`node_tasks`'
/// CHECK). A node's title also passes `CreateNodeRequest`'s own check,
/// which the API applies on top.
pub const TITLE_MAX_LEN: usize = 500;

/// `POST /captures/{id}/convert` (#234, ONTOLOGY §9.1): the one thing a
/// capture becomes. Its text is copied or reworded by the user; the
/// capture is then deleted, with no link back to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "into", rename_all = "snake_case")]
pub enum ConvertCaptureRequest {
    /// A new node of any kind, optionally with its home (a `contains`
    /// link from `home`).
    Node {
        node_type: NodeType,
        title: String,
        #[serde(default)]
        body: Option<String>,
        #[serde(default)]
        home: Option<NodeId>,
    },
    /// A note on an existing node (§9.2).
    Note { node_id: NodeId, body: String },
    /// A Task in a Project (§9.3: a Task needs its Project).
    Task {
        node_id: NodeId,
        title: String,
        #[serde(default)]
        due_date: Option<Date>,
        #[serde(default)]
        priority: Option<TaskPriority>,
    },
    /// An Event (S11a, §11): on a Project or an Area, or on no node.
    /// The text beyond its title, if any, becomes the event's text.
    Event {
        title: String,
        on_day: Date,
        #[serde(default)]
        #[schema(value_type = Option<String>)]
        at_time: Option<TimeOfDay>,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        body: Option<String>,
        #[serde(default)]
        node_id: Option<NodeId>,
    },
}

impl ConvertCaptureRequest {
    /// The request with its text trimmed, or why it can't be saved. Limits
    /// count characters, as the database's CHECKs do. An empty node body
    /// becomes `None`.
    ///
    /// # Errors
    /// The 422 message: a blank or over-long title or note.
    pub fn checked(self) -> Result<Self, String> {
        fn text(s: &str, what: &str, max: usize) -> Result<String, String> {
            let t = s.trim();
            if t.is_empty() {
                return Err(format!("{what} can't be empty"));
            }
            if t.chars().count() > max {
                return Err(format!("{what} is longer than {max} characters"));
            }
            Ok(t.to_string())
        }
        Ok(match self {
            Self::Node {
                node_type,
                title,
                body,
                home,
            } => Self::Node {
                node_type,
                title: text(&title, "the title", TITLE_MAX_LEN)?,
                body: body.map(|b| b.trim().to_string()).filter(|b| !b.is_empty()),
                home,
            },
            Self::Note { node_id, body } => Self::Note {
                node_id,
                body: text(&body, "the note", MAX_LEN)?,
            },
            Self::Task {
                node_id,
                title,
                due_date,
                priority,
            } => Self::Task {
                node_id,
                title: text(&title, "the title", TITLE_MAX_LEN)?,
                due_date,
                priority,
            },
            // An event's own rules, so a converted one is exactly what a
            // save would have stored.
            Self::Event {
                title,
                on_day,
                at_time,
                label,
                body,
                node_id,
            } => {
                let clean = crate::event::normalize(crate::event::EventInput {
                    title,
                    on_day,
                    at_time,
                    label,
                    body,
                    node_id,
                })
                .map_err(|e| e.to_string())?;
                Self::Event {
                    title: clean.title,
                    on_day: clean.on_day,
                    at_time: clean.at_time,
                    label: clean.label,
                    body: clean.body,
                    node_id: clean.node_id,
                }
            }
        })
    }
}

/// What a capture became: enough for the Inbox's toast to name it and
/// open it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "into", rename_all = "snake_case")]
pub enum Converted {
    Node {
        id: NodeId,
    },
    Note {
        id: NoteId,
        node_id: NodeId,
    },
    Task {
        id: TaskId,
        node_id: NodeId,
    },
    Event {
        id: crate::id::EventId,
        #[serde(default)]
        node_id: Option<NodeId>,
    },
}

/// How the convert dialog prefills a title and a body from a capture: its
/// first non-blank line is the title, the rest (if any) the body. Nothing
/// is cut: a first line over [`TITLE_MAX_LEN`] stays whole, for the user
/// to reword (owner decision, #234).
#[must_use]
pub fn split_title(text: &str) -> (String, Option<String>) {
    let text = text.trim();
    match text.split_once('\n') {
        Some((first, rest)) => {
            let rest = rest.trim();
            (
                first.trim().to_string(),
                (!rest.is_empty()).then(|| rest.to_string()),
            )
        }
        None => (text.to_string(), None),
    }
}

/// A note with no node becomes a capture (#234): migration 043's rule, kept
/// here for restoring archives made before it (format 3). Same id, owner,
/// text and times. `None` for a note that has a node.
#[must_use]
pub fn from_nodeless_note(note: &BackupNote) -> Option<Capture> {
    note.node_id.is_none().then(|| Capture {
        id: CaptureId(note.id.0),
        owner_id: note.owner_id.clone(),
        body: note.body.clone(),
        // 043 moved only default-coloured notes, and a capture's default
        // is its own paper: a note's colour doesn't carry over.
        color: CaptureColor::Default,
        created_at: note.created_at,
        updated_at: note.updated_at,
        mentions: Vec::new(),
    })
}

/// The lead of a loose task's due date: the calendar's wording
/// ([`dated`]) with the year, since the task may be an old one.
/// Migration 054 writes the same with `to_char(.., 'Dy FMDD Mon YYYY')`.
const LOOSE_TASK_DUE: &str = "%a %-d %b %Y";

/// What a task with no Project says as a capture (S5c, ONTOLOGY §9.3 and
/// §9.1: "the role of the orphan is played by a capture"). Migration 054
/// applies the same rule in SQL, and the pg test holds the two together.
///
/// - Still to do (open or waiting): the title, led by its due date if it
///   has one ("Fri 7 Nov 2025: call the bank").
/// - Finished: the title marked "Done: " or "Cancelled: ", so it doesn't
///   read as new work. Its due date is not carried.
///
/// The title goes in as it is. No trimming: Postgres and Rust don't agree
/// on what whitespace is, and a title of spaces must not become an empty
/// capture, which the database refuses.
///
/// A capture has no place for priority, My Day, the order in a list or
/// the completion date: those are not carried.
#[must_use]
pub fn nodeless_task_text(title: &str, status: &TaskStatus, due: Option<Date>) -> String {
    match (status, due) {
        (TaskStatus::Done | TaskStatus::Cancelled, _) => format!("{}: {title}", status.label()),
        (TaskStatus::Open | TaskStatus::Waiting, Some(due)) => {
            format!("{}: {title}", due.strf(LOOSE_TASK_DUE))
        }
        (TaskStatus::Open | TaskStatus::Waiting, None) => title.to_string(),
    }
}

/// A task with no Project becomes a capture (S5c): migration 054's rule,
/// kept here for restoring an archive that still holds one. Same id,
/// owner and times; the text is [`nodeless_task_text`]. `None` for a task
/// that has a node.
#[must_use]
pub fn from_nodeless_task(task: &BackupTask) -> Option<Capture> {
    task.node_id.is_none().then(|| Capture {
        id: CaptureId(task.id.0),
        owner_id: task.owner_id.clone(),
        body: nodeless_task_text(&task.title, &task.status, task.due_date),
        color: CaptureColor::Default,
        created_at: task.created_at,
        updated_at: task.updated_at,
        mentions: Vec::new(),
    })
}

/// The calendar's capture for a day (#234): a capture has no date, so the
/// date leads its text and nothing the user picked is lost ("Fri 7 Nov:
/// call the bank").
#[must_use]
pub fn dated(date: Date, text: &str) -> String {
    format!("{}: {}", date.strf("%a %-d %b"), text.trim())
}

/// How long a capture has waited, for its age tag (#240): the wall shows
/// staleness so Inbox Zero stays visible. Buckets round down: 13 days is
/// "1w", 59 days is "1mo".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureAge {
    /// Under a day old, or stamped in the future (clock skew).
    Today,
    Days(i64),
    Weeks(i64),
    Months(i64),
    Years(i64),
}

/// A capture this old or older is stale: the card says so beyond its tag.
pub const STALE_AFTER_DAYS: i64 = 7;

impl CaptureAge {
    /// The age of a capture made at `created`, seen at `now`.
    #[must_use]
    pub fn between(created: Timestamp, now: Timestamp) -> Self {
        let days = (now - created).whole_days();
        match days {
            d if d < 1 => Self::Today,
            d if d < 7 => Self::Days(d),
            d if d < 30 => Self::Weeks(d / 7),
            d if d < 365 => Self::Months(d / 30),
            d => Self::Years(d / 365),
        }
    }

    /// The compact tag on the card: "today", "3d", "2w", "4mo", "1y".
    #[must_use]
    pub fn tag(self) -> String {
        match self {
            Self::Today => "today".to_string(),
            Self::Days(n) => format!("{n}d"),
            Self::Weeks(n) => format!("{n}w"),
            Self::Months(n) => format!("{n}mo"),
            Self::Years(n) => format!("{n}y"),
        }
    }

    /// The same age in words, for screen readers and the tooltip:
    /// "captured today", "captured 3 weeks ago".
    #[must_use]
    pub fn describe(self) -> String {
        let (n, unit) = match self {
            Self::Today => return "captured today".to_string(),
            Self::Days(n) => (n, "day"),
            Self::Weeks(n) => (n, "week"),
            Self::Months(n) => (n, "month"),
            Self::Years(n) => (n, "year"),
        };
        let s = if n == 1 { "" } else { "s" };
        format!("captured {n} {unit}{s} ago")
    }

    /// Whether the capture has waited at least [`STALE_AFTER_DAYS`].
    #[must_use]
    pub fn is_stale(self) -> bool {
        match self {
            Self::Today => false,
            Self::Days(d) => d >= STALE_AFTER_DAYS,
            Self::Weeks(_) | Self::Months(_) | Self::Years(_) => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::{NodeId, NoteId};
    use crate::when::Duration;

    fn note(node: Option<u128>) -> BackupNote {
        let at = Timestamp::utc(2026, 10, 1, 9, 0, 0).expect("date");
        BackupNote {
            id: NoteId(uuid::Uuid::from_u128(7)),
            node_id: node.map(|n| NodeId(uuid::Uuid::from_u128(n))),
            owner_id: "alice".into(),
            body: "an idea".into(),
            color: "default".into(),
            created_at: at,
            updated_at: at,
            edited_at: None,
            dated_at: None,
        }
    }

    fn age(days: i64, hours: i64) -> CaptureAge {
        let now = Timestamp::utc(2026, 11, 1, 12, 0, 0).expect("date");
        let created = now - Duration::days(days) - Duration::hours(hours);
        CaptureAge::between(created, now)
    }

    #[test]
    fn capture_age_buckets_round_down() {
        let cases = [
            (0, 0, "today"),
            (0, 23, "today"),
            (1, 0, "1d"),
            (6, 23, "6d"),
            (7, 0, "1w"),
            (13, 0, "1w"),
            (29, 23, "4w"),
            (30, 0, "1mo"),
            (59, 0, "1mo"),
            (364, 0, "12mo"),
            (365, 0, "1y"),
            (800, 0, "2y"),
        ];
        for (d, h, want) in cases {
            assert_eq!(age(d, h).tag(), want, "{d}d {h}h");
        }
    }

    #[test]
    fn a_future_stamp_reads_as_today() {
        assert_eq!(age(-3, 0), CaptureAge::Today);
    }

    #[test]
    fn capture_age_in_words_handles_plurals() {
        assert_eq!(age(0, 2).describe(), "captured today");
        assert_eq!(age(1, 0).describe(), "captured 1 day ago");
        assert_eq!(age(21, 0).describe(), "captured 3 weeks ago");
        assert_eq!(age(400, 0).describe(), "captured 1 year ago");
    }

    #[test]
    fn a_capture_goes_stale_after_a_week() {
        assert!(!age(0, 5).is_stale());
        assert!(!age(6, 23).is_stale());
        assert!(age(7, 0).is_stale());
        assert!(age(90, 0).is_stale());
    }

    #[test]
    fn only_a_nodeless_note_becomes_a_capture_keeping_its_id_and_times() {
        let c = from_nodeless_note(&note(None)).expect("a capture");
        assert_eq!(c.id.0, uuid::Uuid::from_u128(7));
        assert_eq!((c.owner_id.as_str(), c.body.as_str()), ("alice", "an idea"));
        assert_eq!(c.created_at, note(None).created_at);
        assert!(from_nodeless_note(&note(Some(1))).is_none());
    }

    #[test]
    fn capture_colours_use_the_notes_keys_and_refuse_others() {
        let keys: Vec<&str> = CaptureColor::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(keys, ["default", "amber", "rose", "lime", "sky", "violet"]);
        for c in CaptureColor::ALL {
            // The JSON key is the stored key, and both read back.
            assert_eq!(serde_json::to_value(c).expect("json"), c.as_str());
            assert_eq!(CaptureColor::from_key(c.as_str()), c);
        }
        assert_eq!(CaptureColor::default(), CaptureColor::Default);
        assert_eq!(CaptureColor::from_key("chartreuse"), CaptureColor::Default);
        // An unknown key is no request at all: never stored.
        assert!(
            serde_json::from_value::<CaptureRequest>(
                serde_json::json!({ "body": "x", "color": "url(evil)" })
            )
            .is_err()
        );
    }

    #[test]
    fn a_request_without_a_colour_leaves_it_alone() {
        let req: CaptureRequest =
            serde_json::from_value(serde_json::json!({ "body": "x" })).expect("old client");
        assert_eq!(req.color, None);
        let req: CaptureRequest =
            serde_json::from_value(serde_json::json!({ "body": "x", "color": "sky" }))
                .expect("a colour");
        assert_eq!(req.color, Some(CaptureColor::Sky));
    }

    #[test]
    fn an_archived_capture_without_a_colour_is_yellow() {
        let c: Capture = serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::from_u128(1),
            "owner_id": "alice",
            "body": "x",
            "created_at": "2026-10-01T09:00:00Z",
            "updated_at": "2026-10-01T09:00:00Z",
        }))
        .expect("a format-4 capture");
        assert_eq!(c.color, CaptureColor::Default);
    }

    #[test]
    fn the_limit_counts_characters_like_the_database() {
        // Two bytes a character: 10 000 of them is 20 000 bytes, still one
        // capture's worth (the CHECK is `char_length`).
        let full = CaptureRequest {
            body: "é".repeat(MAX_LEN),
            color: None,
        };
        assert!(full.validate().is_ok());
        let over = CaptureRequest {
            body: "é".repeat(MAX_LEN + 1),
            color: None,
        };
        assert!(over.validate().is_err());
    }

    #[test]
    fn a_convert_request_names_its_destination() {
        let req: ConvertCaptureRequest = serde_json::from_value(serde_json::json!({
            "into": "task",
            "node_id": uuid::Uuid::from_u128(3),
            "title": "call the bank",
        }))
        .expect("a task");
        assert!(matches!(
            req,
            ConvertCaptureRequest::Task {
                due_date: None,
                priority: None,
                ..
            }
        ));
        // A Task without its Project is not a request at all (§9.3).
        assert!(
            serde_json::from_value::<ConvertCaptureRequest>(
                serde_json::json!({ "into": "task", "title": "x" })
            )
            .is_err()
        );
        let out = serde_json::to_value(Converted::Node {
            id: NodeId(uuid::Uuid::from_u128(4)),
        })
        .expect("json");
        assert_eq!(out["into"], "node");
    }

    #[test]
    fn a_convert_request_is_trimmed_and_limited_in_characters() {
        let node = |title: String, body: Option<&str>| ConvertCaptureRequest::Node {
            node_type: NodeType::Article,
            title,
            body: body.map(str::to_string),
            home: None,
        };
        // Two bytes a character: 500 of them fit a title.
        assert!(node("é".repeat(TITLE_MAX_LEN), None).checked().is_ok());
        assert!(node("é".repeat(TITLE_MAX_LEN + 1), None).checked().is_err());
        assert!(node("   ".into(), None).checked().is_err());
        assert_eq!(
            node(" Idea ".into(), Some("  ")).checked(),
            Ok(node("Idea".into(), None))
        );

        let note = |body: String| ConvertCaptureRequest::Note {
            node_id: NodeId(uuid::Uuid::from_u128(1)),
            body,
        };
        assert!(note("ж".repeat(MAX_LEN)).checked().is_ok());
        assert!(note("ж".repeat(MAX_LEN + 1)).checked().is_err());
        assert!(note("\n ".into()).checked().is_err());

        let task = ConvertCaptureRequest::Task {
            node_id: NodeId(uuid::Uuid::from_u128(1)),
            title: "x".repeat(TITLE_MAX_LEN + 1),
            due_date: None,
            priority: None,
        };
        assert!(
            task.checked().is_err(),
            "a Task's title must fit (owner decision)"
        );
    }

    #[test]
    fn the_first_line_is_the_title_and_the_rest_the_body() {
        assert_eq!(
            split_title("  call the bank  "),
            ("call the bank".into(), None)
        );
        assert_eq!(
            split_title("\nRead this\r\n  https://example.com \n\nmore\n"),
            (
                "Read this".into(),
                Some("https://example.com \n\nmore".into())
            )
        );
        assert_eq!(split_title("only\n   \n"), ("only".into(), None));
        // Never cut: a long first line is kept whole, to be reworded.
        let long = "x".repeat(TITLE_MAX_LEN + 10);
        assert_eq!(split_title(&long).0.chars().count(), TITLE_MAX_LEN + 10);
    }

    #[test]
    fn a_dated_capture_leads_with_its_day() {
        let day = crate::when::ymd(2026, 11, 7).expect("date");
        assert_eq!(dated(day, "  call the bank "), "Sat 7 Nov: call the bank");
    }

    // ── S5c: a task with no Project becomes a capture ───────────────────

    fn loose_task(status: TaskStatus, due: Option<Date>, title: &str) -> BackupTask {
        let at = |day| Timestamp::utc(2025, 10, day, 9, 0, 0).expect("date");
        BackupTask {
            id: TaskId(uuid::Uuid::from_u128(9)),
            node_id: None,
            owner_id: "alice".into(),
            title: title.into(),
            status,
            priority: TaskPriority::High,
            focus_date: crate::when::ymd(2025, 10, 3),
            due_date: due,
            sort_order: 4,
            created_at: at(1),
            updated_at: at(2),
            completed_at: None,
            decision_since: None,
        }
    }

    fn day(y: i32, m: u32, d: u32) -> Option<Date> {
        Some(crate::when::ymd(y, m, d).expect("date"))
    }

    #[test]
    fn a_task_with_no_project_becomes_a_capture_keeping_its_id_owner_and_times() {
        let task = loose_task(TaskStatus::Open, None, "call the bank");
        let c = from_nodeless_task(&task).expect("a capture");
        assert_eq!(c.id.0, task.id.0, "same id");
        assert_eq!(c.owner_id, "alice");
        assert_eq!(c.body, "call the bank");
        assert_eq!(c.color, CaptureColor::Default);
        assert_eq!(
            (c.created_at, c.updated_at),
            (task.created_at, task.updated_at)
        );
    }

    #[test]
    fn a_task_on_a_node_is_no_capture() {
        let on_a_node = BackupTask {
            node_id: Some(NodeId(uuid::Uuid::from_u128(1))),
            ..loose_task(TaskStatus::Open, None, "call the bank")
        };
        assert!(from_nodeless_task(&on_a_node).is_none());
    }

    #[test]
    fn a_loose_tasks_text_says_when_it_was_due_or_that_it_is_finished() {
        use TaskStatus::{Cancelled, Done, Open, Waiting};
        let cases = [
            // Still to do: the due date leads, with its year (the task
            // may be old), and a one-digit day has no padding.
            (Open, None, "call the bank"),
            (Open, day(2025, 11, 7), "Fri 7 Nov 2025: call the bank"),
            (Waiting, day(2026, 1, 31), "Sat 31 Jan 2026: call the bank"),
            (Waiting, None, "call the bank"),
            // Finished: marked, so it doesn't read as new work. Its due
            // date is not carried.
            (Done, None, "Done: call the bank"),
            (Done, day(2025, 11, 7), "Done: call the bank"),
            (Cancelled, day(2025, 11, 7), "Cancelled: call the bank"),
        ];
        for (status, due, want) in cases {
            let label = format!("{status:?} {due:?}");
            assert_eq!(
                nodeless_task_text("call the bank", &status, due),
                want,
                "{label}"
            );
            let c = from_nodeless_task(&loose_task(status, due, "call the bank"));
            assert_eq!(c.expect("a capture").body, want, "{label}");
        }
    }

    #[test]
    fn a_loose_tasks_title_is_carried_as_it_is() {
        // Not trimmed: migration 054 doesn't, and a title of spaces must
        // not become an empty capture, which the database refuses.
        assert_eq!(
            nodeless_task_text("  padded  ", &TaskStatus::Open, None),
            "  padded  "
        );
        assert_eq!(nodeless_task_text(" ", &TaskStatus::Open, None), " ");
        assert_eq!(
            nodeless_task_text(" x ", &TaskStatus::Done, None),
            "Done:  x "
        );
        // The longest title, in characters, still fits a capture with
        // its longest lead.
        let long = "é".repeat(TITLE_MAX_LEN);
        let text = nodeless_task_text(&long, &TaskStatus::Cancelled, None);
        assert_eq!(text.chars().count(), TITLE_MAX_LEN + "Cancelled: ".len());
        assert!(text.chars().count() <= MAX_LEN);
    }
}
