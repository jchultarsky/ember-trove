//! The Agenda on My Day (readiness, slice 4; #453): the reader's events
//! for today and the next two working days, each one click from its
//! Project's prep sheet (#449).
//!
//! - **Every event**, not only calls (owner decision, 2026-12-09): a
//!   label rule would be one more thing to keep up. A call is an event
//!   Muse adds with `events:write`, labelled `call`; the label is shown.
//! - **Working days**: today plus the next two weekdays, so on a Friday
//!   Monday is in view. A weekend event inside the window still shows.
//! - The days are the reader's own (`local_today` in the page), as on
//!   the Calendar. The events come from the calendar's read, which holds
//!   its own rule of sight.
//! - **Tasks due on the later days** (#467, the "Tomorrow" proposal): a
//!   task still to do, due after today inside the window, from My Day's
//!   own read of the reader's open tasks. Not one My Day already shows
//!   above (today's list, Decisions), and not today's: those are My Day's
//!   own zones.

use time::Weekday;

use crate::event::ListedEvent;
use crate::node::NodeType;
use crate::ontology::{Capability, allows};
use crate::plan::day_words;
use crate::task::MyDayTask;
use crate::when::Date;

/// How many working days after today the Agenda looks ahead.
pub const AHEAD_WORKING_DAYS: usize = 2;

fn is_weekend(day: Date) -> bool {
    matches!(day.weekday(), Weekday::Saturday | Weekday::Sunday)
}

/// The days the Agenda reads, both included: from `today` to the
/// [`AHEAD_WORKING_DAYS`]th working day after it.
#[must_use]
pub fn window(today: Date) -> (Date, Date) {
    let mut last = today;
    let mut counted = 0;
    while counted < AHEAD_WORKING_DAYS {
        let Some(next) = last.next_day() else { break };
        last = next;
        if !is_weekend(last) {
            counted += 1;
        }
    }
    (today, last)
}

/// One day of the Agenda.
#[derive(Debug, Clone)]
pub struct AgendaDay {
    pub day: Date,
    /// "Today", "Tomorrow", or "Mon 14".
    pub words: String,
    /// Events with no time first, then by time, then by title.
    pub events: Vec<ListedEvent>,
    /// Tasks due that day ([`listed_task`]), by priority, then title.
    pub tasks: Vec<MyDayTask>,
}

/// Whether the Agenda lists a task, on its due day: still to do, due on a
/// day after `today` inside [`window`], and in none of My Day's zones
/// above the Agenda's reader (today's list, Decisions), so nothing is said
/// twice on one screen. Never a task whose project is parked or closed
/// (#478, [`MyDayTask::set_aside`]); a waiting one still is.
#[must_use]
pub fn listed_task(t: &MyDayTask, today: Date) -> bool {
    let (_, to) = window(today);
    t.task.due_date.is_some_and(|d| d > today && d <= to)
        && !t.task.status.is_terminal()
        && !t.set_aside()
        && !t.in_my_day(today)
        && !t.asks_for_decision()
}

/// The reader's events in the window and the tasks [`listed_task`] lets
/// through, by day. Days with nothing are left out, so an empty Agenda is
/// an empty list.
#[must_use]
pub fn agenda(events: &[ListedEvent], tasks: &[MyDayTask], today: Date) -> Vec<AgendaDay> {
    let (from, to) = window(today);
    let mut listed: Vec<&ListedEvent> = events
        .iter()
        .filter(|e| e.event.on_day >= from && e.event.on_day <= to)
        .collect();
    listed.sort_by(|a, b| {
        let key = |e: &ListedEvent| (e.event.on_day, e.event.at_time.is_some(), e.event.at_time);
        key(a)
            .cmp(&key(b))
            .then_with(|| a.event.title.cmp(&b.event.title))
    });
    let mut days: Vec<AgendaDay> = Vec::new();
    for e in listed {
        match days.last_mut() {
            Some(d) if d.day == e.event.on_day => d.events.push(e.clone()),
            _ => days.push(AgendaDay {
                day: e.event.on_day,
                words: day_words(e.event.on_day, today),
                events: vec![e.clone()],
                tasks: Vec::new(),
            }),
        }
    }
    let mut due: Vec<&MyDayTask> = tasks.iter().filter(|t| listed_task(t, today)).collect();
    due.sort_by(|a, b| {
        let rank = |t: &MyDayTask| match t.task.priority {
            crate::task::TaskPriority::High => 0,
            crate::task::TaskPriority::Medium => 1,
            crate::task::TaskPriority::Low => 2,
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.task.title.cmp(&b.task.title))
    });
    for t in due {
        let Some(on) = t.task.due_date else { continue };
        match days.iter_mut().find(|d| d.day == on) {
            Some(d) => d.tasks.push(t.clone()),
            None => days.push(AgendaDay {
                day: on,
                words: day_words(on, today),
                events: Vec::new(),
                tasks: vec![t.clone()],
            }),
        }
    }
    days.sort_by_key(|d| d.day);
    days
}

/// Whether a row offers its node's prep sheet: the node is one that has
/// one (a Project, the prep page's own rule).
#[must_use]
pub fn offers_prep(event: &ListedEvent) -> bool {
    event
        .node_kind
        .as_ref()
        .is_some_and(|kind: &NodeType| allows(kind, Capability::Plan))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;
    use crate::id::{EventId, NodeId, TaskId};
    use crate::project_state::ProjectState;
    use crate::task::{Task, TaskPriority, TaskStatus};
    use crate::when::{TimeOfDay, Timestamp, ymd};
    use uuid::Uuid;

    /// 2026-12-11 is a Friday.
    fn day(d: u32) -> Date {
        ymd(2026, 12, d).unwrap()
    }

    fn event(title: &str, on: Date, at: Option<(u32, u32)>, kind: Option<NodeType>) -> ListedEvent {
        ListedEvent {
            event: Event {
                id: EventId(Uuid::new_v4()),
                owner_id: "me".into(),
                node_id: kind.as_ref().map(|_| NodeId(Uuid::from_u128(1))),
                title: title.into(),
                on_day: on,
                at_time: at.and_then(|(h, m)| TimeOfDay::from_hms(h, m, 0)),
                label: Some("call".into()),
                body: None,
                created_at: Timestamp::UNIX_EPOCH,
                updated_at: Timestamp::UNIX_EPOCH,
            },
            node_title: None,
            node_kind: kind,
            may_edit: true,
            people: Vec::new(),
            debriefed: false,
            no_debrief_needed: false,
        }
    }

    #[test]
    fn the_window_is_today_and_two_working_days() {
        assert_eq!(day(9).weekday(), Weekday::Wednesday);
        assert_eq!(window(day(9)), (day(9), day(11)), "Wed to Fri");
        assert_eq!(window(day(10)), (day(10), day(14)), "Thu to Mon");
        assert_eq!(window(day(11)), (day(11), day(15)), "Fri to Tue");
        assert_eq!(window(day(12)), (day(12), day(15)), "Sat to Tue");
        assert_eq!(window(day(13)), (day(13), day(15)), "Sun to Tue");
    }

    #[test]
    fn the_agenda_is_by_day_untimed_first_then_by_time() {
        let today = day(11);
        let events = vec![
            event("yesterday", day(10), None, None),
            event("monday late", day(14), Some((16, 0)), None),
            event(
                "friday 14:00",
                today,
                Some((14, 0)),
                Some(NodeType::Project),
            ),
            event("saturday", day(12), None, None),
            event("friday all day", today, None, None),
            event("friday 09:30", today, Some((9, 30)), None),
            event("wednesday", day(16), None, None),
            event("monday early", day(14), Some((8, 0)), None),
        ];
        let said: Vec<(String, Vec<String>)> = agenda(&events, &[], today)
            .into_iter()
            .map(|d| {
                (
                    d.words,
                    d.events.into_iter().map(|e| e.event.title).collect(),
                )
            })
            .collect();
        let s = |x: &str| x.to_string();
        assert_eq!(
            said,
            [
                (
                    s("Today"),
                    vec![s("friday all day"), s("friday 09:30"), s("friday 14:00")]
                ),
                (s("Tomorrow"), vec![s("saturday")]),
                (s("Mon 14"), vec![s("monday early"), s("monday late")]),
            ]
        );
        assert!(agenda(&[], &[], today).is_empty());
    }

    fn task(title: &str, due: Option<Date>, status: TaskStatus) -> MyDayTask {
        MyDayTask {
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
                created_at: Timestamp::UNIX_EPOCH,
                updated_at: Timestamp::UNIX_EPOCH,
                completed_at: None,
                decision_since: None,
            },
            node_title: Some("P".into()),
            project_state: Some(ProjectState::Active),
            blocked_by: 0,
            mentions: Vec::new(),
            waiting: None,
        }
    }

    /// #478: a parked or closed project's tasks are not on the Agenda; a
    /// waiting task of an active project still is.
    #[test]
    fn the_agenda_leaves_out_the_tasks_of_a_project_that_is_not_active() {
        let today = day(11);
        for (state, listed) in [
            (Some(ProjectState::Active), true),
            (None, true),
            (Some(ProjectState::Parked), false),
            (Some(ProjectState::Complete), false),
            (Some(ProjectState::Cancelled), false),
        ] {
            for status in [TaskStatus::Open, TaskStatus::Waiting] {
                let words = format!("{state:?} {status:?}");
                let mut t = task("monday", Some(day(14)), status);
                t.project_state = state;
                assert_eq!(listed_task(&t, today), listed, "{words}");
            }
        }
    }

    /// #467: tasks due on the window's later days, by priority, each on
    /// its day; never today's, a finished one, or one My Day shows above.
    #[test]
    fn the_agenda_lists_tasks_due_after_today_that_no_zone_above_shows() {
        let today = day(11); // Friday: the window runs to Tuesday 15.
        let mut high = task("b high monday", Some(day(14)), TaskStatus::Open);
        high.task.priority = TaskPriority::High;
        let mut focused = task("focused today", Some(day(14)), TaskStatus::Open);
        focused.task.focus_date = Some(today);
        let mut decision = task("a decision", Some(day(14)), TaskStatus::Open);
        decision.task.decision_since = Some(day(1));
        let tasks = vec![
            task("due today", Some(today), TaskStatus::Open),
            task("z monday", Some(day(14)), TaskStatus::Open),
            high,
            task("waiting saturday", Some(day(12)), TaskStatus::Waiting),
            task("done monday", Some(day(14)), TaskStatus::Done),
            task("cancelled monday", Some(day(14)), TaskStatus::Cancelled),
            task("wednesday", Some(day(16)), TaskStatus::Open),
            task("undated", None, TaskStatus::Open),
            focused,
            decision,
        ];
        let events = vec![event("monday call", day(14), Some((9, 0)), None)];
        let said: Vec<(String, Vec<String>, Vec<String>)> = agenda(&events, &tasks, today)
            .into_iter()
            .map(|d| {
                (
                    d.words,
                    d.events.into_iter().map(|e| e.event.title).collect(),
                    d.tasks.into_iter().map(|t| t.task.title).collect(),
                )
            })
            .collect();
        let s = |x: &str| x.to_string();
        assert_eq!(
            said,
            [
                (s("Tomorrow"), vec![], vec![s("waiting saturday")]),
                (
                    s("Mon 14"),
                    vec![s("monday call")],
                    vec![s("b high monday"), s("z monday")]
                ),
            ]
        );
    }

    #[test]
    fn only_a_project_offers_its_prep_sheet() {
        assert!(offers_prep(&event(
            "p",
            day(11),
            None,
            Some(NodeType::Project)
        )));
        assert!(!offers_prep(&event(
            "a",
            day(11),
            None,
            Some(NodeType::Area)
        )));
        assert!(!offers_prep(&event("private", day(11), None, None)));
    }
}
