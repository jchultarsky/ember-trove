//! The Project Plan (S12, #386; ONTOLOGY §10): what will happen on a
//! Project, in time order.
//!
//! Nothing here is stored. The Plan is a view over two things the Project
//! already has: its events still to come (some of them milestones) and its
//! tasks still to do that carry a due date (§9.3: the stored fact stays the
//! due date). The page reads each from the route that follows the node and
//! this module puts them in order.
//!
//! **A timeline of days, not bars** (owner decision, 2026-11-30): an event
//! has no end and a task no start (§11), so nothing here has a length.

use crate::when::{Date, Strf, TimeOfDay};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::birthday::month_name;
use crate::event::{ListedEvent, occurred};
use crate::task::{ListedTask, is_overdue};

/// The label that makes an event a milestone (§10: "a Milestone is an
/// Event labelled `milestone`"). What the form's switch writes.
pub const MILESTONE: &str = "milestone";

/// Whether an event's label makes it a milestone: the word, whatever its
/// case and the spaces round it. The one reader of that.
#[must_use]
pub fn is_milestone(label: Option<&str>) -> bool {
    label.is_some_and(|l| l.trim().eq_ignore_ascii_case(MILESTONE))
}

/// The label an event form sends: [`MILESTONE`] when its switch is on,
/// what was typed otherwise. An event has one label, so a milestone
/// carries no other; and a typed "milestone" with the switch off is kept
/// as typed (the switch then shows on at the next opening).
#[must_use]
pub fn form_label(milestone: bool, typed: &str) -> String {
    if milestone {
        MILESTONE.to_string()
    } else {
        typed.to_string()
    }
}

/// A Project's next milestone, as its dashboard card is answered it
/// (S12b, #388): the earliest one on or after the day the reader called
/// today. An event on a node follows the node, so whoever is shown the
/// card may read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NextMilestone {
    pub title: String,
    /// The calendar day, as written.
    pub on_day: Date,
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub at_time: Option<TimeOfDay>,
}

impl NextMilestone {
    /// Whether the card still shows it: not once its day has passed for
    /// this reader (a page left open over midnight).
    #[must_use]
    pub fn still_to_come(&self, today: Date) -> bool {
        !occurred(self.on_day, today)
    }

    /// The card's line after the title: "Fri 11 Dec, in 10 days". The
    /// year is said only when it is not this one.
    #[must_use]
    pub fn when_words(&self, today: Date) -> String {
        let day = if self.on_day.year() == today.year() {
            self.on_day.strf("%a %-d %b")
        } else {
            self.on_day.strf("%a %-d %b %Y")
        };
        format!("{day}, {}", away_words(self.on_day, today))
    }
}

/// How far off a day is: "today", "tomorrow", "in 10 days".
#[must_use]
pub fn away_words(day: Date, today: Date) -> String {
    match (day - today).whole_days() {
        0 => "today".to_string(),
        1 => "tomorrow".to_string(),
        n if n > 1 => format!("in {n} days"),
        -1 => "yesterday".to_string(),
        n => format!("{} days ago", -n),
    }
}

/// One thing a day of the Plan holds.
#[derive(Debug, Clone)]
pub enum PlanItem {
    /// A milestone, with how many of the Project's tasks are still to do
    /// and due on its day or before (overdue ones among them).
    Milestone {
        event: ListedEvent,
        due_by: usize,
    },
    Event(ListedEvent),
    /// A task still to do, on its due date.
    Task(ListedTask),
}

/// A day that has something on it.
#[derive(Debug, Clone)]
pub struct PlanDay {
    pub day: Date,
    /// Milestones, then the other events (those with no time first, then
    /// by time), then the tasks due, as the list gave them.
    pub items: Vec<PlanItem>,
}

/// The days of one month, for its heading.
#[derive(Debug, Clone)]
pub struct PlanMonth {
    pub year: i32,
    pub month: u32,
    pub days: Vec<PlanDay>,
}

/// A Project's plan as its page shows it.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// Tasks still to do whose due date has passed, oldest first.
    pub overdue: Vec<ListedTask>,
    /// Today and later, in calendar order.
    pub months: Vec<PlanMonth>,
    /// Tasks still to do with no due date: counted, not listed.
    pub undated: usize,
    /// Events whose day has passed: they are in History.
    pub earlier_events: usize,
}

impl Plan {
    /// How many things the Plan lists: the section's count.
    #[must_use]
    pub fn listed(&self) -> usize {
        self.overdue.len()
            + self
                .months
                .iter()
                .flat_map(|m| &m.days)
                .map(|d| d.items.len())
                .sum::<usize>()
    }
}

/// The Plan of a Project from its events and its tasks, around the
/// reader's own today. Done and cancelled tasks are no part of a plan.
#[must_use]
pub fn plan(events: &[ListedEvent], tasks: &[ListedTask], today: Date) -> Plan {
    let to_do: Vec<&ListedTask> = tasks.iter().filter(|t| !t.status.is_terminal()).collect();
    let undated = to_do.iter().filter(|t| t.due_date.is_none()).count();
    let mut overdue: Vec<ListedTask> = to_do
        .iter()
        .filter(|t| is_overdue(&t.status, t.due_date, today))
        .map(|t| (*t).clone())
        .collect();
    // Stable: two tasks due one day stay as the list had them.
    overdue.sort_by_key(|t| t.due_date);
    let due_by = |day: Date| {
        to_do
            .iter()
            .filter(|t| t.due_date.is_some_and(|d| d <= day))
            .count()
    };

    let (earlier, mut coming): (Vec<&ListedEvent>, Vec<&ListedEvent>) =
        events.iter().partition(|e| occurred(e.event.on_day, today));
    // `false` sorts first: a day's milestones lead it.
    coming.sort_by_key(|e| {
        (
            e.event.on_day,
            !is_milestone(e.event.label.as_deref()),
            e.event.at_time,
        )
    });
    let mut due: Vec<(Date, &ListedTask)> = to_do
        .iter()
        .filter_map(|t| t.due_date.filter(|d| *d >= today).map(|d| (d, *t)))
        .collect();
    due.sort_by_key(|(d, _)| *d);

    let mut days: Vec<PlanDay> = Vec::new();
    let mut put = |day: Date, item: PlanItem| match days.last_mut() {
        Some(last) if last.day == day => last.items.push(item),
        _ => days.push(PlanDay {
            day,
            items: vec![item],
        }),
    };
    // Two sorted runs merged: on one day the events come before the tasks.
    let mut due = due.into_iter().peekable();
    for event in coming {
        let day = event.event.on_day;
        while let Some((d, task)) = due.next_if(|(d, _)| *d < day) {
            put(d, PlanItem::Task(task.clone()));
        }
        put(
            day,
            if is_milestone(event.event.label.as_deref()) {
                PlanItem::Milestone {
                    event: event.clone(),
                    due_by: due_by(day),
                }
            } else {
                PlanItem::Event(event.clone())
            },
        );
    }
    for (d, task) in due {
        put(d, PlanItem::Task(task.clone()));
    }

    let mut months: Vec<PlanMonth> = Vec::new();
    for day in days {
        match months.last_mut() {
            Some(m)
                if (m.year, m.month) == (day.day.year(), u32::from(u8::from(day.day.month()))) =>
            {
                m.days.push(day)
            }
            _ => months.push(PlanMonth {
                year: day.day.year(),
                month: u32::from(u8::from(day.day.month())),
                days: vec![day],
            }),
        }
    }
    Plan {
        overdue,
        months,
        undated,
        earlier_events: earlier.len(),
    }
}

/// A month's heading: "December 2026".
#[must_use]
pub fn month_words(year: i32, month: u32) -> String {
    format!("{} {year}", month_name(month).unwrap_or_default())
        .trim()
        .to_string()
}

/// A day under its month's heading: "Today", "Tomorrow", or "Thu 10".
#[must_use]
pub fn day_words(day: Date, today: Date) -> String {
    match (day - today).whole_days() {
        0 => "Today".to_string(),
        1 => "Tomorrow".to_string(),
        _ => day.strf("%a %-d").to_string(),
    }
}

/// What a milestone says of the tasks before it. A count of due dates
/// and no more: a task with no due date is before nothing.
#[must_use]
pub fn due_by_words(n: usize) -> String {
    match n {
        0 => "No task is due by then".to_string(),
        1 => "1 task to do by then".to_string(),
        n => format!("{n} tasks to do by then"),
    }
}

/// The line for tasks the Plan can't place, or `None` when there are none.
#[must_use]
pub fn undated_words(n: usize) -> Option<String> {
    match n {
        0 => None,
        1 => Some("1 task has no due date, so it is not in the plan.".to_string()),
        n => Some(format!(
            "{n} tasks have no due date, so they are not in the plan."
        )),
    }
}

/// How far ahead a milestone is offered as a new task's due date (#467).
pub const SUGGEST_MILESTONE_DAYS: i64 = 14;
/// How far ahead another event is offered, when no milestone is.
pub const SUGGEST_EVENT_DAYS: i64 = 7;

/// A due date offered to a task being made on a Project (#467): the day,
/// and what is on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub day: Date,
    pub title: String,
    pub milestone: bool,
}

impl Suggestion {
    /// The chip's words: "Due Fri 18 · Launch".
    #[must_use]
    pub fn words(&self, today: Date) -> String {
        format!("Due {} \u{b7} {}", day_words(self.day, today), self.title)
    }
}

/// The due date to offer a task made on `node` (#467): the soonest
/// milestone of `node` from `today` to [`SUGGEST_MILESTONE_DAYS`] ahead;
/// with none, its soonest other event to [`SUGGEST_EVENT_DAYS`] ahead.
/// Only `node`'s own events: a date from another node is a guess. Never
/// applied on its own: the form offers it, and a task left alone stays
/// undated.
#[must_use]
pub fn suggested_due(
    events: &[ListedEvent],
    node: crate::id::NodeId,
    today: Date,
) -> Option<Suggestion> {
    let soonest = |milestone: bool, days: i64| {
        let last = today + time::Duration::days(days);
        events
            .iter()
            .filter(|e| {
                e.event.node_id == Some(node)
                    && is_milestone(e.event.label.as_deref()) == milestone
                    && e.event.on_day >= today
                    && e.event.on_day <= last
            })
            .min_by(|a, b| {
                (a.event.on_day, a.event.at_time, &a.event.title).cmp(&(
                    b.event.on_day,
                    b.event.at_time,
                    &b.event.title,
                ))
            })
            .map(|e| Suggestion {
                day: e.event.on_day,
                title: e.event.title.clone(),
                milestone,
            })
    };
    soonest(true, SUGGEST_MILESTONE_DAYS).or_else(|| soonest(false, SUGGEST_EVENT_DAYS))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;
    use crate::id::{EventId, NodeId, TaskId};
    use crate::task::{Task, TaskPriority, TaskStatus};
    use crate::when::{TimeOfDay, Timestamp};
    use uuid::Uuid;

    fn day(y: i32, m: u32, d: u32) -> Date {
        crate::when::ymd(y, m, d).unwrap()
    }

    fn event(title: &str, on: Date, at: Option<(u32, u32)>, label: Option<&str>) -> ListedEvent {
        ListedEvent {
            event: Event {
                id: EventId(Uuid::new_v4()),
                owner_id: "me".into(),
                node_id: Some(NodeId(Uuid::from_u128(1))),
                title: title.into(),
                on_day: on,
                at_time: at.and_then(|(h, m)| TimeOfDay::from_hms(h, m, 0)),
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

    /// #467: the soonest milestone within two weeks, else the soonest
    /// other event within one; only the node's own; nothing past.
    #[test]
    fn a_new_task_is_offered_the_nodes_next_milestone_else_its_next_event() {
        let dd = |n: u32| day(2026, 12, n);
        let today = dd(11);
        let node = NodeId(Uuid::from_u128(1));
        let ms = Some("milestone");
        let mut elsewhere = event("other node's", dd(12), None, ms);
        elsewhere.event.node_id = Some(NodeId(Uuid::from_u128(2)));
        let events = vec![
            event("past", dd(10), None, ms),
            elsewhere,
            event("call", dd(12), None, Some("call")),
            event("launch", dd(20), None, ms),
            event("beta", dd(25), None, ms),
        ];
        let got = suggested_due(&events, node, today).expect("a suggestion");
        assert_eq!(
            (got.day, got.title.as_str(), got.milestone),
            (dd(20), "launch", true),
            "a milestone first, though the call is sooner"
        );
        assert_eq!(got.words(today), "Due Sun 20 \u{b7} launch");
        // No milestone within 14 days: the soonest other event within 7.
        let events = vec![
            event("late call", dd(17), None, Some("call")),
            event("call", dd(13), Some((9, 0)), Some("call")),
            event("far milestone", dd(26), None, ms),
        ];
        let got = suggested_due(&events, node, today).expect("a suggestion");
        assert_eq!((got.day, got.milestone), (dd(13), false));
        // An event today counts; one a week and a day away does not.
        assert_eq!(
            suggested_due(&[event("today", today, None, None)], node, today).map(|s| s.day),
            Some(today)
        );
        assert_eq!(
            suggested_due(&[event("far", dd(19), None, None)], node, today),
            None
        );
        assert_eq!(suggested_due(&[], node, today), None);
    }

    fn task(title: &str, due: Option<Date>, status: TaskStatus) -> ListedTask {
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
                sort_order: 0,
                completed_at: None,
                decision_since: None,
                created_at: Timestamp::UNIX_EPOCH,
                updated_at: Timestamp::UNIX_EPOCH,
            },
            blocked_by: 0,
            mentions: vec![],
            waiting: None,
        }
    }

    /// The plan as lines, to compare.
    fn said(plan: &Plan) -> Vec<String> {
        let mut lines: Vec<String> = plan
            .overdue
            .iter()
            .map(|t| format!("overdue {}", t.title))
            .collect();
        for month in &plan.months {
            lines.push(format!("# {}", month_words(month.year, month.month)));
            for d in &month.days {
                for item in &d.items {
                    lines.push(match item {
                        PlanItem::Milestone { event, due_by } => {
                            format!("{} M {} ({due_by})", d.day.day(), event.event.title)
                        }
                        PlanItem::Event(e) => format!("{} e {}", d.day.day(), e.event.title),
                        PlanItem::Task(t) => format!("{} t {}", d.day.day(), t.title),
                    });
                }
            }
        }
        lines
    }

    #[test]
    fn a_milestone_is_an_event_labelled_so_whatever_its_case() {
        for label in ["milestone", " Milestone ", "MILESTONE"] {
            assert!(is_milestone(Some(label)), "{label:?}");
        }
        for label in ["", "milestones", "mile stone", "a milestone", "deadline"] {
            assert!(!is_milestone(Some(label)), "{label:?}");
        }
        assert!(!is_milestone(None));
        // The switch writes the word; off, what was typed stands.
        assert_eq!(form_label(true, "launch"), MILESTONE);
        assert_eq!(form_label(false, "launch"), "launch");
        assert_eq!(form_label(false, ""), "");
        assert!(is_milestone(Some(&form_label(true, ""))));
    }

    #[test]
    fn a_plan_is_overdue_tasks_then_the_days_to_come_in_order() {
        let today = day(2026, 12, 1);
        let events = [
            event("Kick-off", day(2026, 11, 20), None, Some("milestone")),
            event("Review", day(2026, 12, 10), Some((15, 0)), None),
            event("Beta", day(2026, 12, 10), Some((17, 0)), Some("Milestone")),
            event("Offsite", day(2026, 12, 10), None, None),
            event("Launch", day(2027, 1, 15), None, Some("milestone")),
            event("Today's call", today, Some((9, 0)), None),
        ];
        let tasks = [
            task("Late B", Some(day(2026, 11, 28)), TaskStatus::Open),
            task("Late A", Some(day(2026, 11, 3)), TaskStatus::Waiting),
            task("Done late", Some(day(2026, 11, 3)), TaskStatus::Done),
            task("Due today", Some(today), TaskStatus::Open),
            task("Draft", Some(day(2026, 12, 10)), TaskStatus::Open),
            task("Between", Some(day(2026, 12, 20)), TaskStatus::Waiting),
            task("Dropped", Some(day(2026, 12, 20)), TaskStatus::Cancelled),
            task("After", Some(day(2027, 2, 1)), TaskStatus::Open),
            task("Someday", None, TaskStatus::Open),
            task("Someday, done", None, TaskStatus::Done),
        ];
        let plan = plan(&events, &tasks, today);
        assert_eq!(
            said(&plan),
            [
                "overdue Late A",
                "overdue Late B",
                "# December 2026",
                "1 e Today's call",
                "1 t Due today",
                // The milestone leads its day; two late, one today, one that day.
                "10 M Beta (4)",
                "10 e Offsite",
                "10 e Review",
                "10 t Draft",
                "20 t Between",
                "# January 2027",
                "15 M Launch (5)",
                "# February 2027",
                "1 t After",
            ]
        );
        assert_eq!(plan.undated, 1);
        assert_eq!(plan.earlier_events, 1);
        assert_eq!(plan.listed(), 11);
    }

    #[test]
    fn an_empty_project_has_an_empty_plan() {
        let nothing = plan(&[], &[], day(2026, 12, 1));
        assert!(nothing.overdue.is_empty() && nothing.months.is_empty());
        assert_eq!(
            (nothing.undated, nothing.earlier_events, nothing.listed()),
            (0, 0, 0)
        );
        // Only finished tasks and past events: still nothing to come.
        let past = plan(
            &[event("Was", day(2026, 11, 1), None, None)],
            &[task("Did", Some(day(2026, 12, 5)), TaskStatus::Done)],
            day(2026, 12, 1),
        );
        assert_eq!(past.listed(), 0);
        assert_eq!(past.earlier_events, 1);
    }

    #[test]
    fn a_cards_next_milestone_says_when_and_how_far_off() {
        let today = day(2026, 12, 1);
        let at = |on| NextMilestone {
            title: "Launch".into(),
            on_day: on,
            at_time: None,
        };
        assert_eq!(at(today).when_words(today), "Tue 1 Dec, today");
        assert_eq!(
            at(day(2026, 12, 2)).when_words(today),
            "Wed 2 Dec, tomorrow"
        );
        assert_eq!(
            at(day(2026, 12, 11)).when_words(today),
            "Fri 11 Dec, in 10 days"
        );
        // Another year is said.
        assert_eq!(
            at(day(2027, 1, 15)).when_words(today),
            "Fri 15 Jan 2027, in 45 days"
        );
        // A page left open over midnight stops showing it.
        assert!(at(today).still_to_come(today));
        assert!(!at(today).still_to_come(day(2026, 12, 2)));
        assert_eq!(away_words(day(2026, 11, 30), today), "yesterday");
        assert_eq!(away_words(day(2026, 11, 28), today), "3 days ago");
        // An older answer without a time still reads.
        let read: NextMilestone =
            serde_json::from_str(r#"{"title":"Launch","on_day":"2026-12-11"}"#).unwrap();
        assert_eq!(read, at(day(2026, 12, 11)));
    }

    #[test]
    fn the_words_of_a_plan() {
        let today = day(2026, 12, 1);
        assert_eq!(day_words(today, today), "Today");
        assert_eq!(day_words(day(2026, 12, 2), today), "Tomorrow");
        assert_eq!(day_words(day(2026, 12, 10), today), "Thu 10");
        assert_eq!(month_words(2027, 1), "January 2027");
        assert_eq!(due_by_words(0), "No task is due by then");
        assert_eq!(due_by_words(1), "1 task to do by then");
        assert_eq!(due_by_words(4), "4 tasks to do by then");
        assert_eq!(undated_words(0), None);
        assert!(undated_words(1).unwrap().starts_with("1 task has"));
        assert!(undated_words(3).unwrap().starts_with("3 tasks have"));
    }
}
