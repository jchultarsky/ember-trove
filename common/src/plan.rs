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

use chrono::{Datelike, NaiveDate};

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
    pub day: NaiveDate,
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
pub fn plan(events: &[ListedEvent], tasks: &[ListedTask], today: NaiveDate) -> Plan {
    let to_do: Vec<&ListedTask> = tasks.iter().filter(|t| !t.status.is_terminal()).collect();
    let undated = to_do.iter().filter(|t| t.due_date.is_none()).count();
    let mut overdue: Vec<ListedTask> = to_do
        .iter()
        .filter(|t| is_overdue(&t.status, t.due_date, today))
        .map(|t| (*t).clone())
        .collect();
    // Stable: two tasks due one day stay as the list had them.
    overdue.sort_by_key(|t| t.due_date);
    let due_by = |day: NaiveDate| {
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
    let mut due: Vec<(NaiveDate, &ListedTask)> = to_do
        .iter()
        .filter_map(|t| t.due_date.filter(|d| *d >= today).map(|d| (d, *t)))
        .collect();
    due.sort_by_key(|(d, _)| *d);

    let mut days: Vec<PlanDay> = Vec::new();
    let mut put = |day: NaiveDate, item: PlanItem| match days.last_mut() {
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
            Some(m) if (m.year, m.month) == (day.day.year(), day.day.month()) => m.days.push(day),
            _ => months.push(PlanMonth {
                year: day.day.year(),
                month: day.day.month(),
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
pub fn day_words(day: NaiveDate, today: NaiveDate) -> String {
    match (day - today).num_days() {
        0 => "Today".to_string(),
        1 => "Tomorrow".to_string(),
        _ => day.format("%a %-d").to_string(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;
    use crate::id::{EventId, NodeId, TaskId};
    use crate::task::{Task, TaskPriority, TaskStatus};
    use chrono::{DateTime, NaiveTime, Utc};
    use uuid::Uuid;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn event(
        title: &str,
        on: NaiveDate,
        at: Option<(u32, u32)>,
        label: Option<&str>,
    ) -> ListedEvent {
        ListedEvent {
            event: Event {
                id: EventId(Uuid::new_v4()),
                owner_id: "me".into(),
                node_id: Some(NodeId(Uuid::from_u128(1))),
                title: title.into(),
                on_day: on,
                at_time: at.and_then(|(h, m)| NaiveTime::from_hms_opt(h, m, 0)),
                label: label.map(str::to_string),
                body: None,
                created_at: DateTime::<Utc>::UNIX_EPOCH,
                updated_at: DateTime::<Utc>::UNIX_EPOCH,
            },
            node_title: None,
            may_edit: true,
            people: Vec::new(),
        }
    }

    fn task(title: &str, due: Option<NaiveDate>, status: TaskStatus) -> ListedTask {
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
                created_at: DateTime::<Utc>::UNIX_EPOCH,
                updated_at: DateTime::<Utc>::UNIX_EPOCH,
            },
            blocked_by: 0,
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
