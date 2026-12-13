//! The Calendar: a view over events, task due dates and birthdays (S11b,
//! #383; ONTOLOGY §11).
//!
//! Nothing here is stored. The page reads three things, each from the
//! route that holds its own rule of sight (the caller's tasks, the events
//! that follow their node, the owner's People), and this module puts what
//! falls on one day in order. There is no route that merges them: three
//! rules of sight restated in one place would be three chances to get one
//! wrong.

use crate::when::Date;

use crate::birthday::BirthdayOn;
use crate::event::{Event, ListedEvent, time_field};
use crate::task::MyDayTask;

/// One thing a day shows.
#[derive(Debug, Clone)]
pub enum DayItem {
    Birthday(BirthdayOn),
    Event(ListedEvent),
    Task(MyDayTask),
}

/// What falls on `day`, in the order a day shows it: birthdays, then
/// events (those with no time first, then by time), then tasks due. Each
/// kind keeps the order its read gave it otherwise.
#[must_use]
pub fn on_day(
    day: Date,
    birthdays: &[BirthdayOn],
    events: &[ListedEvent],
    tasks: &[MyDayTask],
) -> Vec<DayItem> {
    let mut events: Vec<&ListedEvent> = events.iter().filter(|e| e.event.on_day == day).collect();
    // Stable: two events at one time stay as they were read.
    events.sort_by_key(|e| e.event.at_time);
    birthdays
        .iter()
        .filter(|b| b.on_day == day)
        .cloned()
        .map(DayItem::Birthday)
        .chain(events.into_iter().cloned().map(DayItem::Event))
        .chain(
            tasks
                .iter()
                .filter(|t| t.task.due_date == Some(day))
                .cloned()
                .map(DayItem::Task),
        )
        .collect()
}

/// The days the two-month view shows: the first of `month` to the last
/// day of the month after it. `None` for a month that is not one.
#[must_use]
pub fn two_months(year: i32, month: u32) -> Option<(Date, Date)> {
    let first = crate::when::ymd(year, month, 1)?;
    // The first of the month after next, less a day.
    let after = (0..2).try_fold(first, |day, _| {
        let month = u32::from(u8::from(day.month()));
        let (y, m) = if month == 12 {
            (day.year() + 1, 1)
        } else {
            (day.year(), month + 1)
        };
        crate::when::ymd(y, m, 1)
    })?;
    Some((first, after.previous_day()?))
}

/// An event as a day's chip says it: its time, when it has one, then its
/// title.
#[must_use]
pub fn event_words(event: &Event) -> String {
    match event.at_time {
        Some(_) => format!("{} {}", time_field(event.at_time), event.title),
        None => event.title.clone(),
    }
}

/// What a chip calls an event: a milestone is said as one (S12, §10),
/// in words and not by a colour.
#[must_use]
pub fn event_kind(event: &Event) -> &'static str {
    if crate::plan::is_milestone(event.label.as_deref()) {
        "Milestone"
    } else {
        "Event"
    }
}

/// Where an event is changed: its node's page when it is on one, the
/// Events page otherwise.
#[must_use]
pub fn event_opens(event: &Event) -> String {
    match event.node_id {
        Some(node) => format!("/nodes/{node}"),
        None => "/events".to_string(),
    }
}

/// What the day composer makes (owner decision, 2026-11-30: an explicit
/// choice of the three).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compose {
    /// A task of a Project, due that day.
    Task,
    /// An event on that day, on a Project or an Area or on none.
    Event,
    /// A capture led by the date.
    Capture,
}

impl Compose {
    pub const ALL: [Compose; 3] = [Compose::Task, Compose::Event, Compose::Capture];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Event => "event",
            Self::Capture => "capture",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Task => "Task",
            Self::Event => "Event",
            Self::Capture => "Capture",
        }
    }

    /// The choice a picker's value names; a task for anything else.
    #[must_use]
    pub fn parse(value: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|c| c.as_str() == value)
            .unwrap_or(Self::Task)
    }

    /// Why this can't be made yet, if it can't: a task belongs to a
    /// Project (§9.3). An event and a capture need none.
    #[must_use]
    pub fn refusal(self, has_node: bool) -> Option<&'static str> {
        (self == Self::Task && !has_node)
            .then_some("A task needs a Project. Choose one, or make this an event or a capture.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::{EventId, NodeId, PersonId, TaskId};
    use crate::task::{Task, TaskPriority, TaskStatus};
    use crate::when::{TimeOfDay, Timestamp};
    use uuid::Uuid;

    fn day(y: i32, m: u32, d: u32) -> Date {
        crate::when::ymd(y, m, d).unwrap()
    }

    fn event(title: &str, on: Date, at: Option<(u32, u32)>, node: Option<u128>) -> ListedEvent {
        ListedEvent {
            event: Event {
                id: EventId(Uuid::new_v4()),
                owner_id: "me".into(),
                node_id: node.map(|n| NodeId(Uuid::from_u128(n))),
                title: title.into(),
                on_day: on,
                at_time: at.and_then(|(h, m)| TimeOfDay::from_hms(h, m, 0)),
                label: None,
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

    fn task(title: &str, due: Option<Date>) -> MyDayTask {
        MyDayTask {
            task: Task {
                id: TaskId(Uuid::new_v4()),
                node_id: NodeId(Uuid::from_u128(1)),
                owner_id: "me".into(),
                title: title.into(),
                status: TaskStatus::Open,
                priority: TaskPriority::Medium,
                focus_date: None,
                due_date: due,
                sort_order: 0,
                completed_at: None,
                decision_since: None,
                created_at: Timestamp::UNIX_EPOCH,
                updated_at: Timestamp::UNIX_EPOCH,
            },
            node_title: None,
            project_state: None,
            blocked_by: 0,
            mentions: vec![],
            waiting: None,
        }
    }

    fn birthday(name: &str, on: Date) -> BirthdayOn {
        BirthdayOn {
            person_id: PersonId(Uuid::new_v4()),
            display_name: name.into(),
            on_day: on,
            age: None,
        }
    }

    fn said(items: &[DayItem]) -> Vec<String> {
        items
            .iter()
            .map(|i| match i {
                DayItem::Birthday(b) => format!("b:{}", b.display_name),
                DayItem::Event(e) => format!("e:{}", event_words(&e.event)),
                DayItem::Task(t) => format!("t:{}", t.task.title),
            })
            .collect()
    }

    #[test]
    fn a_day_shows_birthdays_then_events_by_time_then_tasks() {
        let d = day(2026, 12, 10);
        let other = day(2026, 12, 11);
        let birthdays = [birthday("Ada", d), birthday("Elsewhere", other)];
        let events = [
            event("Late", d, Some((17, 0)), None),
            event("All day", d, None, None),
            event("Early", d, Some((9, 5)), None),
            event("Another day", other, None, None),
            event("Also all day", d, None, None),
        ];
        let tasks = [
            task("Pay", Some(d)),
            task("No date", None),
            task("Later", Some(other)),
            task("Post", Some(d)),
        ];
        assert_eq!(
            said(&on_day(d, &birthdays, &events, &tasks)),
            [
                "b:Ada",
                "e:All day",
                "e:Also all day",
                "e:09:05 Early",
                "e:17:00 Late",
                "t:Pay",
                "t:Post",
            ]
        );
        assert!(on_day(day(2026, 12, 12), &birthdays, &events, &tasks).is_empty());
    }

    #[test]
    fn the_two_month_view_runs_to_the_last_day_of_the_next_month() {
        assert_eq!(
            two_months(2026, 11),
            Some((day(2026, 11, 1), day(2026, 12, 31)))
        );
        // Across a year end, and into a February with and without a 29th.
        assert_eq!(
            two_months(2026, 12),
            Some((day(2026, 12, 1), day(2027, 1, 31)))
        );
        assert_eq!(
            two_months(2027, 1),
            Some((day(2027, 1, 1), day(2027, 2, 28)))
        );
        assert_eq!(
            two_months(2028, 1),
            Some((day(2028, 1, 1), day(2028, 2, 29)))
        );
        assert_eq!(two_months(2026, 13), None);
        assert_eq!(two_months(2026, 0), None);
        // Well inside the window the reads allow.
        let (from, to) = two_months(2026, 7).unwrap();
        assert!((to - from).whole_days() <= crate::event::MAX_WINDOW_DAYS);
    }

    #[test]
    fn an_event_opens_on_its_node_or_on_the_events_page() {
        let on_node = event("Launch", day(2026, 12, 10), None, Some(7));
        assert_eq!(
            event_opens(&on_node.event),
            format!("/nodes/{}", Uuid::from_u128(7))
        );
        let private = event("Dentist", day(2026, 12, 10), None, None);
        assert_eq!(event_opens(&private.event), "/events");
    }

    #[test]
    fn a_milestone_is_called_one_on_its_chip() {
        let mut launch = event("Launch", day(2026, 12, 10), None, Some(7));
        assert_eq!(event_kind(&launch.event), "Event");
        launch.event.label = Some("Milestone".into());
        assert_eq!(event_kind(&launch.event), "Milestone");
        launch.event.label = Some("appointment".into());
        assert_eq!(event_kind(&launch.event), "Event");
    }

    #[test]
    fn the_composer_makes_a_task_only_with_a_project() {
        assert!(Compose::Task.refusal(false).is_some());
        assert!(Compose::Task.refusal(true).is_none());
        for kind in [Compose::Event, Compose::Capture] {
            assert!(kind.refusal(false).is_none() && kind.refusal(true).is_none());
        }
        for kind in Compose::ALL {
            assert_eq!(Compose::parse(kind.as_str()), kind);
        }
        assert_eq!(Compose::parse("anything else"), Compose::Task);
    }
}
