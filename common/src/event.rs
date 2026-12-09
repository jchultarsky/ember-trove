//! Events (S11a, #379; ONTOLOGY §10, §11): something that happens,
//! known about and not completable. Deliberately minimal: a title, a
//! calendar day, an optional time of day, an open type label, optional
//! text, and at most one Project or Area it is about.
//!
//! Owner decisions of 2026-11-30:
//! - **An event follows its node.** Whoever can view the node sees it and
//!   its editors change it. An event with no node is its author's alone,
//!   with no admin bypass.
//! - **The day and the time are as written**: no time zone. 14:00 stays
//!   14:00 wherever its reader is.
//! - **Occurred means its day has passed**, by the reader's own calendar
//!   ([`occurred`]). There is no state to keep.
//!
//! SECURITY: the rules for taking an event off its node, or to a node of
//! another account, are [`move_needs`]. They exist so that no editor of a
//! shared node can keep one of its events after the share ends (the
//! lesson of the 2026-11-10 audit and of #351 for tasks).

use crate::when::{Date, Duration, Strf, TimeOfDay, Timestamp};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::id::{EventId, NodeId, PersonId};
use crate::node::NodeType;

/// The longest title, in characters (the table's CHECK).
pub const MAX_TITLE: usize = 200;
/// The longest type label, in characters.
pub const MAX_LABEL: usize = 50;
/// The longest text, in characters.
pub const MAX_BODY: usize = 10_000;
/// The widest window one list may ask for, in days.
pub const MAX_WINDOW_DAYS: i64 = 800;
/// The most events one list answers. A list that holds more says so
/// ([`EventList::more`]); it never cuts silently.
pub const LIST_LIMIT: usize = 500;
/// The most People one account may name on one event.
pub const MAX_PEOPLE_PER_EVENT: usize = 20;
/// The 422 when an event is full. Fixed words.
pub const TOO_MANY_PEOPLE: &str = "an event names at most 20 people";
/// The years an event's day may fall in. Wide enough for a family's
/// history and a long plan; narrow enough that a typo is refused.
pub const YEARS: std::ops::RangeInclusive<i32> = 1900..=2200;

/// Why a write that names no node, or another node, is refused. Fixed
/// words: they name no event and no node.
pub const NOT_YOURS_TO_MOVE: &str =
    "only the owner of the node an event is on can move it to another account's node";
pub const NOT_YOURS_TO_DETACH: &str =
    "only its author, as the owner of the node it is on, can take an event off its node";
pub const WRONG_KIND: &str = "an event is about a Project or an Area";

/// An event as stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Event {
    pub id: EventId,
    /// Who made it. On a node this grants nothing: the node's rights
    /// decide. With no node it is the only account that reaches it.
    pub owner_id: String,
    #[serde(default)]
    pub node_id: Option<NodeId>,
    pub title: String,
    /// The calendar day, as written.
    pub on_day: Date,
    /// The time of day, as written, to the minute.
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub at_time: Option<TimeOfDay>,
    /// An open type label ("appointment", "milestone").
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// An event as one reader is answered it: with its node's title, when it
/// has a node (the reader can view that node, or would not be told of the
/// event), and whether this reader may change it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ListedEvent {
    #[serde(flatten)]
    pub event: Event,
    #[serde(default)]
    pub node_title: Option<String>,
    /// Its node's kind (#453: the Agenda offers a Project's prep sheet),
    /// read with `node_title`, from the same join and under the same
    /// check: never told of a node the reader isn't told of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_kind: Option<NodeType>,
    pub may_edit: bool,
    /// The **reader's own** People named on it (S11a, PR 3), by name.
    /// Never anyone else's: each account's are its own, shown to it
    /// alone, so two readers of one shared event are answered different
    /// lists.
    #[serde(default)]
    pub people: Vec<EventPerson>,
    /// A live note on its node debriefs it (#460, D3a). Told to whoever
    /// may read the event: they may read the node's notes too.
    #[serde(default)]
    pub debriefed: bool,
    /// The **reader** marked it "No debrief needed" (#460, D4). Each
    /// reader's own.
    #[serde(default)]
    pub no_debrief_needed: bool,
}

/// One of the reader's own People on an event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct EventPerson {
    pub person_id: PersonId,
    pub display_name: String,
}

/// A row of `event_people` in an archive: whose person, on which event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct EventPersonRecord {
    pub event_id: EventId,
    pub person_id: PersonId,
    pub owner_id: String,
    pub created_at: Timestamp,
}

/// The rows of an archive a restore takes back: each pair once, on an
/// event that is there after the restore, of a person who is there and
/// belongs to the row's own account, and no more than
/// [`MAX_PEOPLE_PER_EVENT`] of one account on one event. An archive is a
/// file someone can edit.
#[must_use]
pub fn restorable_people(
    rows: &[EventPersonRecord],
    events: &std::collections::HashSet<EventId>,
    people: &std::collections::HashMap<PersonId, String>,
) -> Vec<EventPersonRecord> {
    let mut seen = std::collections::HashSet::new();
    let mut per: std::collections::HashMap<(EventId, &str), usize> =
        std::collections::HashMap::new();
    rows.iter()
        .filter(|r| events.contains(&r.event_id))
        .filter(|r| people.get(&r.person_id) == Some(&r.owner_id))
        .filter(|r| seen.insert((r.event_id, r.person_id)))
        .filter(|r| {
            let n = per.entry((r.event_id, r.owner_id.as_str())).or_insert(0);
            *n += 1;
            *n <= MAX_PEOPLE_PER_EVENT
        })
        .cloned()
        .collect()
}

/// A list of events, in order of day, then time (none first), then id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct EventList {
    pub events: Vec<ListedEvent>,
    /// The list was cut at [`LIST_LIMIT`]: there are more in the window.
    pub more: bool,
    /// Whether this reader may add an event here. For a node's list: an
    /// editor of the node, which is a Project or an Area. For a person's
    /// calendar: always (an event on no node is theirs to make). The
    /// page offers "add" by this and decides nothing about rights
    /// itself.
    #[serde(default)]
    pub may_add: bool,
}

/// `POST /events` and, with a version, `PUT /events/{id}`: the whole
/// event. A `PUT` replaces every field, the node included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct EventInput {
    pub title: String,
    pub on_day: Date,
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub at_time: Option<TimeOfDay>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub node_id: Option<NodeId>,
}

/// `PUT /events/{id}`: the event as it should be, and the version it was
/// read at. Compared exactly: send back the `updated_at` that was read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct EventUpdate {
    #[serde(flatten)]
    pub event: EventInput,
    pub expected_updated_at: Timestamp,
}

/// Why an event can't be saved. `Display` names a field and a limit,
/// never a value: it reaches a log.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EventError {
    #[error("the title is required")]
    NoTitle,
    #[error("the {field} is longer than {max} characters")]
    TooLong { field: &'static str, max: usize },
    #[error("the {field} is one line of plain text")]
    NotOneLine { field: &'static str },
    #[error("the {field} holds a character that can't be stored")]
    Unstorable { field: &'static str },
    #[error("the time is not a time of day")]
    NotATime,
    #[error("the day must be between the years {from} and {to}")]
    DayOutOfRange { from: i32, to: i32 },
}

/// One line, trimmed: no line break and no other control character (a
/// NUL can't be stored, and would answer as a 500).
fn one_line(field: &'static str, value: &str, max: usize) -> Result<String, EventError> {
    let v = value.trim();
    if v.chars().any(char::is_control) {
        return Err(EventError::NotOneLine { field });
    }
    if v.chars().count() > max {
        return Err(EventError::TooLong { field, max });
    }
    Ok(v.to_string())
}

/// The event as it will be stored, or why it can't be: text trimmed, a
/// blank label or text dropped, the time cut to the minute.
///
/// # Errors
/// The 422, as an [`EventError`].
pub fn normalize(input: EventInput) -> Result<EventInput, EventError> {
    let title = one_line("title", &input.title, MAX_TITLE)?;
    if title.is_empty() {
        return Err(EventError::NoTitle);
    }
    let label = match input.label {
        Some(l) => Some(one_line("label", &l, MAX_LABEL)?).filter(|l| !l.is_empty()),
        None => None,
    };
    let body = match input.body {
        Some(b) => {
            let b = b.trim();
            if b.contains('\0') {
                return Err(EventError::Unstorable { field: "text" });
            }
            if b.chars().count() > MAX_BODY {
                return Err(EventError::TooLong {
                    field: "text",
                    max: MAX_BODY,
                });
            }
            (!b.is_empty()).then(|| b.to_string())
        }
        None => None,
    };
    if !YEARS.contains(&input.on_day.year()) {
        return Err(EventError::DayOutOfRange {
            from: *YEARS.start(),
            to: *YEARS.end(),
        });
    }
    Ok(EventInput {
        title,
        on_day: input.on_day,
        at_time: input.at_time.map(to_the_minute),
        label,
        body,
        node_id: input.node_id,
    })
}

/// A time of day with its seconds dropped.
#[must_use]
pub fn to_the_minute(t: TimeOfDay) -> TimeOfDay {
    TimeOfDay::from_hms(u32::from(t.hour()), u32::from(t.minute()), 0).unwrap_or(t)
}

/// Whether a node of `kind` can have events: a Project or an Area (§11).
#[must_use]
pub fn kind_holds_events(kind: &NodeType) -> bool {
    matches!(kind, NodeType::Project | NodeType::Area)
}

/// Whether an event on `on_day` has occurred, for a reader whose own
/// calendar says `today`: its day has passed. Today's events have not.
#[must_use]
pub fn occurred(on_day: Date, today: Date) -> bool {
    on_day < today
}

/// A list of events as a page shows it: what is still to come, soonest
/// first, and what has occurred, most recent first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ByDay {
    /// Today's and later, in calendar order.
    pub upcoming: Vec<ListedEvent>,
    /// Before today, newest first.
    pub earlier: Vec<ListedEvent>,
}

/// Split a list (in calendar order, as the API answers it) around the
/// reader's own today ([`occurred`]).
#[must_use]
pub fn by_day(events: Vec<ListedEvent>, today: Date) -> ByDay {
    let (mut earlier, upcoming): (Vec<_>, Vec<_>) = events
        .into_iter()
        .partition(|e| occurred(e.event.on_day, today));
    earlier.reverse();
    ByDay { upcoming, earlier }
}

/// The days a person's Events page asks for: a year back and a little
/// over a year ahead of their today, inside [`MAX_WINDOW_DAYS`].
#[must_use]
pub fn page_window(today: Date) -> (Date, Date) {
    let back = Duration::days(365);
    let ahead = Duration::days(MAX_WINDOW_DAYS - 365);
    (
        today.checked_sub(back).unwrap_or(today),
        today.checked_add(ahead).unwrap_or(today),
    )
}

/// An event's day, and its time when it has one, in words: "Tue 1 Dec
/// 2026" or "Tue 1 Dec 2026, 14:30". As written: no zone is applied.
#[must_use]
pub fn when_words(on_day: Date, at_time: Option<TimeOfDay>) -> String {
    let day = on_day.strf("%a %-d %b %Y");
    match at_time {
        Some(t) => format!("{day}, {}", t.strf("%H:%M")),
        None => day.to_string(),
    }
}

/// A time of day as a form's field holds it ("14:30"), and back. A
/// blank field is no time.
#[must_use]
pub fn time_field(t: Option<TimeOfDay>) -> String {
    t.map(|t| t.strf("%H:%M").to_string()).unwrap_or_default()
}

/// # Errors
/// [`EventError::NotATime`] when the field holds something else.
pub fn parse_time_field(field: &str) -> Result<Option<TimeOfDay>, EventError> {
    let field = field.trim();
    if field.is_empty() {
        return Ok(None);
    }
    // `HH:MM` or `HH:MM:SS`; a fraction is not a field's.
    if field.contains('.') {
        return Err(EventError::NotATime);
    }
    TimeOfDay::parse(field)
        .map(|t| Some(to_the_minute(t)))
        .ok_or(EventError::NotATime)
}

/// A node an event is on or is going to, as far as the move rule needs:
/// which node, and which account it belongs to (`nodes.owner_id`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeOf<'a> {
    pub id: NodeId,
    pub owner: &'a str,
}

/// What a change of an event's node needs **beyond** edit rights on each
/// node involved (and, for an event with no node, being its author).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveNeeds {
    /// The node is the same, or the move stays inside one account, or an
    /// author is putting their own private event onto a node.
    Nothing,
    /// To a node of another account: only the owner of the node it
    /// leaves ([`NOT_YOURS_TO_MOVE`]).
    OwnerOfTheNodeItLeaves,
    /// Off its node: private to its author from then on, so only when the
    /// caller is that author **and** the node is theirs
    /// ([`NOT_YOURS_TO_DETACH`]). No admin bypass.
    AuthorWhoOwnsTheNode,
}

/// The move rule. `from` is where the event is, `to` where the request
/// puts it.
///
/// SECURITY: an editor of a shared node must not be able to keep one of
/// its events after the share ends. Two moves would do that: onto a node
/// of their own (they own it from then on), and off the node (it becomes
/// private to its author, who may be them). Both need the node's owner.
#[must_use]
pub fn move_needs(from: Option<NodeOf<'_>>, to: Option<NodeOf<'_>>) -> MoveNeeds {
    match (from, to) {
        (None, _) => MoveNeeds::Nothing,
        (Some(a), Some(b)) if a.id == b.id || a.owner == b.owner => MoveNeeds::Nothing,
        (Some(_), Some(_)) => MoveNeeds::OwnerOfTheNodeItLeaves,
        (Some(_), None) => MoveNeeds::AuthorWhoOwnsTheNode,
    }
}

/// Whether the caller meets [`MoveNeeds::AuthorWhoOwnsTheNode`].
#[must_use]
pub fn may_detach(caller: &str, author: &str, node_owner: &str) -> bool {
    caller == author && caller == node_owner
}

/// An event in an archive: exactly an [`Event`].
pub type BackupEvent = Event;

/// The events of an archive a restore takes back: each once, on a node
/// the archive restores (or on none), within the stored limits. An
/// archive is a file someone can edit.
#[must_use]
pub fn restorable(
    events: &[Event],
    restored_nodes: &std::collections::HashSet<NodeId>,
) -> Vec<Event> {
    let mut seen = std::collections::HashSet::new();
    events
        .iter()
        .filter(|e| e.node_id.is_none_or(|n| restored_nodes.contains(&n)))
        .filter(|e| seen.insert(e.id))
        .filter_map(|e| {
            let clean = normalize(EventInput {
                title: e.title.clone(),
                on_day: e.on_day,
                at_time: e.at_time,
                label: e.label.clone(),
                body: e.body.clone(),
                node_id: e.node_id,
            })
            .ok()?;
            Some(Event {
                title: clean.title,
                at_time: clean.at_time,
                label: clean.label,
                body: clean.body,
                ..e.clone()
            })
        })
        .collect()
}

/// "1 event" / "3 events".
#[must_use]
pub fn how_many(n: usize) -> String {
    if n == 1 {
        "1 event".to_string()
    } else {
        format!("{n} events")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn day(y: i32, m: u32, d: u32) -> Date {
        crate::when::ymd(y, m, d).unwrap()
    }

    fn input(title: &str) -> EventInput {
        EventInput {
            title: title.to_string(),
            on_day: day(2026, 12, 1),
            at_time: None,
            label: None,
            body: None,
            node_id: None,
        }
    }

    #[test]
    fn an_event_is_stored_trimmed_with_blanks_dropped_and_the_time_to_the_minute() {
        let clean = normalize(EventInput {
            at_time: TimeOfDay::from_hms(14, 30, 59),
            label: Some("  ".to_string()),
            body: Some("  line one\nline two \n".to_string()),
            ..input("  Dentist  ")
        })
        .unwrap();
        assert_eq!(clean.title, "Dentist");
        assert_eq!(clean.at_time, TimeOfDay::from_hms(14, 30, 0));
        assert_eq!(clean.label, None);
        assert_eq!(clean.body.as_deref(), Some("line one\nline two"));

        let labelled = normalize(EventInput {
            label: Some(" milestone ".to_string()),
            body: Some(" \n ".to_string()),
            ..input("Launch")
        })
        .unwrap();
        assert_eq!(labelled.label.as_deref(), Some("milestone"));
        assert_eq!(labelled.body, None);
    }

    #[test]
    fn a_refusal_names_a_field_and_a_limit_never_a_value() {
        assert_eq!(normalize(input("   ")), Err(EventError::NoTitle));
        let long = "é".repeat(MAX_TITLE + 1);
        assert_eq!(
            normalize(input(&long)),
            Err(EventError::TooLong {
                field: "title",
                max: MAX_TITLE
            })
        );
        // Characters, not bytes: 200 two-byte letters fit.
        assert!(normalize(input(&"é".repeat(MAX_TITLE))).is_ok());
        for bad in ["two\nlines", "a\0b", "tab\there"] {
            let refused = normalize(input(bad)).unwrap_err();
            assert_eq!(refused, EventError::NotOneLine { field: "title" });
            assert!(!refused.to_string().contains("two"));
        }
        assert_eq!(
            normalize(EventInput {
                label: Some("x".repeat(MAX_LABEL + 1)),
                ..input("a")
            }),
            Err(EventError::TooLong {
                field: "label",
                max: MAX_LABEL
            })
        );
        assert_eq!(
            normalize(EventInput {
                body: Some("a\0b".to_string()),
                ..input("a")
            }),
            Err(EventError::Unstorable { field: "text" })
        );
        assert_eq!(
            normalize(EventInput {
                body: Some("x".repeat(MAX_BODY + 1)),
                ..input("a")
            }),
            Err(EventError::TooLong {
                field: "text",
                max: MAX_BODY
            })
        );
        // (A year past 9999 is no date to `time`: refused when read.)
        for year in [1899, 2201, 9999] {
            assert!(matches!(
                normalize(EventInput {
                    on_day: day(year, 1, 1),
                    ..input("a")
                }),
                Err(EventError::DayOutOfRange { .. })
            ));
        }
    }

    #[test]
    fn an_event_has_occurred_once_its_day_has_passed_for_its_reader() {
        let today = day(2026, 11, 30);
        assert!(occurred(day(2026, 11, 29), today));
        assert!(!occurred(today, today), "today's is still to come");
        assert!(!occurred(day(2026, 12, 1), today));
    }

    #[test]
    fn a_page_shows_what_is_to_come_soonest_first_and_what_occurred_newest_first() {
        let listed = |id: u128, d: u32| ListedEvent {
            event: Event {
                id: EventId(Uuid::from_u128(id)),
                owner_id: "ann".to_string(),
                node_id: None,
                title: format!("e{id}"),
                on_day: day(2026, 11, d),
                at_time: None,
                label: None,
                body: None,
                created_at: Timestamp::now(),
                updated_at: Timestamp::now(),
            },
            node_title: None,
            node_kind: None,
            may_edit: true,
            people: Vec::new(),
            debriefed: false,
            no_debrief_needed: false,
        };
        let ids = |list: &[ListedEvent]| -> Vec<u128> {
            list.iter().map(|e| e.event.id.0.as_u128()).collect()
        };
        let split = by_day(
            vec![listed(1, 10), listed(2, 12), listed(3, 15), listed(4, 20)],
            day(2026, 11, 15),
        );
        assert_eq!(ids(&split.upcoming), [3, 4], "today's is still to come");
        assert_eq!(ids(&split.earlier), [2, 1]);

        let (from, to) = page_window(day(2026, 11, 30));
        assert_eq!(from, day(2025, 11, 30));
        assert_eq!((to - from).whole_days(), MAX_WINDOW_DAYS);
    }

    #[test]
    fn a_day_and_a_time_are_worded_and_typed_as_written() {
        let d = day(2026, 12, 1);
        assert_eq!(when_words(d, None), "Tue 1 Dec 2026");
        assert_eq!(
            when_words(d, TimeOfDay::from_hms(14, 30, 0)),
            "Tue 1 Dec 2026, 14:30"
        );
        assert_eq!(time_field(TimeOfDay::from_hms(9, 5, 0)), "09:05");
        assert_eq!(time_field(None), "");
        assert_eq!(parse_time_field("  "), Ok(None));
        assert_eq!(parse_time_field("09:05"), Ok(TimeOfDay::from_hms(9, 5, 0)));
        assert_eq!(
            parse_time_field("09:05:40"),
            Ok(TimeOfDay::from_hms(9, 5, 0))
        );
        assert_eq!(parse_time_field("25:00"), Err(EventError::NotATime));
        assert_eq!(parse_time_field("soon"), Err(EventError::NotATime));
    }

    #[test]
    fn a_restore_takes_back_only_people_of_their_own_account_on_events_that_are_there() {
        let (e1, e2) = (EventId(Uuid::from_u128(1)), EventId(Uuid::from_u128(2)));
        let (ann, bob) = (PersonId(Uuid::from_u128(10)), PersonId(Uuid::from_u128(11)));
        let row = |event, person, owner: &str| EventPersonRecord {
            event_id: event,
            person_id: person,
            owner_id: owner.to_string(),
            created_at: Timestamp::now(),
        };
        let events = std::collections::HashSet::from([e1]);
        let people = std::collections::HashMap::from([
            (ann, "alice".to_string()),
            (bob, "bert".to_string()),
        ]);
        let archive = vec![
            row(e1, ann, "alice"),
            row(e1, ann, "alice"),
            row(e2, ann, "alice"),
            // SECURITY: bert's person under alice's name.
            row(e1, bob, "alice"),
            row(e1, PersonId(Uuid::from_u128(99)), "alice"),
            row(e1, bob, "bert"),
        ];
        let back = restorable_people(&archive, &events, &people);
        let pairs: Vec<(PersonId, &str)> = back
            .iter()
            .map(|r| (r.person_id, r.owner_id.as_str()))
            .collect();
        assert_eq!(pairs, [(ann, "alice"), (bob, "bert")]);

        // No more of one account on one event than a save allows.
        let many: Vec<EventPersonRecord> = (0..MAX_PEOPLE_PER_EVENT as u128 + 5)
            .map(|i| row(e1, PersonId(Uuid::from_u128(100 + i)), "alice"))
            .collect();
        let all: std::collections::HashMap<PersonId, String> = many
            .iter()
            .map(|r| (r.person_id, "alice".to_string()))
            .collect();
        assert_eq!(
            restorable_people(&many, &events, &all).len(),
            MAX_PEOPLE_PER_EVENT
        );
    }

    #[test]
    fn only_a_project_or_an_area_has_events() {
        assert!(kind_holds_events(&NodeType::Project));
        assert!(kind_holds_events(&NodeType::Area));
        assert!(!kind_holds_events(&NodeType::Article));
        assert!(!kind_holds_events(&NodeType::Reference));
    }

    #[test]
    fn no_move_lets_an_editor_keep_a_shared_nodes_event() {
        let a = NodeId(Uuid::from_u128(1));
        let a2 = NodeId(Uuid::from_u128(2));
        let b = NodeId(Uuid::from_u128(3));
        let anns = |id| Some(NodeOf { id, owner: "ann" });
        let bobs = |id| Some(NodeOf { id, owner: "bob" });

        // Staying put, or inside one account, or attaching a private one.
        assert_eq!(move_needs(anns(a), anns(a)), MoveNeeds::Nothing);
        assert_eq!(move_needs(anns(a), anns(a2)), MoveNeeds::Nothing);
        assert_eq!(move_needs(None, anns(a)), MoveNeeds::Nothing);
        assert_eq!(move_needs(None, bobs(b)), MoveNeeds::Nothing);
        assert_eq!(move_needs(None, None), MoveNeeds::Nothing);
        // SECURITY: the two ways out of a shared node.
        assert_eq!(
            move_needs(anns(a), bobs(b)),
            MoveNeeds::OwnerOfTheNodeItLeaves
        );
        assert_eq!(move_needs(anns(a), None), MoveNeeds::AuthorWhoOwnsTheNode);

        // Off its node: only an author on their own node.
        assert!(may_detach("ann", "ann", "ann"));
        assert!(!may_detach("bob", "bob", "ann"), "an editor's own event");
        assert!(
            !may_detach("ann", "bob", "ann"),
            "the owner, not its author"
        );
        assert!(!may_detach("eve", "ann", "ann"));
    }

    #[test]
    fn a_restore_takes_back_each_event_once_on_a_restored_node_within_the_limits() {
        let kept = NodeId(Uuid::from_u128(1));
        let gone = NodeId(Uuid::from_u128(2));
        let now = Timestamp::now();
        let ev = |id: u128, node: Option<NodeId>, title: &str| Event {
            id: EventId(Uuid::from_u128(id)),
            owner_id: "ann".to_string(),
            node_id: node,
            title: title.to_string(),
            on_day: day(2026, 12, 1),
            at_time: TimeOfDay::from_hms(9, 0, 30),
            label: Some(" ".to_string()),
            body: None,
            created_at: now,
            updated_at: now,
        };
        let archive = vec![
            ev(1, Some(kept), "on a restored node"),
            ev(2, None, "on no node"),
            ev(3, Some(gone), "its node is not in the archive"),
            ev(1, Some(kept), "the same id again"),
            ev(4, None, "  "),
            ev(5, None, &"x".repeat(MAX_TITLE + 1)),
        ];
        let back = restorable(&archive, &std::collections::HashSet::from([kept]));
        let ids: Vec<u128> = back.iter().map(|e| e.id.0.as_u128()).collect();
        assert_eq!(ids, vec![1, 2]);
        // As a save would have stored them.
        assert_eq!(back[0].at_time, TimeOfDay::from_hms(9, 0, 0));
        assert_eq!(back[0].label, None);
    }

    #[test]
    fn an_event_reads_back_from_json_as_it_was_written() {
        let now = Timestamp::parse("2026-11-30T08:00:00Z").unwrap();
        let event = Event {
            id: EventId(Uuid::from_u128(7)),
            owner_id: "ann".to_string(),
            node_id: None,
            title: "Dentist".to_string(),
            on_day: day(2026, 12, 1),
            at_time: TimeOfDay::from_hms(14, 30, 0),
            label: Some("appointment".to_string()),
            body: None,
            created_at: now,
            updated_at: now,
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["on_day"], "2026-12-01");
        assert_eq!(json["at_time"], "14:30:00");
        assert_eq!(serde_json::from_value::<Event>(json).unwrap(), event);
        // An update is the event's fields beside its version.
        let update: EventUpdate = serde_json::from_value(serde_json::json!({
            "title": "Dentist", "on_day": "2026-12-02",
            "expected_updated_at": "2026-11-30T08:00:00Z"
        }))
        .unwrap();
        assert_eq!(update.event.on_day, day(2026, 12, 2));
        assert_eq!(update.expected_updated_at, now);
        assert_eq!(how_many(1), "1 event");
        assert_eq!(how_many(3), "3 events");
    }
}
