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
//! - **An empty window is said** ([`nothing_words`], owner decision
//!   2026-12-22): the strip is always there once its reads have answered.
//! - **Tasks due in the window** (#467, the "Tomorrow" proposal; today
//!   included since 2026-12-22): a task still to do, due from today to
//!   the window's end, from My Day's own read of the reader's open tasks.
//!   Not one pinned under Decisions. A task due today that is not in the
//!   focus list is in no zone of My Day above, so the Agenda is where it
//!   is seen on its day.
//! - **Every task in My Day's focus list** (#482, owner decision
//!   2026-12-15): a task marked for My Day ([`MyDayTask::in_my_day`]:
//!   focused today, or carried from an earlier day) is on the Agenda's
//!   Today whatever its due date, so the calendar never hides it. Only
//!   finishing it, or taking it off My Day, does. This repeats the Today
//!   list on purpose (accepted overlap); [`carried_from`] keeps its
//!   carried day visible.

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
    /// The day's tasks ([`listed_task`], placed by [`task_day`]), by
    /// priority, then title.
    pub tasks: Vec<MyDayTask>,
}

/// Whether a task is in My Day's focus list for the Agenda (#482): still
/// to do, its project active ([`MyDayTask::set_aside`]), and focused
/// today or carried ([`MyDayTask::in_my_day`]). Its due date plays no
/// part: completion, or taking it off My Day, is what ends it.
#[must_use]
pub fn in_focus(t: &MyDayTask, today: Date) -> bool {
    !t.task.status.is_terminal() && !t.set_aside() && t.in_my_day(today)
}

/// The day a focus task was carried from (#482): its focus date, when
/// that is before `today` and the task is [`in_focus`]. `None` for a task
/// focused today or not in focus.
#[must_use]
pub fn carried_from(t: &MyDayTask, today: Date) -> Option<Date> {
    t.task
        .focus_date
        .filter(|d| *d < today)
        .filter(|_| in_focus(t, today))
}

/// Whether the Agenda lists a task. Every task [`in_focus`] (#482), and
/// any other task still to do, due inside [`window`], today included,
/// that no zone of My Day above the Agenda shows (Decisions; #467).
///
/// Today was left out until 2026-12-22, on the belief that My Day's own
/// list shows a task due today. It does not: that list is the focus list,
/// and Overdue starts the day after. So a task shown under "Tomorrow"
/// vanished from the page on the day it was due. Never a task whose project is parked or closed (#478,
/// [`MyDayTask::set_aside`]); a waiting one still is.
#[must_use]
pub fn listed_task(t: &MyDayTask, today: Date) -> bool {
    if in_focus(t, today) {
        return true;
    }
    let (_, to) = window(today);
    t.task.due_date.is_some_and(|d| d >= today && d <= to)
        && !t.task.status.is_terminal()
        && !t.set_aside()
        && !t.asks_for_decision()
}

/// The day of the Agenda a [`listed_task`] goes under: Today for a task
/// [`in_focus`] (it was marked for today, whatever its due date), its due
/// day for the rest.
#[must_use]
pub fn task_day(t: &MyDayTask, today: Date) -> Option<Date> {
    if in_focus(t, today) {
        Some(today)
    } else {
        t.task.due_date
    }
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
        let Some(on) = task_day(t, today) else {
            continue;
        };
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

/// What the Agenda says when [`agenda`] lists nothing (owner decision,
/// 2026-12-22): the strip stays, and says how far it looked. Hidden, an
/// empty window read as "the Agenda is broken" the morning after its
/// only tasks came due. The window is at most five days, so a weekday's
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
            "Nothing on the agenda through Friday."
        );
        // Over a weekend the last day is the second working day.
        assert_eq!(
            nothing_words(day(11)),
            "Nothing on the agenda through Tuesday."
        );
        assert!(agenda(&[], &[], day(9)).is_empty());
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
    /// its day; never a finished one or a decision. A focus task is on
    /// Today instead (#482).
    #[test]
    fn the_agenda_lists_tasks_due_in_the_window_that_no_zone_above_shows() {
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
                // Due today and marked for nothing: it is in no zone
                // above (not focused, not overdue), so it is listed here.
                (s("Today"), vec![], vec![s("due today"), s("focused today")]),
                (s("Tomorrow"), vec![], vec![s("waiting saturday")]),
                (
                    s("Mon 14"),
                    vec![s("monday call")],
                    vec![s("b high monday"), s("z monday")]
                ),
            ]
        );
    }

    /// #482: every task in My Day's focus list is on the Agenda's Today,
    /// whatever its due date (today, past, later, beyond the window,
    /// none); a carried one says the day it was carried from. Finishing
    /// it, or taking it off My Day, takes it off.
    #[test]
    fn every_task_in_my_day_is_on_the_agendas_today_whatever_its_due_date() {
        let today = day(11);
        let focus = |title: &str, due: Option<Date>, focused: Date| {
            let mut t = task(title, due, TaskStatus::Open);
            t.task.focus_date = Some(focused);
            t
        };
        let due_today = focus("a due today", Some(today), today);
        let carried = focus("b carried past due", Some(day(9)), day(10));
        let later = focus("c due monday", Some(day(14)), today);
        let beyond = focus("d due next month", Some(day(30)), today);
        let undated = focus("e undated", None, today);
        let mut done = focus("done", Some(today), today);
        done.task.status = TaskStatus::Done;
        let mut parked = focus("parked", Some(today), today);
        parked.project_state = Some(ProjectState::Parked);
        // A waiting task focused earlier is not carried (S5a): it left My Day.
        let mut waited = focus("waited", Some(day(9)), day(10));
        waited.task.status = TaskStatus::Waiting;
        // Taken off My Day, and due outside the window: nothing lists it.
        // (Due inside it, its due date would: the other test's "due today".)
        let removed = task("removed from my day", Some(day(30)), TaskStatus::Open);
        let mut decision = focus("f decision", None, today);
        decision.task.decision_since = Some(day(1));
        let tasks = vec![
            undated.clone(),
            later.clone(),
            beyond.clone(),
            carried.clone(),
            due_today.clone(),
            decision.clone(),
            done.clone(),
            parked.clone(),
            waited.clone(),
            removed.clone(),
        ];
        let days = agenda(&[], &tasks, today);
        assert_eq!(days.len(), 1, "{days:?}");
        assert_eq!(days[0].day, today);
        assert_eq!(days[0].words, "Today");
        let titles: Vec<&str> = days[0]
            .tasks
            .iter()
            .map(|t| t.task.title.as_str())
            .collect();
        assert_eq!(
            titles,
            [
                "a due today",
                "b carried past due",
                "c due monday",
                "d due next month",
                "e undated",
                "f decision"
            ]
        );
        assert_eq!(carried_from(&carried, today), Some(day(10)));
        for t in [&due_today, &later, &undated] {
            assert_eq!(carried_from(t, today), None, "{}", t.task.title);
        }
        for t in [&done, &parked, &waited, &removed] {
            assert!(!in_focus(t, today), "{}", t.task.title);
            assert_eq!(carried_from(t, today), None, "{}", t.task.title);
            assert!(!listed_task(t, today), "{}", t.task.title);
        }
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
