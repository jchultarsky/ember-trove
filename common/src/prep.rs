//! The prep sheet (readiness, slice 3; #449): one Project on one page,
//! read before a call. It is a view over reads the Project page already
//! makes (the Brief, the tasks, the events, the people, History), so it
//! has no route and no rule of sight of its own. This module is what the
//! sheet decides: what is on it and in what order.
//!
//! - **Whose move** comes from the task states that exist (§9.3): an open
//!   task is something we owe, a waiting task something they owe. Done
//!   and cancelled tasks are no one's move.
//! - **When a task last changed** is all that is stored (`updated_at`
//!   moves on any edit), so it is said as exactly that, never as "waiting
//!   since" (owner decision, 2026-12-09).
//! - **What changed since**: the last event on the Project that has
//!   occurred (a call, once slice 4 records calls), or the last 30 days
//!   when there is none or when the reader asks for them.

use crate::event::ListedEvent;
use crate::history::{Chronology, HistoryItem, OccurredEvent};
use crate::plan::is_milestone;
use crate::task::{ListedTask, TaskStatus};
use crate::when::{Date, Timestamp, days_between};

/// The window used when there is no event to start from.
pub const WINDOW_DAYS: i64 = 30;

/// How many events to come the sheet names.
pub const NEXT_EVENTS: usize = 3;

/// The tasks that are someone's move.
#[derive(Debug, Clone, Default)]
pub struct WhoseMove {
    /// Open tasks: dated ones first, earliest due first (so overdue ones
    /// lead), then undated ones in the list's own order.
    pub we_owe: Vec<ListedTask>,
    /// Waiting tasks, the longest unchanged first.
    pub they_owe: Vec<ListedTask>,
}

/// Who owes what on a Project, from its tasks.
#[must_use]
pub fn whose_move(tasks: &[ListedTask]) -> WhoseMove {
    let mut we_owe: Vec<ListedTask> = tasks
        .iter()
        .filter(|t| t.status == TaskStatus::Open)
        .cloned()
        .collect();
    // `None` sorts first in an `Option`; an undated task goes last.
    we_owe.sort_by(|a, b| {
        (a.due_date.is_none(), a.due_date, a.sort_order).cmp(&(
            b.due_date.is_none(),
            b.due_date,
            b.sort_order,
        ))
    });
    let mut they_owe: Vec<ListedTask> = tasks
        .iter()
        .filter(|t| t.status == TaskStatus::Waiting)
        .cloned()
        .collect();
    // Longest waiting first (#455): by the day it has waited since, and
    // those with no day (from before it was recorded) after, oldest
    // change first.
    they_owe.sort_by_key(|t| {
        (
            t.waiting.is_none(),
            t.waiting.as_ref().map(|w| w.since),
            t.updated_at,
            t.sort_order,
        )
    });
    WhoseMove { we_owe, they_owe }
}

/// How long ago a task last changed, in the reader's days. Said as a
/// change, never as how long it has waited: for a task with no recorded
/// day (`ListedTask::waiting`; #455), nothing stores that.
#[must_use]
pub fn changed_words(changed_on: Date, today: Date) -> String {
    match days_between(changed_on, today) {
        i64::MIN..=0 => "changed today".into(),
        1 => "changed yesterday".into(),
        n => format!("changed {n} days ago"),
    }
}

/// The milestones and other events still to come, soonest first, at
/// most [`NEXT_EVENTS`]. A milestone is `plan::is_milestone`, as on the
/// Plan. Tasks are not here: they are under whose move.
#[must_use]
pub fn next_events(events: &[ListedEvent], today: Date) -> Vec<ListedEvent> {
    let mut to_come: Vec<&ListedEvent> =
        events.iter().filter(|e| e.event.on_day >= today).collect();
    to_come.sort_by_key(|e| {
        (
            e.event.on_day,
            !is_milestone(e.event.label.as_deref()),
            e.event.at_time.is_some(),
            e.event.at_time,
        )
    });
    to_come.into_iter().take(NEXT_EVENTS).cloned().collect()
}

/// Where "what changed" starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Since {
    /// The last event on the Project that has occurred, when there is one.
    #[default]
    LastEvent,
    /// The last [`WINDOW_DAYS`] days.
    Window,
}

/// The start the sheet uses, and the words that say what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    pub at: Timestamp,
    /// The event it starts from, when it starts from one.
    pub event: Option<String>,
}

impl Start {
    /// The heading's words.
    #[must_use]
    pub fn words(&self) -> String {
        match &self.event {
            Some(title) => format!("Since the last event: {title}"),
            None => format!("In the last {WINDOW_DAYS} days"),
        }
    }
}

/// Where the changes start: the newest occurred event (its place in the
/// reader's time, as History has it) when asked and there is one, else
/// [`WINDOW_DAYS`] before `now`.
#[must_use]
pub fn start(since: Since, occurred: &[OccurredEvent], now: Timestamp) -> Start {
    let window = Start {
        at: now
            .checked_sub(time::Duration::days(WINDOW_DAYS))
            .unwrap_or(Timestamp::UNIX_EPOCH),
        event: None,
    };
    if since == Since::Window {
        return window;
    }
    occurred
        .iter()
        .max_by_key(|o| o.at)
        .map(|o| Start {
            at: o.at,
            event: Some(o.event.event.title.clone()),
        })
        .unwrap_or(window)
}

/// What changed from `start` on, newest first.
#[derive(Debug, Clone, Default)]
pub struct Changes {
    pub items: Vec<HistoryItem>,
    /// The changes read did not reach back to `start` (the server cut
    /// them): older ones may be missing. The notes and events are all
    /// there.
    pub cut: bool,
}

/// The lines of a History from `start` on (the event it starts from
/// included, so the sheet opens on the last call).
#[must_use]
pub fn changes_since(history: Chronology, start: Timestamp) -> Changes {
    Changes {
        cut: history.changes_cut_at.is_some_and(|cut| cut > start),
        items: history
            .items
            .into_iter()
            .filter(|item| item.at() >= start)
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;
    use crate::id::{EventId, NodeId, TaskId};
    use crate::task::{Task, TaskPriority};
    use crate::when::{TimeOfDay, ymd};
    use uuid::Uuid;

    fn day(m: u32, d: u32) -> Date {
        ymd(2026, m, d).unwrap()
    }

    fn at(m: u32, d: u32) -> Timestamp {
        Timestamp::start_of(day(m, d))
    }

    fn task(
        title: &str,
        status: TaskStatus,
        due: Option<Date>,
        order: i32,
        changed: Timestamp,
    ) -> ListedTask {
        ListedTask {
            task: Task {
                id: TaskId(Uuid::new_v4()),
                node_id: NodeId(Uuid::from_u128(1)),
                owner_id: "me".into(),
                title: title.into(),
                status,
                priority: TaskPriority::Medium,
                focus_date: None,
                due_date: due,
                sort_order: order,
                completed_at: None,
                decision_since: None,
                created_at: Timestamp::UNIX_EPOCH,
                updated_at: changed,
            },
            blocked_by: 0,
            mentions: vec![],
            waiting: None,
        }
    }

    #[test]
    fn they_owe_longest_waiting_first_and_unrecorded_after() {
        let waiting = |title: &str, since: Option<u32>, changed: u32| ListedTask {
            waiting: since.map(|d| crate::task_waiting::Waiting {
                since: day(12, d),
                on: None,
            }),
            ..task(title, TaskStatus::Waiting, None, 0, at(12, changed))
        };
        let moves = whose_move(&[
            waiting("recent", Some(8), 1),
            waiting("unrecorded early", None, 2),
            waiting("oldest", Some(1), 9),
            waiting("unrecorded late", None, 5),
        ]);
        let titles: Vec<&str> = moves.they_owe.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(
            titles,
            ["oldest", "recent", "unrecorded early", "unrecorded late"]
        );
    }

    fn event(title: &str, on: Date, time: Option<(u32, u32)>, label: Option<&str>) -> ListedEvent {
        ListedEvent {
            event: Event {
                id: EventId(Uuid::new_v4()),
                owner_id: "me".into(),
                node_id: Some(NodeId(Uuid::from_u128(1))),
                title: title.into(),
                on_day: on,
                at_time: time.and_then(|(h, m)| TimeOfDay::from_hms(h, m, 0)),
                label: label.map(str::to_string),
                body: None,
                created_at: Timestamp::UNIX_EPOCH,
                updated_at: Timestamp::UNIX_EPOCH,
            },
            node_title: None,
            node_kind: None,
            may_edit: true,
            people: Vec::new(),
            debriefed: false,
            no_debrief_needed: false,
        }
    }

    fn titles(tasks: &[ListedTask]) -> Vec<&str> {
        tasks.iter().map(|t| t.title.as_str()).collect()
    }

    #[test]
    fn open_tasks_are_ours_and_waiting_ones_theirs() {
        let tasks = vec![
            task("undated b", TaskStatus::Open, None, 2, at(1, 1)),
            task("due later", TaskStatus::Open, Some(day(3, 1)), 0, at(1, 1)),
            task("undated a", TaskStatus::Open, None, 1, at(1, 1)),
            task("overdue", TaskStatus::Open, Some(day(1, 5)), 9, at(1, 1)),
            task("they: recent", TaskStatus::Waiting, None, 0, at(2, 20)),
            task(
                "they: long",
                TaskStatus::Waiting,
                Some(day(1, 1)),
                0,
                at(1, 2),
            ),
            task("done", TaskStatus::Done, Some(day(1, 1)), 0, at(1, 1)),
            task("cancelled", TaskStatus::Cancelled, None, 0, at(1, 1)),
        ];
        let moves = whose_move(&tasks);
        assert_eq!(
            titles(&moves.we_owe),
            ["overdue", "due later", "undated a", "undated b"]
        );
        assert_eq!(titles(&moves.they_owe), ["they: long", "they: recent"]);
    }

    #[test]
    fn a_change_is_said_as_a_change() {
        assert_eq!(changed_words(day(2, 10), day(2, 10)), "changed today");
        assert_eq!(changed_words(day(2, 11), day(2, 10)), "changed today");
        assert_eq!(changed_words(day(2, 9), day(2, 10)), "changed yesterday");
        assert_eq!(changed_words(day(1, 1), day(2, 10)), "changed 40 days ago");
    }

    #[test]
    fn the_next_events_are_the_soonest_a_days_milestone_first() {
        let today = day(3, 10);
        let events = vec![
            event("past", day(3, 9), None, None),
            event("later", day(4, 1), None, None),
            event("call", day(3, 12), Some((9, 0)), Some("call")),
            event("launch", day(3, 12), Some((15, 0)), Some("milestone")),
            event("today", today, None, None),
            event("far", day(5, 1), None, None),
        ];
        let next: Vec<String> = next_events(&events, today)
            .into_iter()
            .map(|e| e.event.title)
            .collect();
        assert_eq!(next, ["today", "launch", "call"]);
    }

    fn occurred(title: &str, when: Timestamp) -> OccurredEvent {
        OccurredEvent {
            at: when,
            event: event(title, when.date(), None, Some("call")),
        }
    }

    #[test]
    fn the_changes_start_at_the_last_event_or_the_window() {
        let now = at(3, 31);
        let events = [
            occurred("kickoff", at(1, 10)),
            occurred("check-in", at(3, 2)),
        ];
        let from_event = start(Since::LastEvent, &events, now);
        assert_eq!(from_event.at, at(3, 2));
        assert_eq!(from_event.words(), "Since the last event: check-in");

        let window = start(Since::Window, &events, now);
        assert_eq!(window.at, at(3, 1));
        assert_eq!(window.words(), "In the last 30 days");
        // No event: the window, and it says so.
        assert_eq!(start(Since::LastEvent, &[], now), window);
    }

    #[test]
    fn changes_from_the_start_on_include_the_event_it_starts_from() {
        let call = occurred("check-in", at(3, 2));
        let history = crate::history::merge_with_events(
            Vec::new(),
            Vec::new(),
            false,
            vec![occurred("kickoff", at(1, 10)), call.clone()],
        );
        let changes = changes_since(history, call.at);
        assert_eq!(changes.items.len(), 1);
        assert_eq!(changes.items[0].at(), call.at);
        assert!(!changes.cut);
    }

    #[test]
    fn a_cut_read_is_said_only_when_it_ends_after_the_start() {
        let read_to = Chronology {
            items: Vec::new(),
            changes_cut_at: Some(at(3, 5)),
        };
        assert!(changes_since(read_to.clone(), at(3, 1)).cut);
        assert!(!changes_since(read_to, at(3, 10)).cut);
    }
}
