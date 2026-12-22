//! The Agenda on My Day: what to do next, across every Project (owner
//! decisions of 2026-12-22, which made it the page's main list and took
//! the separate Today/Focus zone and Overdue section away).
//!
//! In order:
//! 1. **Overdue**: tasks past their due date that ask for attention
//!    ([`MyDayTask::in_overdue_zone`]) and are not in the focus list.
//! 2. **Today**: today's events; every task in My Day's focus list,
//!    whatever its due date (#482; a carried one too, and one finished
//!    today stays, ticked); and tasks due today.
//! 3. **Each later day** to the third working day after today
//!    ([`window`]): its events and the tasks due on it. A weekend day
//!    inside the window still shows what it holds.
//!
//! - A task pinned under Decisions (#467) is there alone.
//! - A task of a parked or closed Project is not listed (#478), unless
//!   its person put it in today's focus list themself.
//! - A task is listed once. What the Agenda does not hold is the Backlog's
//!   ([`Agenda::holds`]): one rule decides both, so no task is in neither.
//! - An empty Agenda is said in words ([`nothing_words`]).
//! - The days are the reader's own (`local_today` in the page). Events
//!   come from the calendar's read, which holds its own rule of sight.

use std::collections::HashSet;

use time::Weekday;

use crate::event::ListedEvent;
use crate::id::TaskId;
use crate::node::NodeType;
use crate::ontology::{Capability, allows};
use crate::plan::day_words;
use crate::task::{MyDayTask, TaskPriority};
use crate::when::Date;

/// How many working days after today the Agenda looks ahead.
pub const AHEAD_WORKING_DAYS: usize = 3;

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
    /// The day's tasks. Today: the focus list first (still to do before
    /// finished), then those due today. By priority, then title.
    pub tasks: Vec<MyDayTask>,
}

/// The whole Agenda ([`agenda`]).
#[derive(Debug, Clone, Default)]
pub struct Agenda {
    /// Past due and asking for attention, the longest overdue first.
    pub overdue: Vec<MyDayTask>,
    /// Today and the days ahead that hold something, in order.
    pub days: Vec<AgendaDay>,
}

impl Agenda {
    /// Nothing overdue and nothing in the window.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.overdue.is_empty() && self.days.is_empty()
    }

    /// Every task listed, in the order shown (the keyboard's order).
    pub fn tasks(&self) -> impl Iterator<Item = &MyDayTask> {
        self.overdue
            .iter()
            .chain(self.days.iter().flat_map(|d| d.tasks.iter()))
    }

    /// Whether the Agenda lists the task. The Backlog is every other task
    /// still to do that Decisions does not pin.
    #[must_use]
    pub fn holds(&self, id: TaskId) -> bool {
        self.tasks().any(|t| t.task.id == id)
    }
}

fn rank(t: &MyDayTask) -> u8 {
    match t.task.priority {
        TaskPriority::High => 0,
        TaskPriority::Medium => 1,
        TaskPriority::Low => 2,
    }
}

/// Whether a task of My Day's own feed is in the focus list: marked for
/// today, or carried from an earlier day ([`MyDayTask::in_my_day`]), and
/// not pinned under Decisions. Its due date plays no part, and a task
/// finished today stays (the feed still holds it): only taking it off My
/// Day removes it.
#[must_use]
pub fn in_focus(t: &MyDayTask, today: Date) -> bool {
    t.in_my_day(today) && !t.asks_for_decision()
}

/// The Agenda: `events` from the calendar's read over [`window`], `focus`
/// from My Day's feed (it holds tasks finished today too), `open` the
/// reader's tasks still to do.
#[must_use]
pub fn agenda(
    events: &[ListedEvent],
    focus: &[MyDayTask],
    open: &[MyDayTask],
    today: Date,
) -> Agenda {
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
    fn day_of(days: &mut Vec<AgendaDay>, on: Date, today: Date) -> &mut AgendaDay {
        let at = match days.iter().position(|d| d.day == on) {
            Some(at) => at,
            None => {
                days.push(AgendaDay {
                    day: on,
                    words: day_words(on, today),
                    events: Vec::new(),
                    tasks: Vec::new(),
                });
                days.len() - 1
            }
        };
        &mut days[at]
    }
    for e in listed {
        day_of(&mut days, e.event.on_day, today)
            .events
            .push(e.clone());
    }

    // The focus list, on Today: still to do before finished.
    let mut seen: HashSet<TaskId> = HashSet::new();
    let mut focused: Vec<&MyDayTask> = focus
        .iter()
        .filter(|t| in_focus(t, today) && seen.insert(t.task.id))
        .collect();
    focused.sort_by(|a, b| {
        let key = |t: &MyDayTask| (t.task.status.is_terminal(), rank(t));
        key(a)
            .cmp(&key(b))
            .then_with(|| a.task.title.cmp(&b.task.title))
    });
    for t in focused {
        day_of(&mut days, today, today).tasks.push(t.clone());
    }

    // The rest of what is still to do: overdue, or due in the window.
    let mut rest: Vec<&MyDayTask> = open
        .iter()
        .filter(|t| {
            !t.task.status.is_terminal()
                && !t.set_aside()
                && !t.asks_for_decision()
                && !seen.contains(&t.task.id)
        })
        .collect();
    rest.sort_by(|a, b| {
        (a.task.due_date, rank(a))
            .cmp(&(b.task.due_date, rank(b)))
            .then_with(|| a.task.title.cmp(&b.task.title))
    });
    let mut overdue = Vec::new();
    for t in rest {
        if !seen.insert(t.task.id) {
            continue;
        }
        if t.in_overdue_zone(today) {
            overdue.push(t.clone());
        } else if let Some(due) = t.task.due_date.filter(|d| *d >= today && *d <= to) {
            day_of(&mut days, due, today).tasks.push(t.clone());
        }
    }
    days.sort_by_key(|d| d.day);
    Agenda { overdue, days }
}

/// What the Agenda says when [`agenda`] lists nothing (owner decision,
/// 2026-12-22): it stays, and says how far it looked. The window is at most five days, so a weekday's
/// name says which day.
#[must_use]
pub fn nothing_words(today: Date) -> String {
    use crate::when::Strf;
    let (_, to) = window(today);
    format!("Nothing on the agenda through {}.", to.strf("%A"))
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
    fn an_empty_agenda_says_how_far_it_looked() {
        assert_eq!(
            nothing_words(day(9)),
            "Nothing on the agenda through Monday."
        );
        // Over a weekend the last day is the third working day.
        assert_eq!(
            nothing_words(day(11)),
            "Nothing on the agenda through Wednesday."
        );
        assert!(agenda(&[], &[], &[], day(9)).is_empty());
    }

    #[test]
    fn the_window_is_today_and_three_working_days() {
        assert_eq!(day(9).weekday(), Weekday::Wednesday);
        assert_eq!(window(day(9)), (day(9), day(14)), "Wed to Mon");
        assert_eq!(window(day(10)), (day(10), day(15)), "Thu to Tue");
        assert_eq!(window(day(11)), (day(11), day(16)), "Fri to Wed");
        assert_eq!(window(day(12)), (day(12), day(16)), "Sat to Wed");
        assert_eq!(window(day(13)), (day(13), day(16)), "Sun to Wed");
        assert_eq!(window(day(7)), (day(7), day(10)), "Mon to Thu");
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
            event("thursday", day(17), None, None),
            event("monday early", day(14), Some((8, 0)), None),
        ];
        let said: Vec<(String, Vec<String>)> = agenda(&events, &[], &[], today)
            .days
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
        assert!(agenda(&[], &[], &[], today).is_empty());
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

    fn titles(tasks: &[MyDayTask]) -> Vec<&str> {
        tasks.iter().map(|t| t.task.title.as_str()).collect()
    }

    fn focus(title: &str, due: Option<Date>, focused: Date) -> MyDayTask {
        let mut t = task(title, due, TaskStatus::Open);
        t.task.focus_date = Some(focused);
        t
    }

    /// The order of the whole list: overdue, today (the focus list, then
    /// what is due), then each later day of the window.
    #[test]
    fn the_agenda_is_overdue_then_today_then_the_days_ahead() {
        let today = day(11); // Friday: the window runs to Wednesday 16.
        let mut high = task("b high monday", Some(day(14)), TaskStatus::Open);
        high.task.priority = TaskPriority::High;
        let mut decision = task("a decision", Some(day(14)), TaskStatus::Open);
        decision.task.decision_since = Some(day(1));
        let focused = focus("focused, due monday", Some(day(14)), today);
        let carried = focus("carried, past due", Some(day(9)), day(10));
        let open = vec![
            task("due today", Some(today), TaskStatus::Open),
            task("z monday", Some(day(14)), TaskStatus::Open),
            high,
            task("waiting saturday", Some(day(12)), TaskStatus::Waiting),
            task("wednesday", Some(day(16)), TaskStatus::Open),
            task("thursday", Some(day(17)), TaskStatus::Open),
            task("undated", None, TaskStatus::Open),
            task("late since tuesday", Some(day(8)), TaskStatus::Open),
            task("late since thursday", Some(day(10)), TaskStatus::Open),
            // Past due and waiting: it asks for nothing now.
            task("late and waiting", Some(day(8)), TaskStatus::Waiting),
            decision,
            // The open read holds the focus list's tasks too: listed once.
            focused.clone(),
            carried.clone(),
        ];
        let events = vec![event("monday call", day(14), Some((9, 0)), None)];
        let all = agenda(&events, &[focused, carried], &open, today);
        assert_eq!(
            titles(&all.overdue),
            ["late since tuesday", "late since thursday"]
        );
        let said: Vec<(&str, Vec<&str>, Vec<&str>)> = all
            .days
            .iter()
            .map(|d| {
                (
                    d.words.as_str(),
                    d.events.iter().map(|e| e.event.title.as_str()).collect(),
                    titles(&d.tasks),
                )
            })
            .collect();
        assert_eq!(
            said,
            [
                (
                    "Today",
                    vec![],
                    vec!["carried, past due", "focused, due monday", "due today"]
                ),
                ("Tomorrow", vec![], vec!["waiting saturday"]),
                (
                    "Mon 14",
                    vec!["monday call"],
                    vec!["b high monday", "z monday"]
                ),
                ("Wed 16", vec![], vec!["wednesday"]),
            ]
        );
        // Each task once, and the Backlog is exactly what is left.
        let listed: Vec<&str> = all.tasks().map(|t| t.task.title.as_str()).collect();
        let mut once = listed.clone();
        once.sort_unstable();
        once.dedup();
        assert_eq!(once.len(), listed.len(), "{listed:?}");
        let backlog: Vec<&str> = open
            .iter()
            .filter(|t| !all.holds(t.task.id) && !t.asks_for_decision())
            .map(|t| t.task.title.as_str())
            .collect();
        assert_eq!(backlog, ["thursday", "undated", "late and waiting"]);
    }

    /// #478: a parked or closed project's tasks are not on the Agenda; a
    /// waiting task of an active project still is on its due day.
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
                for due in [day(14), day(9)] {
                    let mut t = task("t", Some(due), status.clone());
                    t.project_state = state;
                    let all = agenda(&[], &[], std::slice::from_ref(&t), today);
                    // A waiting task past due asks for nothing (S5a).
                    let expected = listed && !(due < today && status == TaskStatus::Waiting);
                    assert_eq!(all.holds(t.task.id), expected, "{state:?} {status:?} {due}");
                }
            }
        }
    }

    /// #482: every task in My Day's focus list is on Today, whatever its
    /// due date; one finished today stays, after those still to do. A
    /// task pinned under Decisions is not, and one not in the feed's
    /// focus list is placed by its due date alone.
    #[test]
    fn the_focus_list_is_on_today_whatever_the_due_dates() {
        let today = day(11);
        let mut done = focus("done today", Some(today), today);
        done.task.status = TaskStatus::Done;
        // Its person put it in today's list themself: it stays, parked or not.
        let mut parked = focus("parked, marked today", None, today);
        parked.project_state = Some(ProjectState::Parked);
        // Carried from an earlier day only while it asks for attention.
        let mut parked_earlier = focus("parked, marked earlier", None, day(10));
        parked_earlier.project_state = Some(ProjectState::Parked);
        let mut waited = focus("waited", Some(day(9)), day(10));
        waited.task.status = TaskStatus::Waiting;
        let mut decision = focus("decision", None, today);
        decision.task.decision_since = Some(day(1));
        let feed = vec![
            focus("e undated", None, today),
            focus("c due monday", Some(day(14)), today),
            focus("d due next month", Some(day(30)), today),
            focus("b carried past due", Some(day(9)), day(10)),
            focus("a due today", Some(today), today),
            done,
            parked,
            parked_earlier,
            waited,
            decision,
        ];
        let all = agenda(&[], &feed, &[], today);
        assert!(all.overdue.is_empty(), "{:?}", all.overdue);
        assert_eq!(all.days.len(), 1, "{:?}", all.days);
        assert_eq!(all.days[0].words, "Today");
        assert_eq!(
            titles(&all.days[0].tasks),
            [
                "a due today",
                "b carried past due",
                "c due monday",
                "d due next month",
                "e undated",
                "parked, marked today",
                "done today",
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
