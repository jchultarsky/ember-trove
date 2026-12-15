//! The weekly review (#460; owner decisions of 2026-12-09 in the issue).
//!
//! One page, read once a week, over reads the app already makes: the
//! reader's own open tasks (`/tasks/all`, with who each Waiting task
//! waits on), their events in the week ahead, and the quiet review. The
//! page merges them with these rules; no server route answers the whole
//! page, so each read keeps its own rule of sight.
//!
//! Every day here is the reader's own (`today` from the browser).

use crate::event::ListedEvent;
use crate::plan::is_milestone;
use crate::task::MyDayTask;
use crate::task_waiting::{WaitingParty, days_waiting};
use crate::when::{Date, Duration};

/// From how many days a Waiting task is listed by name (D2). Younger
/// ones are one line with a count.
pub const WAIT_AFTER_DAYS: i64 = 7;

/// How many days "the week ahead" holds: tomorrow and the six after.
pub const WEEK_AHEAD_DAYS: i64 = 7;

/// The day of the week the bell asks for the review when the reader has
/// chosen none (D6).
pub const DEFAULT_WEEKDAY: crate::when::Weekday = crate::when::Weekday::Friday;

/// The reader's review day, as stored and sent: 1 is Monday, 7 Sunday.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema,
)]
pub struct ReviewSettings {
    pub weekday: u8,
}

impl Default for ReviewSettings {
    fn default() -> Self {
        Self {
            weekday: DEFAULT_WEEKDAY.number_from_monday(),
        }
    }
}

impl ReviewSettings {
    /// The weekday, or `None` for a number that is no day.
    #[must_use]
    pub fn weekday(self) -> Option<crate::when::Weekday> {
        use crate::when::Weekday::{
            Friday, Monday, Saturday, Sunday, Thursday, Tuesday, Wednesday,
        };
        [
            Monday, Tuesday, Wednesday, Thursday, Friday, Saturday, Sunday,
        ]
        .get(usize::from(self.weekday).checked_sub(1)?)
        .copied()
    }
}

/// The day of `weekday` in `today`'s week (weeks start on Monday), once
/// it has come: the bell asks from that day to the end of the week, and
/// the item's key holds it, so "Reviewed" lasts for that week alone.
#[must_use]
pub fn review_day(today: Date, weekday: crate::when::Weekday) -> Option<Date> {
    let back = i64::from(today.weekday().number_days_from_monday())
        - i64::from(weekday.number_days_from_monday());
    (back >= 0).then(|| today - Duration::days(back))
}

/// How far back the review looks for calls not debriefed (D7).
pub const CALLS_BACK_DAYS: i64 = 14;

/// The days of the calls read: the last [`CALLS_BACK_DAYS`] and today.
#[must_use]
pub fn calls_window(today: Date) -> (Date, Date) {
    (today - Duration::days(CALLS_BACK_DAYS), today)
}

/// Section 2: the calls that ask for a debrief (D3a, D4, D7), oldest
/// first. A call is one the page would offer a debrief for
/// (`debrief::offered` with the reader's own clock, and `may_edit`), in
/// [`calls_window`], not a milestone, with no live debrief note and not
/// marked "No debrief needed" by this reader.
#[must_use]
pub fn calls_to_debrief(
    events: &[ListedEvent],
    today: Date,
    now: Option<crate::when::TimeOfDay>,
) -> Vec<ListedEvent> {
    let (from, _) = calls_window(today);
    let mut out: Vec<ListedEvent> = events
        .iter()
        .filter(|e| {
            e.may_edit
                && e.event.on_day >= from
                && !is_milestone(e.event.label.as_deref())
                && !e.debriefed
                && !e.no_debrief_needed
                && crate::debrief::offered(e, today, now)
        })
        .cloned()
        .collect();
    out.sort_by_key(|e| (e.event.on_day, e.event.at_time, e.event.id));
    out
}

/// One party, and what they owe that has waited long enough to chase.
#[derive(Debug, Clone)]
pub struct PartyOwes {
    /// The party as the reader is told it (a name, or "someone").
    pub party: WaitingParty,
    /// Oldest first.
    pub tasks: Vec<MyDayTask>,
}

impl PartyOwes {
    /// The longest any of its tasks has waited.
    #[must_use]
    pub fn longest(&self, today: Date) -> i64 {
        self.tasks
            .iter()
            .filter_map(|t| t.waiting.as_ref())
            .map(|w| days_waiting(w.since, today))
            .max()
            .unwrap_or(0)
    }
}

/// Section 1: what others owe us.
#[derive(Debug, Clone, Default)]
pub struct TheyOwe {
    /// Parties with a task waiting [`WAIT_AFTER_DAYS`] or more, the
    /// longest waiting first.
    pub parties: Vec<PartyOwes>,
    /// Waiting on a party, but for less than [`WAIT_AFTER_DAYS`].
    pub younger: usize,
    /// Waiting with nobody named, or with no day.
    pub unnamed: usize,
}

/// The key two rows share when they wait on one party. A party the
/// reader is not told of ("someone") is one group.
fn party_key(p: &WaitingParty) -> String {
    match p {
        WaitingParty::Person { id: Some(id), .. } => format!("person:{id}"),
        WaitingParty::Company { id: Some(id), .. } => format!("company:{id}"),
        WaitingParty::Person { id: None, name } => format!("person-name:{name}"),
        WaitingParty::Company { id: None, name } => format!("company-name:{name}"),
        WaitingParty::Someone => "someone".to_string(),
    }
}

/// Section 1 from the reader's open tasks. One whose project is parked or
/// closed (`MyDayTask::set_aside`) is left out and not counted: parking a
/// project means nobody is chased for it (owner decision, 2026-12-15,
/// #485).
#[must_use]
pub fn they_owe(tasks: &[MyDayTask], today: Date) -> TheyOwe {
    let mut out = TheyOwe::default();
    let mut groups: Vec<(String, PartyOwes)> = Vec::new();
    for t in tasks
        .iter()
        .filter(|t| t.task.status == crate::task::TaskStatus::Waiting && !t.set_aside())
    {
        let Some((party, since)) = t
            .waiting
            .as_ref()
            .and_then(|w| w.on.as_ref().map(|p| (p, w.since)))
        else {
            out.unnamed += 1;
            continue;
        };
        if days_waiting(since, today) < WAIT_AFTER_DAYS {
            out.younger += 1;
            continue;
        }
        let key = party_key(party);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, g)) => g.tasks.push(t.clone()),
            None => groups.push((
                key,
                PartyOwes {
                    party: party.clone(),
                    tasks: vec![t.clone()],
                },
            )),
        }
    }
    let mut parties: Vec<PartyOwes> = groups.into_iter().map(|(_, g)| g).collect();
    for g in &mut parties {
        g.tasks.sort_by_key(|t| t.waiting.as_ref().map(|w| w.since));
    }
    parties.sort_by(|a, b| {
        b.longest(today)
            .cmp(&a.longest(today))
            .then_with(|| a.party.name().cmp(&b.party.name()))
    });
    out.parties = parties;
    out
}

/// Section 3: what we owe that is overdue, by My Day's Overdue rule
/// (`MyDayTask::in_overdue_zone`), oldest due date first.
#[must_use]
pub fn we_owe_overdue(tasks: &[MyDayTask], today: Date) -> Vec<MyDayTask> {
    let mut out: Vec<MyDayTask> = tasks
        .iter()
        .filter(|t| t.in_overdue_zone(today))
        .cloned()
        .collect();
    out.sort_by_key(|t| t.task.due_date);
    out
}

/// The days of the week ahead, first and last, for the events read.
#[must_use]
pub fn week_ahead(today: Date) -> (Date, Date) {
    (
        today + Duration::days(1),
        today + Duration::days(WEEK_AHEAD_DAYS),
    )
}

/// One thing a day of the week ahead holds.
#[derive(Debug, Clone)]
pub enum AheadItem {
    Milestone(ListedEvent),
    Event(ListedEvent),
    /// A task still to do, due that day.
    Task(MyDayTask),
}

/// A day of the week ahead that has something on it.
#[derive(Debug, Clone)]
pub struct AheadDay {
    pub day: Date,
    /// Milestones, then the other events (no time first, then by time),
    /// then the tasks due: the Plan's order (S12).
    pub items: Vec<AheadItem>,
}

/// The index of `day` in `days`, added when it is not there yet.
fn day_index(days: &mut Vec<AheadDay>, day: Date) -> usize {
    if let Some(i) = days.iter().position(|d| d.day == day) {
        return i;
    }
    days.push(AheadDay {
        day,
        items: Vec::new(),
    });
    days.len() - 1
}

/// Section 4 from the events of the window and the reader's open tasks.
/// Anything outside [`week_ahead`] is left out, whatever the reads held.
/// So is a task whose project is parked or closed (#485); an event or a
/// milestone there stays, because it still takes place.
#[must_use]
pub fn ahead(events: &[ListedEvent], tasks: &[MyDayTask], today: Date) -> Vec<AheadDay> {
    let (from, to) = week_ahead(today);
    let within = |d: Date| d >= from && d <= to;
    let mut days: Vec<AheadDay> = Vec::new();

    let mut evs: Vec<&ListedEvent> = events.iter().filter(|e| within(e.event.on_day)).collect();
    evs.sort_by_key(|e| {
        (
            !is_milestone(e.event.label.as_deref()),
            e.event.at_time,
            e.event.title.clone(),
        )
    });
    for e in evs {
        let i = day_index(&mut days, e.event.on_day);
        let item = if is_milestone(e.event.label.as_deref()) {
            AheadItem::Milestone(e.clone())
        } else {
            AheadItem::Event(e.clone())
        };
        days[i].items.push(item);
    }
    for t in tasks {
        if let Some(due) = t.task.due_date.filter(|d| within(*d))
            && !t.task.status.is_terminal()
            && !t.set_aside()
        {
            let i = day_index(&mut days, due);
            days[i].items.push(AheadItem::Task(t.clone()));
        }
    }
    days.sort_by_key(|d| d.day);
    days
}

/// The Projects of the week ahead that have a prep sheet, once each, in
/// the order their first event comes: "Prep" links for the section.
#[must_use]
pub fn preps(days: &[AheadDay]) -> Vec<(crate::id::NodeId, String)> {
    let mut out: Vec<(crate::id::NodeId, String)> = Vec::new();
    for d in days {
        for item in &d.items {
            let (AheadItem::Milestone(e) | AheadItem::Event(e)) = item else {
                continue;
            };
            if !crate::agenda::offers_prep(e) {
                continue;
            }
            if let (Some(id), Some(title)) = (e.event.node_id, e.node_title.clone())
                && !out.iter().any(|(n, _)| *n == id)
            {
                out.push((id, title));
            }
        }
    }
    out
}

/// How long "Keep undated" takes a task out of the sweep (#467; owner
/// decision 2026-12-13: four weeks).
pub const KEEP_UNDATED_DAYS: i64 = 28;

/// "Keep undated": one reader's mark on a task, so the sweep stops asking
/// about it for [`KEEP_UNDATED_DAYS`]. Screen state (`review_task_kept`,
/// migration 082): the reader's own, never backed up.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
pub struct KeptTask {
    pub task_id: crate::id::TaskId,
    pub kept_at: crate::when::Timestamp,
}

/// The last section: the reader's tasks that have no date and no next
/// step (#467). An Open task on a Project that asks for attention
/// (`Task::asks_for_attention`), with no due date, not in today's My Day,
/// not asking for a decision, and not kept within [`KEEP_UNDATED_DAYS`]
/// of `now`. Oldest first: the longest unplanned.
#[must_use]
pub fn undated(
    tasks: &[MyDayTask],
    kept: &[KeptTask],
    today: Date,
    now: crate::when::Timestamp,
) -> Vec<MyDayTask> {
    let still_kept = |t: &MyDayTask| {
        kept.iter()
            .any(|k| k.task_id == t.task.id && now - k.kept_at < Duration::days(KEEP_UNDATED_DAYS))
    };
    let mut out: Vec<MyDayTask> = tasks
        .iter()
        .filter(|t| {
            t.task.asks_for_attention(t.project_state)
                && t.task.due_date.is_none()
                && t.task.decision_since.is_none()
                && !t.in_my_day(today)
                && !still_kept(t)
        })
        .cloned()
        .collect();
    out.sort_by_key(|t| (t.task.created_at, t.task.id));
    out
}

/// The heading of the sweep: "3 open tasks have no date".
#[must_use]
pub fn undated_words(n: usize) -> String {
    match n {
        1 => "1 open task has no date".to_string(),
        n => format!("{n} open tasks have no date"),
    }
}

/// The line under "They owe" for what is not listed by name, if any.
#[must_use]
pub fn younger_words(t: &TheyOwe) -> Option<String> {
    let mut parts = Vec::new();
    if t.younger > 0 {
        parts.push(format!(
            "{} waiting less than {WAIT_AFTER_DAYS} days",
            t.younger
        ));
    }
    if t.unnamed > 0 {
        parts.push(format!("{} with nobody named", t.unnamed));
    }
    (!parts.is_empty()).then(|| format!("Also {}.", parts.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;
    use crate::id::{EventId, NodeId, PersonId, TaskId};
    use crate::node::NodeType;
    use crate::project_state::ProjectState;
    use crate::task::{TaskPriority, TaskStatus};
    use crate::task_waiting::Waiting;
    use crate::when::{Timestamp, ymd};
    use uuid::Uuid;

    fn day(d: u32) -> Date {
        ymd(2026, 12, d).unwrap()
    }

    fn task(n: u128, status: TaskStatus, due: Option<Date>) -> MyDayTask {
        let json = serde_json::json!({
            "id": TaskId(Uuid::from_u128(n)),
            "node_id": NodeId(Uuid::from_u128(1)),
            "owner_id": "me",
            "title": format!("task {n}"),
            "status": status,
            "priority": TaskPriority::Medium,
            "due_date": due,
            "focus_date": null,
            "sort_order": 0,
            "created_at": Timestamp::UNIX_EPOCH,
            "updated_at": Timestamp::UNIX_EPOCH,
            "node_title": "P",
            "project_state": ProjectState::Active,
        });
        serde_json::from_value(json).unwrap()
    }

    /// #467: the sweep keeps an Open task with no date and no next step,
    /// on an active Project, until it is dated, flagged, put in today's
    /// list or kept; a keep lasts four weeks.
    #[test]
    fn the_sweep_lists_open_undated_tasks_with_no_next_step() {
        let today = day(13);
        let now = Timestamp::now();
        let mut old = task(1, TaskStatus::Open, None);
        old.task.created_at = Timestamp::UNIX_EPOCH;
        let mut newer = task(2, TaskStatus::Open, None);
        newer.task.created_at = now;
        let dated = task(3, TaskStatus::Open, Some(day(20)));
        let waiting = task(4, TaskStatus::Waiting, None);
        let mut flagged = task(5, TaskStatus::Open, None);
        flagged.task.decision_since = Some(day(1));
        let mut focused = task(6, TaskStatus::Open, None);
        focused.task.focus_date = Some(today);
        let mut parked = task(7, TaskStatus::Open, None);
        parked.project_state = Some(ProjectState::Parked);
        let kept_lately = task(8, TaskStatus::Open, None);
        let mut kept_long_ago = task(9, TaskStatus::Open, None);
        kept_long_ago.task.created_at = now;
        let done = task(10, TaskStatus::Done, None);
        let kept = vec![
            KeptTask {
                task_id: kept_lately.task.id,
                kept_at: now - Duration::days(KEEP_UNDATED_DAYS - 1),
            },
            KeptTask {
                task_id: kept_long_ago.task.id,
                kept_at: now - Duration::days(KEEP_UNDATED_DAYS),
            },
        ];
        let all = vec![
            newer.clone(),
            dated,
            waiting,
            flagged,
            focused,
            parked,
            kept_lately,
            kept_long_ago.clone(),
            done,
            old.clone(),
        ];
        let listed: Vec<TaskId> = undated(&all, &kept, today, now)
            .into_iter()
            .map(|t| t.task.id)
            .collect();
        assert_eq!(
            listed,
            [old.task.id, newer.task.id, kept_long_ago.task.id],
            "oldest first; a keep of four weeks is over"
        );
        assert_eq!(undated_words(1), "1 open task has no date");
        assert_eq!(undated_words(3), "3 open tasks have no date");
    }

    fn waiting_on(n: u128, who: Option<(u128, &str)>, since: Date) -> MyDayTask {
        let mut t = task(n, TaskStatus::Waiting, None);
        t.waiting = Some(Waiting {
            since,
            on: who.map(|(id, name)| WaitingParty::Person {
                id: Some(PersonId(Uuid::from_u128(id))),
                name: name.into(),
            }),
        });
        t
    }

    fn event(title: &str, on: Date, label: Option<&str>, at: Option<u32>) -> ListedEvent {
        ListedEvent {
            event: Event {
                id: EventId(Uuid::new_v4()),
                owner_id: "me".into(),
                node_id: Some(NodeId(Uuid::from_u128(1))),
                title: title.into(),
                on_day: on,
                at_time: at.and_then(|h| crate::when::TimeOfDay::from_hms(h, 0, 0)),
                label: label.map(str::to_string),
                body: None,
                created_at: Timestamp::UNIX_EPOCH,
                updated_at: Timestamp::UNIX_EPOCH,
            },
            node_title: Some("P".into()),
            node_kind: Some(NodeType::Project),
            may_edit: true,
            people: vec![],
            debriefed: false,
            no_debrief_needed: false,
        }
    }

    #[test]
    fn they_owe_groups_by_party_from_seven_days_and_counts_the_rest() {
        let today = day(20);
        let tasks = [
            waiting_on(1, Some((10, "Ada")), day(13)), // 7 days: listed
            waiting_on(2, Some((11, "Bo")), day(1)),   // 19 days: first
            waiting_on(3, Some((10, "Ada")), day(5)),  // Ada's oldest
            waiting_on(4, Some((10, "Ada")), day(15)), // 5 days: younger
            waiting_on(5, None, day(1)),               // nobody named
            task(6, TaskStatus::Open, None),           // not Waiting
        ];
        let owed = they_owe(&tasks, today);
        let names: Vec<_> = owed
            .parties
            .iter()
            .map(|p| p.party.name().unwrap())
            .collect();
        assert_eq!(names, ["Bo", "Ada"]);
        let ada: Vec<u128> = owed.parties[1]
            .tasks
            .iter()
            .map(|t| t.task.id.0.as_u128())
            .collect();
        assert_eq!(ada, [3, 1], "oldest first");
        assert_eq!((owed.younger, owed.unnamed), (1, 1));
        assert_eq!(
            younger_words(&owed).as_deref(),
            Some("Also 1 waiting less than 7 days, 1 with nobody named.")
        );
        assert!(younger_words(&TheyOwe::default()).is_none());
    }

    /// #485: what is parked is not chased and not planned, and is not
    /// counted among the rest either. Events still take place.
    #[test]
    fn the_review_leaves_out_the_tasks_of_a_project_that_is_not_active() {
        let today = day(20);
        for state in [
            ProjectState::Parked,
            ProjectState::Complete,
            ProjectState::Cancelled,
        ] {
            let mut tasks = [
                waiting_on(1, Some((10, "Ada")), day(1)),
                waiting_on(2, Some((10, "Ada")), day(18)),
                waiting_on(3, None, day(1)),
                task(4, TaskStatus::Open, Some(day(22))),
            ];
            for t in &mut tasks {
                t.project_state = Some(state);
            }
            let owed = they_owe(&tasks, today);
            assert!(owed.parties.is_empty(), "{state:?}");
            assert_eq!((owed.younger, owed.unnamed), (0, 0));

            let days = ahead(&[event("Call", day(22), None, None)], &tasks, today);
            assert_eq!(days.len(), 1);
            assert!(matches!(days[0].items.as_slice(), [AheadItem::Event(_)]));
        }
    }

    #[test]
    fn overdue_is_my_days_rule_oldest_first() {
        let today = day(20);
        let mut parked = task(3, TaskStatus::Open, Some(day(2)));
        parked.project_state = Some(ProjectState::Parked);
        let tasks = [
            task(1, TaskStatus::Open, Some(day(18))),
            task(2, TaskStatus::Open, Some(day(10))),
            parked,
            task(4, TaskStatus::Waiting, Some(day(1))),
            task(5, TaskStatus::Open, Some(day(20))),
        ];
        let ids: Vec<u128> = we_owe_overdue(&tasks, today)
            .iter()
            .map(|t| t.task.id.0.as_u128())
            .collect();
        assert_eq!(ids, [2, 1]);
    }

    #[test]
    fn the_week_ahead_is_tomorrow_and_six_more_in_the_plans_order() {
        let today = day(20);
        assert_eq!(week_ahead(today), (day(21), day(27)));
        let events = [
            event("Today", day(20), None, None),
            event("Late", day(22), None, Some(16)),
            event("Early", day(22), None, Some(9)),
            event("Launch", day(22), Some("Milestone"), None),
            event("Beyond", day(28), None, None),
        ];
        let tasks = [
            task(1, TaskStatus::Open, Some(day(22))),
            task(2, TaskStatus::Open, Some(day(27))),
            task(3, TaskStatus::Open, Some(day(28))),
        ];
        let days = ahead(&events, &tasks, today);
        assert_eq!(
            days.iter().map(|d| d.day).collect::<Vec<_>>(),
            [day(22), day(27)]
        );
        let words: Vec<String> = days[0]
            .items
            .iter()
            .map(|i| match i {
                AheadItem::Milestone(e) => format!("m:{}", e.event.title),
                AheadItem::Event(e) => format!("e:{}", e.event.title),
                AheadItem::Task(t) => format!("t:{}", t.task.title),
            })
            .collect();
        assert_eq!(words, ["m:Launch", "e:Early", "e:Late", "t:task 1"]);
        assert_eq!(preps(&days).len(), 1, "one Project, once");
    }

    #[test]
    fn calls_to_debrief_are_the_offered_ones_of_two_weeks_oldest_first() {
        use crate::when::TimeOfDay;
        let today = day(20);
        let now = TimeOfDay::from_hms(12, 0, 0);
        let mut done = event("Debriefed", day(15), None, None);
        done.debriefed = true;
        let mut skipped = event("Marked", day(15), None, None);
        skipped.no_debrief_needed = true;
        let mut viewed = event("Viewer", day(15), None, None);
        viewed.may_edit = false;
        let mut private = event("Private", day(15), None, None);
        private.node_kind = None;
        let events = [
            event("Later today", day(20), None, Some(16)),
            event("This morning", day(20), None, Some(9)),
            event("Too old", day(5), None, None),
            event("Edge", day(6), None, None),
            event("Launch", day(10), Some("Milestone"), None),
            done,
            skipped,
            viewed,
            private,
            event("Tue", day(15), None, None),
        ];
        let titles: Vec<String> = calls_to_debrief(&events, today, now)
            .into_iter()
            .map(|e| e.event.title)
            .collect();
        assert_eq!(titles, ["Edge", "Tue", "This morning"]);
        assert_eq!(calls_window(today), (day(6), day(20)));
    }

    #[test]
    fn the_review_day_has_come_from_its_weekday_to_the_end_of_the_week() {
        use crate::when::Weekday::{Friday, Monday, Sunday};
        // 2026-12-18 is a Friday.
        assert_eq!(review_day(day(17), Friday), None, "Thursday: not yet");
        assert_eq!(review_day(day(18), Friday), Some(day(18)));
        assert_eq!(
            review_day(day(20), Friday),
            Some(day(18)),
            "Sunday: still asked"
        );
        assert_eq!(review_day(day(21), Friday), None, "a new week");
        assert_eq!(review_day(day(21), Monday), Some(day(21)));
        assert_eq!(review_day(day(20), Sunday), Some(day(20)));
        assert_eq!(ReviewSettings::default().weekday(), Some(Friday));
        assert_eq!(ReviewSettings { weekday: 7 }.weekday(), Some(Sunday));
        assert_eq!(ReviewSettings { weekday: 0 }.weekday(), None);
        assert_eq!(ReviewSettings { weekday: 8 }.weekday(), None);
    }
}
