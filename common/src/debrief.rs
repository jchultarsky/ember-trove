//! The debrief after a call (#457, readiness slice 5): one save that
//! records what happened as a note, what we owe and what they owe as
//! tasks, and optionally a new Brief.
//!
//! The route reads a [`DebriefRequest`], works out the writes with
//! [`plan`], and carries them out in one transaction through the shared
//! insert helpers. Nothing here decides rights: each write keeps the rule
//! of the write it reuses (editor on the Project; a party of the caller's
//! own, `task_waiting`; the Brief's version).

use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::brief::{BriefFields, BriefInput};
use crate::id::{EventId, NoteId, TaskId};
use crate::note::CreateNoteRequest;
use crate::task::{CreateTaskRequest, TaskStatus};
use crate::task_waiting::PartyRef;
use crate::when::{Date, Timestamp};

/// At most this many tasks, we owe and they owe together.
pub const MAX_TASKS: usize = 20;

/// Something we owe: a task, open, with an optional due date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WeOwe {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<Date>,
}

/// Something they owe: a Waiting task, waiting on one of the caller's own
/// People or Companies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TheyOwe {
    pub title: String,
    pub on: PartyRef,
}

/// `POST /nodes/{id}/debrief`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DebriefRequest {
    /// The call, on this node. Its title and day head the note, and its
    /// day is when "they owe" started waiting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id: Option<EventId>,
    /// What happened. Blank: no note.
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub we_owe: Vec<WeOwe>,
    #[serde(default)]
    pub they_owe: Vec<TheyOwe>,
    /// A new Brief, with the version it was edited from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<BriefInput>,
    /// The caller's own today.
    pub today: Date,
}

/// What a debrief saved, for the page's toast and its re-reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DebriefSaved {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<NoteId>,
    pub we_owe: Vec<TaskId>,
    pub they_owe: Vec<TaskId>,
    pub brief: bool,
}

impl DebriefSaved {
    /// "Saved: a note, 2 tasks, 1 waiting, the Brief."
    #[must_use]
    pub fn words(&self) -> String {
        let mut parts = Vec::new();
        if self.note.is_some() {
            parts.push("a note".to_string());
        }
        match self.we_owe.len() {
            0 => {}
            1 => parts.push("1 task".to_string()),
            n => parts.push(format!("{n} tasks")),
        }
        if !self.they_owe.is_empty() {
            parts.push(format!("{} waiting", self.they_owe.len()));
        }
        if self.brief {
            parts.push("the Brief".to_string());
        }
        format!("Saved: {}.", parts.join(", "))
    }
}

/// Why a debrief is refused, from the request alone. A field and a limit,
/// never a value: the message reaches a log.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DebriefError {
    #[error("a debrief needs a note, a task or a Brief")]
    Empty,
    #[error("a debrief makes at most {MAX_TASKS} tasks")]
    TooManyTasks,
    #[error("a task needs a title of 1 to 500 characters")]
    TaskTitle,
    #[error("the note is longer than 10000 characters")]
    NoteTooLong,
    #[error("the call has not happened yet")]
    CallAhead,
    #[error("{0}")]
    Brief(String),
}

/// The call a debrief is about, as the route read it.
#[derive(Debug, Clone, Copy)]
pub struct Call<'a> {
    /// The event, so the note can record which call it debriefs (#460).
    pub id: crate::id::EventId,
    pub title: &'a str,
    pub on_day: Date,
}

/// One task to make.
#[derive(Debug, Clone)]
pub struct TaskToMake {
    pub req: CreateTaskRequest,
    /// For "they owe": the party and the day it waits since.
    pub waiting: Option<(PartyRef, Date)>,
}

/// The writes of a debrief, in the order the transaction makes them:
/// the Brief, the note, then the tasks.
#[derive(Debug, Clone)]
pub struct Plan {
    pub brief: Option<(BriefFields, Option<Timestamp>)>,
    pub note: Option<CreateNoteRequest>,
    pub tasks: Vec<TaskToMake>,
    /// The call the note debriefs (#460, D3a): recorded on the note.
    pub call: Option<crate::id::EventId>,
}

/// The note's first line: "Debrief: Check-in call, Tue 9 Dec 2026".
#[must_use]
pub fn heading(call: Option<Call<'_>>) -> String {
    match call {
        Some(c) => format!(
            "**Debrief: {}, {}**",
            c.title.trim(),
            crate::event::when_words(c.on_day, None)
        ),
        None => "**Debrief**".to_string(),
    }
}

/// The writes for `req`, about `call` when it names one.
///
/// # Errors
/// [`DebriefError`] when the request can't be saved as it is.
pub fn plan(req: &DebriefRequest, call: Option<Call<'_>>) -> Result<Plan, DebriefError> {
    if req.we_owe.len() + req.they_owe.len() > MAX_TASKS {
        return Err(DebriefError::TooManyTasks);
    }
    // They owe since the call; without one, since today (owner decision
    // of 2026-12-09: the call's day).
    let since = match call {
        Some(c) if c.on_day > req.today => return Err(DebriefError::CallAhead),
        Some(c) => c.on_day,
        None => req.today,
    };
    let brief = match &req.brief {
        Some(input) => Some((
            crate::brief::normalize(input).map_err(|e| DebriefError::Brief(e.to_string()))?,
            input.expected_updated_at,
        )),
        None => None,
    };
    let note = match req.note.trim() {
        "" => None,
        text => {
            let note = CreateNoteRequest {
                dated_at: None,
                body: format!("{}\n\n{text}", heading(call)),
                color: "default".to_string(),
            };
            note.validate().map_err(|_| DebriefError::NoteTooLong)?;
            Some(note)
        }
    };
    let task = |title: &str, status: TaskStatus, due: Option<Date>| {
        let req = CreateTaskRequest {
            title: title.trim().to_string(),
            node_id: None,
            status: Some(status),
            priority: None,
            focus_date: None,
            due_date: due,
        };
        req.validate()
            .map(|()| req)
            .map_err(|_| DebriefError::TaskTitle)
    };
    let mut tasks = Vec::new();
    for w in &req.we_owe {
        tasks.push(TaskToMake {
            req: task(&w.title, TaskStatus::Open, w.due)?,
            waiting: None,
        });
    }
    for t in &req.they_owe {
        tasks.push(TaskToMake {
            req: task(&t.title, TaskStatus::Waiting, None)?,
            waiting: Some((t.on, since)),
        });
    }
    if brief.is_none() && note.is_none() && tasks.is_empty() {
        return Err(DebriefError::Empty);
    }
    Ok(Plan {
        brief,
        note,
        tasks,
        call: call.map(|c| c.id),
    })
}

/// Whether a call is offered a debrief: an event on a Project that has
/// taken place by the reader's own clock (a day before today, or today at
/// or after its time; today with no time counts as taken place). The
/// route decides nothing by this: it is what the page offers.
#[must_use]
pub fn offered(
    e: &crate::event::ListedEvent,
    today: Date,
    now: Option<crate::when::TimeOfDay>,
) -> bool {
    let on_project = e.node_kind.as_ref() == Some(&crate::node::NodeType::Project);
    let past = e.event.on_day < today
        || (e.event.on_day == today && e.event.at_time.is_none_or(|t| now.is_some_and(|n| t <= n)));
    on_project && past
}

/// The latest call `events` hold that has taken place (the prep sheet's
/// "Debrief the last call").
#[must_use]
pub fn last_call(
    events: &[crate::event::ListedEvent],
    today: Date,
    now: Option<crate::when::TimeOfDay>,
) -> Option<&crate::event::ListedEvent> {
    events
        .iter()
        .filter(|e| offered(e, today, now))
        .max_by_key(|e| (e.event.on_day, e.event.at_time))
}

/// What a debrief dialog holds, kept on the device while it is written
/// (a debrief is often written in pieces). Under the form-draft prefix,
/// so logout wipes it and the sweep expires it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebriefDraft {
    #[serde(default)]
    pub note: String,
    /// (title, due day as the field holds it).
    #[serde(default)]
    pub we_owe: Vec<(String, String)>,
    /// (title, the chooser's value: `person:<id>` or `company:<id>`).
    #[serde(default)]
    pub they_owe: Vec<(String, String)>,
    #[serde(default)]
    pub saved_at: Option<i64>,
}

impl DebriefDraft {
    /// The draft's storage key: per account, node and call.
    #[must_use]
    pub fn key(subject: &str, node: crate::id::NodeId, event: Option<EventId>) -> String {
        let call = event.map_or_else(|| "none".to_string(), |e| e.to_string());
        format!(
            "{}{subject}:debrief:{node}:{call}",
            crate::form_draft::FORM_DRAFT_PREFIX
        )
    }

    /// Whether anything was typed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.note.trim().is_empty()
            && self.we_owe.iter().all(|(t, _)| t.trim().is_empty())
            && self.they_owe.iter().all(|(t, _)| t.trim().is_empty())
    }
}

/// One note's call, in an archive (backup format 27, #460).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DebriefLink {
    pub note_id: NoteId,
    pub event_id: crate::id::EventId,
}

/// The links a restore sets: the note and the event are both there, and
/// the event is on the note's own node (what the debrief route holds to).
/// Each note once. An archive is a file someone can edit.
#[must_use]
pub fn restorable_links(
    links: &[DebriefLink],
    notes: &std::collections::HashMap<NoteId, crate::id::NodeId>,
    events: &std::collections::HashMap<crate::id::EventId, crate::id::NodeId>,
) -> Vec<DebriefLink> {
    let mut seen = std::collections::HashSet::new();
    links
        .iter()
        .filter(|l| {
            notes
                .get(&l.note_id)
                .is_some_and(|n| events.get(&l.event_id) == Some(n))
        })
        .filter(|l| seen.insert(l.note_id))
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::{CompanyId, PersonId};
    use uuid::Uuid;

    fn day(d: u32) -> Date {
        crate::when::ymd(2026, 12, d).unwrap()
    }

    fn req() -> DebriefRequest {
        DebriefRequest {
            event_id: None,
            note: String::new(),
            we_owe: vec![],
            they_owe: vec![],
            brief: None,
            today: day(9),
        }
    }

    fn ada() -> PartyRef {
        PartyRef::Person(PersonId(Uuid::from_u128(1)))
    }

    #[test]
    fn a_debrief_writes_the_note_under_the_calls_heading_and_the_tasks_in_order() {
        let call = Call {
            id: crate::id::EventId(uuid::Uuid::nil()),
            title: " Check-in call ",
            on_day: day(7),
        };
        let r = DebriefRequest {
            note: "  Pilot agreed.  ".into(),
            we_owe: vec![WeOwe {
                title: "Send quote".into(),
                due: Some(day(12)),
            }],
            they_owe: vec![TheyOwe {
                title: " Signed NDA ".into(),
                on: PartyRef::Company(CompanyId(Uuid::from_u128(2))),
            }],
            ..req()
        };
        let p = plan(&r, Some(call)).unwrap();
        assert_eq!(
            p.note.unwrap().body,
            "**Debrief: Check-in call, Mon 7 Dec 2026**\n\nPilot agreed."
        );
        assert_eq!(p.tasks.len(), 2);
        assert_eq!(p.tasks[0].req.title, "Send quote");
        assert_eq!(p.tasks[0].req.status, Some(TaskStatus::Open));
        assert_eq!(p.tasks[0].req.due_date, Some(day(12)));
        assert_eq!(p.tasks[0].waiting, None);
        assert_eq!(p.tasks[1].req.title, "Signed NDA");
        assert_eq!(p.tasks[1].req.status, Some(TaskStatus::Waiting));
        // They owe since the call, not since the day it was written down.
        assert_eq!(p.tasks[1].waiting.as_ref().map(|w| w.1), Some(day(7)));
        assert!(p.brief.is_none());
    }

    #[test]
    fn without_a_call_they_owe_since_today_and_the_heading_is_plain() {
        let r = DebriefRequest {
            note: "x".into(),
            they_owe: vec![TheyOwe {
                title: "t".into(),
                on: ada(),
            }],
            ..req()
        };
        let p = plan(&r, None).unwrap();
        assert!(p.note.unwrap().body.starts_with("**Debrief**\n\n"));
        assert_eq!(p.tasks[0].waiting.as_ref().map(|w| w.1), Some(day(9)));
    }

    #[test]
    fn refusals_name_no_value() {
        assert_eq!(plan(&req(), None).unwrap_err(), DebriefError::Empty);
        let blank = DebriefRequest {
            note: "  \n ".into(),
            ..req()
        };
        assert_eq!(plan(&blank, None).unwrap_err(), DebriefError::Empty);
        let many = DebriefRequest {
            we_owe: (0..15)
                .map(|i| WeOwe {
                    title: format!("w{i}"),
                    due: None,
                })
                .collect(),
            they_owe: (0..6)
                .map(|i| TheyOwe {
                    title: format!("t{i}"),
                    on: ada(),
                })
                .collect(),
            ..req()
        };
        assert_eq!(plan(&many, None).unwrap_err(), DebriefError::TooManyTasks);
        let untitled = DebriefRequest {
            we_owe: vec![WeOwe {
                title: "   ".into(),
                due: None,
            }],
            ..req()
        };
        assert_eq!(plan(&untitled, None).unwrap_err(), DebriefError::TaskTitle);
        let long = DebriefRequest {
            note: "a".repeat(10_001),
            ..req()
        };
        assert_eq!(plan(&long, None).unwrap_err(), DebriefError::NoteTooLong);
        let ahead = DebriefRequest {
            note: "x".into(),
            ..req()
        };
        let call = Call {
            id: crate::id::EventId(uuid::Uuid::nil()),
            title: "Later",
            on_day: day(10),
        };
        assert_eq!(
            plan(&ahead, Some(call)).unwrap_err(),
            DebriefError::CallAhead
        );
        let secret = "do-not-log-me";
        let bad = DebriefRequest {
            brief: Some(BriefInput {
                headline: Some(format!("{secret}\nline")),
                pitch: String::new(),
                points: vec![],
                expected_updated_at: None,
            }),
            ..req()
        };
        let err = plan(&bad, None).unwrap_err();
        assert!(!err.to_string().contains(secret), "{err}");
    }

    #[test]
    fn a_brief_alone_is_a_debrief() {
        let r = DebriefRequest {
            brief: Some(BriefInput {
                headline: None,
                pitch: "Renewal in March".into(),
                points: vec![],
                expected_updated_at: None,
            }),
            ..req()
        };
        let p = plan(&r, None).unwrap();
        assert_eq!(p.brief.unwrap().0.pitch, "Renewal in March");
        assert!(p.note.is_none() && p.tasks.is_empty());
    }

    fn listed(
        kind: crate::node::NodeType,
        on: Date,
        at: Option<(u8, u8)>,
    ) -> crate::event::ListedEvent {
        crate::event::ListedEvent {
            event: crate::event::Event {
                id: EventId(Uuid::new_v4()),
                owner_id: "me".into(),
                node_id: Some(crate::id::NodeId(Uuid::from_u128(1))),
                title: "Call".into(),
                on_day: on,
                at_time: at
                    .and_then(|(h, m)| crate::when::TimeOfDay::from_hms(h.into(), m.into(), 0)),
                label: None,
                body: None,
                created_at: Timestamp::UNIX_EPOCH,
                updated_at: Timestamp::UNIX_EPOCH,
            },
            node_title: None,
            node_kind: Some(kind),
            may_edit: true,
            people: vec![],
            debriefed: false,
            no_debrief_needed: false,
        }
    }

    #[test]
    fn a_debrief_is_offered_for_a_call_on_a_project_that_has_taken_place() {
        use crate::node::NodeType;
        let at = |h: u32, m: u32| crate::when::TimeOfDay::from_hms(h, m, 0);
        let today = day(9);
        assert!(offered(
            &listed(NodeType::Project, day(8), Some((15, 0))),
            today,
            at(9, 0)
        ));
        assert!(offered(
            &listed(NodeType::Project, day(9), None),
            today,
            at(9, 0)
        ));
        assert!(offered(
            &listed(NodeType::Project, day(9), Some((9, 0))),
            today,
            at(9, 0)
        ));
        assert!(!offered(
            &listed(NodeType::Project, day(9), Some((9, 1))),
            today,
            at(9, 0)
        ));
        assert!(!offered(
            &listed(NodeType::Project, day(9), Some((9, 0))),
            today,
            None
        ));
        assert!(!offered(
            &listed(NodeType::Project, day(10), None),
            today,
            at(9, 0)
        ));
        assert!(!offered(
            &listed(NodeType::Area, day(8), None),
            today,
            at(9, 0)
        ));
        let events = [
            listed(NodeType::Project, day(2), None),
            listed(NodeType::Project, day(8), Some((10, 0))),
            listed(NodeType::Project, day(8), Some((16, 0))),
            listed(NodeType::Project, day(12), None),
        ];
        let last = last_call(&events, today, at(9, 0)).unwrap();
        assert_eq!(last.event.id, events[2].event.id);
    }

    #[test]
    fn a_draft_is_kept_per_account_node_and_call_under_the_form_prefix() {
        let node = crate::id::NodeId(Uuid::from_u128(1));
        let key = DebriefDraft::key("me", node, None);
        assert!(crate::save_watch::is_draft_key(&key), "{key}");
        assert_ne!(key, DebriefDraft::key("you", node, None));
        assert_ne!(
            key,
            DebriefDraft::key("me", node, Some(EventId(Uuid::nil())))
        );
        assert!(DebriefDraft::default().is_empty());
        let typed = DebriefDraft {
            they_owe: vec![("NDA".into(), String::new())],
            ..Default::default()
        };
        assert!(!typed.is_empty());
    }

    #[test]
    fn what_was_saved_is_said_in_words() {
        let saved = DebriefSaved {
            note: Some(NoteId(Uuid::nil())),
            we_owe: vec![TaskId(Uuid::nil()); 2],
            they_owe: vec![TaskId(Uuid::nil())],
            brief: true,
        };
        assert_eq!(
            saved.words(),
            "Saved: a note, 2 tasks, 1 waiting, the Brief."
        );
        let one = DebriefSaved {
            note: None,
            we_owe: vec![TaskId(Uuid::nil())],
            they_owe: vec![],
            brief: false,
        };
        assert_eq!(one.words(), "Saved: 1 task.");
    }

    #[test]
    fn only_a_link_to_a_call_on_the_notes_node_is_restored_once() {
        use crate::id::{EventId, NodeId};
        use std::collections::HashMap;
        let id = |n: u128| uuid::Uuid::from_u128(n);
        let notes = HashMap::from([
            (NoteId(id(1)), NodeId(id(10))),
            (NoteId(id(2)), NodeId(id(10))),
        ]);
        let events = HashMap::from([
            (EventId(id(5)), NodeId(id(10))),
            (EventId(id(6)), NodeId(id(11))),
        ]);
        let link = |n, e| DebriefLink {
            note_id: NoteId(id(n)),
            event_id: EventId(id(e)),
        };
        let kept = restorable_links(
            &[link(1, 5), link(1, 5), link(2, 6), link(3, 5), link(2, 7)],
            &notes,
            &events,
        );
        assert_eq!(kept, vec![link(1, 5)]);
    }
}
