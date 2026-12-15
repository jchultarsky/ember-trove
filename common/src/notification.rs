//! In-app notifications (#433; owner decisions of 2026-12-07).
//!
//! The list is worked out when it is read, for the reader's own day (the
//! browser's, never the server's UTC date): nothing is generated in the
//! background, so a task whose due date moves or that is completed leaves
//! the list at once. Only what the person did is stored, per item: read,
//! dismissed ([`Mark`]). An item has one [`Notification::key`], so it can't
//! appear twice.
//!
//! The cost, accepted by the owner: an item of a day on which Trove was
//! never opened is not kept.
//!
//! SECURITY: a person's own list, with no admin bypass for whose list it is.
//! Every item comes from a read that already holds the reader's rule of
//! sight (the Calendar's tasks and events, the owner's own People, tokens
//! and Data health). A write marks only keys of the list as it is now, so
//! nobody can store rows of their own invention. No token reads or writes
//! it.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::api_token::{SOON_DAYS, TokenStatus, TokenSummary, days_left};
use crate::birthday::BirthdayOn;
use crate::event::ListedEvent;
use crate::task::MyDayTask;
use crate::when::{Date, Duration, Timestamp, date_text};

/// How long an automatic backup may be old before the admin is told: the
/// backup runs daily, and this leaves it a couple of hours of slack.
pub const BACKUP_OVERDUE_AFTER_HOURS: i64 = 26;

/// Marks older than this are pruned (daily). An item's key holds its day,
/// so a pruned mark can't bring back anything still listed.
pub const MARK_KEPT_DAYS: i64 = 30;

/// How the list shows an item. The badge counts both (owner decision of
/// 2026-12-07); the tier only orders and marks it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Something to do today.
    Act,
    /// Worth knowing.
    Info,
}

/// What a notification is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A task still to do, due today.
    TaskDue,
    /// An event today.
    Event,
    /// A birthday today, of one of the reader's own People.
    Birthday,
    /// One of the reader's API tokens expires within [`SOON_DAYS`].
    TokenExpiring,
    /// Data health has findings in the reader's own data.
    DataHealth,
    /// The admin only: no automatic backup for over a day.
    BackupOverdue,
    /// The weekly review, from the reader's review day to the end of the
    /// week, until "Reviewed" (a dismiss) that week (#460, D6).
    WeeklyReview,
}

impl Kind {
    /// Every kind, in the order the list shows them within a tier.
    pub const ALL: [Kind; 7] = [
        Kind::TaskDue,
        Kind::Event,
        Kind::BackupOverdue,
        Kind::WeeklyReview,
        Kind::Birthday,
        Kind::TokenExpiring,
        Kind::DataHealth,
    ];

    #[must_use]
    pub fn tier(self) -> Tier {
        match self {
            Kind::TaskDue | Kind::Event | Kind::BackupOverdue | Kind::WeeklyReview => Tier::Act,
            Kind::Birthday | Kind::TokenExpiring | Kind::DataHealth => Tier::Info,
        }
    }

    /// The first part of every key of this kind.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Kind::TaskDue => "task",
            Kind::Event => "event",
            Kind::Birthday => "birthday",
            Kind::TokenExpiring => "token",
            Kind::DataHealth => "data_health",
            Kind::BackupOverdue => "backup",
            Kind::WeeklyReview => "review",
        }
    }
}

/// One item of the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Notification {
    /// The item and its day: what a mark is stored under. Holds ids and
    /// days only, never words.
    pub key: String,
    pub kind: Kind,
    pub tier: Tier,
    /// A task's or event's title, a person's name, a token's name: text
    /// someone typed, shown as text.
    pub title: String,
    pub detail: Option<String>,
    /// The app's own path the item leads to.
    pub link: String,
    pub read: bool,
}

/// `GET /notifications`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NotificationList {
    pub items: Vec<Notification>,
    /// What the bell's badge says: every unread item, of both tiers.
    pub unread: u32,
}

/// What the reader did with one item, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub key: String,
    pub read: bool,
    pub dismissed: bool,
}

/// `GET /notifications?today=`: the reader's own day.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ReadersDay {
    pub today: Date,
}

/// `POST /notifications/read`: the items to mark read, or every item of
/// the list (mark all as read) when `keys` is absent.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MarkRead {
    pub today: Date,
    #[serde(default)]
    pub keys: Option<Vec<String>>,
}

/// `POST /notifications/dismiss`: one item.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Dismiss {
    pub today: Date,
    pub key: String,
}

/// Whether `today`, sent by a browser, can be its day now: every time zone
/// is within a day of UTC. Anything else is refused, so "today" means today.
#[must_use]
pub fn plausible_today(today: Date, now: Timestamp) -> bool {
    (today - now.date()).whole_days().abs() <= 1
}

fn item(
    kind: Kind,
    key: String,
    title: String,
    detail: Option<String>,
    link: String,
) -> Notification {
    Notification {
        key,
        kind,
        tier: kind.tier(),
        title,
        detail,
        link,
        read: false,
    }
}

/// A task due `today` and still to do. `None` for anything else, and for
/// one whose project is parked or closed (`MyDayTask::set_aside`, #485):
/// what the owner parks stays out of their day. A Waiting task of an
/// active project is told.
#[must_use]
pub fn task_due(task: &MyDayTask, today: Date) -> Option<Notification> {
    let t = &task.task;
    if t.status.is_terminal() || t.due_date != Some(today) || task.set_aside() {
        return None;
    }
    let detail = match &task.node_title {
        Some(project) => format!("Due today · {project}"),
        None => "Due today".to_string(),
    };
    Some(item(
        Kind::TaskDue,
        format!("{}:{}:{today}", Kind::TaskDue.word(), t.id),
        // Names as the reader is told them (#426); never a raw token.
        crate::mention::with_names(&t.title, &task.mentions),
        Some(detail),
        format!("/nodes/{}?task={}", t.node_id, t.id),
    ))
}

/// An event on `today`. `None` for one on another day.
#[must_use]
pub fn event(listed: &ListedEvent, today: Date) -> Option<Notification> {
    let e = &listed.event;
    if e.on_day != today {
        return None;
    }
    let when = match e.at_time {
        Some(t) => format!("Today at {:02}:{:02}", t.hour(), t.minute()),
        None => "Today".to_string(),
    };
    let detail = match &listed.node_title {
        Some(node) => format!("{when} · {node}"),
        None => when,
    };
    let link = match e.node_id {
        Some(node) => format!("/nodes/{node}"),
        None => "/events".to_string(),
    };
    Some(item(
        Kind::Event,
        format!("{}:{}:{today}", Kind::Event.word(), e.id),
        e.title.clone(),
        Some(detail),
        link,
    ))
}

/// A birthday on `today`. `None` for one on another day.
#[must_use]
pub fn birthday(on: &BirthdayOn, today: Date) -> Option<Notification> {
    if on.on_day != today {
        return None;
    }
    Some(item(
        Kind::Birthday,
        format!("{}:{}:{today}", Kind::Birthday.word(), on.person_id),
        on.words(),
        Some("Birthday today".to_string()),
        format!("/people/{}", on.person_id),
    ))
}

/// A token of the reader's that is still active and expires within
/// [`SOON_DAYS`]. Its key holds its expiry, so a renewed token is a new
/// item.
#[must_use]
pub fn token_expiring(token: &TokenSummary, now: Timestamp) -> Option<Notification> {
    if token.status != TokenStatus::Active || token.expires_at <= now {
        return None;
    }
    let left = days_left(token.expires_at, now);
    if left > SOON_DAYS {
        return None;
    }
    let detail = match left {
        0 => "API token expires in less than a day".to_string(),
        1 => "API token expires in 1 day".to_string(),
        n => format!("API token expires in {n} days"),
    };
    Some(item(
        Kind::TokenExpiring,
        format!(
            "{}:{}:{}",
            Kind::TokenExpiring.word(),
            token.id,
            token.expires_at.date()
        ),
        token.name.clone(),
        Some(detail),
        "/tokens".to_string(),
    ))
}

/// Data health's findings in the reader's own data, once a day.
#[must_use]
pub fn data_health(findings: u64, today: Date) -> Option<Notification> {
    if findings == 0 {
        return None;
    }
    let title = if findings == 1 {
        "Data health has 1 finding".to_string()
    } else {
        format!("Data health has {findings} findings")
    };
    Some(item(
        Kind::DataHealth,
        format!("{}:{today}", Kind::DataHealth.word()),
        title,
        None,
        "/data-health".to_string(),
    ))
}

/// For the admin: the newest automatic backup is more than
/// [`BACKUP_OVERDUE_AFTER_HOURS`] old. `None` when there has never been
/// one: an installation that never set up automatic backups is not told
/// every day.
#[must_use]
pub fn backup_overdue(
    newest_automatic: Option<Timestamp>,
    now: Timestamp,
    today: Date,
) -> Option<Notification> {
    let newest = newest_automatic?;
    if now - newest <= Duration::hours(BACKUP_OVERDUE_AFTER_HOURS) {
        return None;
    }
    Some(item(
        Kind::BackupOverdue,
        format!("{}:{today}", Kind::BackupOverdue.word()),
        "No automatic backup for over a day".to_string(),
        Some(format!(
            "The last one was made on {}",
            date_text(newest.date())
        )),
        "/admin/backup".to_string(),
    ))
}

/// The weekly review, when the reader's review day has come this week
/// (`review::review_day`). The key holds the week's Monday, not the review
/// day: "Reviewed" (a dismiss) lasts for the week, even when the reader
/// moves their review day after pressing it.
#[must_use]
pub fn weekly_review(today: Date, weekday: crate::when::Weekday) -> Option<Notification> {
    let day = crate::review::review_day(today, weekday)?;
    Some(item(
        Kind::WeeklyReview,
        weekly_review_key(crate::review::review_day(
            today,
            crate::when::Weekday::Monday,
        )?),
        "Your weekly review".to_string(),
        Some(if day == today {
            "Who owes you, calls to debrief, the week ahead".to_string()
        } else {
            format!("Since {}", crate::when::weekday_name(weekday))
        }),
        "/review".to_string(),
    ))
}

/// The key of the weekly review of the week that starts on `monday`.
#[must_use]
pub fn weekly_review_key(monday: Date) -> String {
    format!("{}:{monday}", Kind::WeeklyReview.word())
}

/// The list as shown: dismissed items left out, read ones marked, Act
/// before Info and then by [`Kind::ALL`], each kind in the order it came.
#[must_use]
pub fn assemble(items: Vec<Notification>, marks: &[Mark]) -> NotificationList {
    let mut items: Vec<Notification> = items
        .into_iter()
        .filter_map(|mut n| {
            let mark = marks.iter().find(|m| m.key == n.key);
            if mark.is_some_and(|m| m.dismissed) {
                return None;
            }
            n.read = mark.is_some_and(|m| m.read);
            Some(n)
        })
        .collect();
    let rank = |n: &Notification| {
        let tier = u8::from(n.tier != Tier::Act);
        let kind = Kind::ALL.iter().position(|k| *k == n.kind).unwrap_or(0);
        (tier, kind)
    };
    items.sort_by_key(rank);
    let unread = u32::try_from(items.iter().filter(|n| !n.read).count()).unwrap_or(u32::MAX);
    NotificationList { items, unread }
}

/// The keys a write may mark: those of `wanted` that are on the list now
/// (every one of it for `None`), each once.
#[must_use]
pub fn markable(list: &[Notification], wanted: Option<&[String]>) -> Vec<String> {
    let mut keys: Vec<String> = list
        .iter()
        .map(|n| n.key.clone())
        .filter(|k| wanted.is_none_or(|w| w.contains(k)))
        .collect();
    keys.dedup();
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api_token::Scope;
    use crate::event::Event;
    use crate::id::{EventId, NodeId, PersonId};
    use crate::task::TaskStatus;
    use crate::when::{TimeOfDay, ymd};
    use uuid::Uuid;

    fn day(d: u8) -> Date {
        ymd(2026, 12, u32::from(d)).unwrap()
    }

    fn task(status: TaskStatus, due: Option<Date>) -> MyDayTask {
        let json = serde_json::json!({
            "id": Uuid::new_v4(),
            "node_id": Uuid::new_v4(),
            "owner_id": "me",
            "title": "Send the invoice",
            "status": status,
            "priority": "medium",
            "due_date": due,
            "sort_order": 0,
            "created_at": "2026-12-01T00:00:00Z",
            "updated_at": "2026-12-01T00:00:00Z",
            "node_title": "Taxes",
        });
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_task_is_told_on_its_due_day_while_still_to_do() {
        let today = day(7);
        let open = task(TaskStatus::Open, Some(today));
        let n = task_due(&open, today).unwrap();
        assert_eq!(n.tier, Tier::Act);
        assert_eq!(n.title, "Send the invoice");
        assert_eq!(n.detail.as_deref(), Some("Due today · Taxes"));
        assert_eq!(
            n.link,
            format!("/nodes/{}?task={}", open.task.node_id, open.task.id)
        );
        assert_eq!(n.key, format!("task:{}:2026-12-07", open.task.id));
        assert!(task_due(&task(TaskStatus::Waiting, Some(today)), today).is_some());
        // Done or cancelled, due another day, or overdue: not told.
        assert!(task_due(&task(TaskStatus::Done, Some(today)), today).is_none());
        assert!(task_due(&task(TaskStatus::Cancelled, Some(today)), today).is_none());
        assert!(task_due(&task(TaskStatus::Open, Some(day(6))), today).is_none());
        assert!(task_due(&task(TaskStatus::Open, None), today).is_none());
    }

    /// #485: what is parked stays out of the day, the bell included.
    #[test]
    fn a_task_of_a_project_that_is_not_active_is_not_told() {
        use crate::project_state::ProjectState;
        let today = day(7);
        for status in [TaskStatus::Open, TaskStatus::Waiting] {
            let mut t = task(status, Some(today));
            t.project_state = Some(ProjectState::Active);
            assert!(task_due(&t, today).is_some());
            for state in [
                ProjectState::Parked,
                ProjectState::Complete,
                ProjectState::Cancelled,
            ] {
                t.project_state = Some(state);
                assert!(task_due(&t, today).is_none(), "{state:?}");
            }
        }
    }

    fn listed(node: Option<NodeId>, on: Date, at: Option<TimeOfDay>) -> ListedEvent {
        ListedEvent {
            event: Event {
                id: EventId(Uuid::new_v4()),
                owner_id: "me".into(),
                node_id: node,
                title: "Dentist".into(),
                on_day: on,
                at_time: at,
                label: None,
                body: None,
                created_at: Timestamp::now(),
                updated_at: Timestamp::now(),
            },
            node_title: node.map(|_| "Health".to_string()),
            node_kind: None,
            may_edit: true,
            people: vec![],
            debriefed: false,
            no_debrief_needed: false,
        }
    }

    #[test]
    fn an_event_today_leads_to_its_node_or_to_the_events_page() {
        let today = day(7);
        let node = NodeId(Uuid::new_v4());
        let on_node = listed(Some(node), today, TimeOfDay::from_hms(9, 5, 0));
        let n = event(&on_node, today).unwrap();
        assert_eq!(n.detail.as_deref(), Some("Today at 09:05 · Health"));
        assert_eq!(n.link, format!("/nodes/{node}"));
        let private = listed(None, today, None);
        let n = event(&private, today).unwrap();
        assert_eq!(n.detail.as_deref(), Some("Today"));
        assert_eq!(n.link, "/events");
        assert!(event(&listed(None, day(8), None), today).is_none());
    }

    #[test]
    fn a_birthday_names_the_person_and_their_page() {
        let id = PersonId(Uuid::new_v4());
        let on = BirthdayOn {
            person_id: id,
            display_name: "Ada".into(),
            on_day: day(7),
            age: Some(40),
        };
        let n = birthday(&on, day(7)).unwrap();
        assert_eq!(n.title, "Ada turns 40");
        assert_eq!(n.tier, Tier::Info);
        assert_eq!(n.link, format!("/people/{id}"));
        assert!(birthday(&on, day(8)).is_none());
    }

    fn token(expires_in_hours: i64, status: TokenStatus) -> TokenSummary {
        let now = Timestamp::now();
        TokenSummary {
            id: Uuid::new_v4(),
            name: "Muse".into(),
            note: None,
            prefix: "et_pat_ab".into(),
            scopes: vec![Scope::NodesRead],
            status,
            created_at: now,
            expires_at: now + Duration::hours(expires_in_hours),
            revoked_at: None,
            last_used_at: None,
            last_used_route: None,
            last_used_status: None,
        }
    }

    #[test]
    fn a_token_is_told_in_its_last_week_and_a_renewal_is_a_new_item() {
        let now = Timestamp::now();
        let soon = token(3 * 24 + 1, TokenStatus::Active);
        let n = token_expiring(&soon, now).unwrap();
        assert_eq!(n.detail.as_deref(), Some("API token expires in 3 days"));
        assert_eq!(n.link, "/tokens");
        let renewed = TokenSummary {
            expires_at: soon.expires_at + Duration::days(30),
            ..soon.clone()
        };
        assert!(token_expiring(&renewed, now).is_none());
        let later = TokenSummary {
            expires_at: soon.expires_at + Duration::days(1),
            ..soon.clone()
        };
        assert_ne!(token_expiring(&later, now).unwrap().key, n.key);
        assert!(token_expiring(&token(5, TokenStatus::Revoked), now).is_none());
        assert!(token_expiring(&token(9 * 24, TokenStatus::Active), now).is_none());
        assert_eq!(
            token_expiring(&token(5, TokenStatus::Active), now)
                .unwrap()
                .detail
                .as_deref(),
            Some("API token expires in less than a day")
        );
    }

    #[test]
    fn data_health_and_a_late_backup_are_told_once_a_day() {
        assert!(data_health(0, day(7)).is_none());
        let n = data_health(3, day(7)).unwrap();
        assert_eq!(n.title, "Data health has 3 findings");
        assert_eq!(n.key, "data_health:2026-12-07");
        assert_eq!(
            data_health(1, day(7)).unwrap().title,
            "Data health has 1 finding"
        );

        let now = Timestamp::now();
        assert!(backup_overdue(None, now, day(7)).is_none());
        assert!(backup_overdue(Some(now - Duration::hours(20)), now, day(7)).is_none());
        let late = backup_overdue(Some(now - Duration::hours(30)), now, day(7)).unwrap();
        assert_eq!(late.tier, Tier::Act);
        assert_eq!(late.link, "/admin/backup");
    }

    #[test]
    fn the_list_drops_dismissed_marks_read_orders_by_tier_and_counts_unread() {
        let today = day(7);
        let info = data_health(2, today).unwrap();
        let t = task(TaskStatus::Open, Some(today));
        let act = task_due(&t, today).unwrap();
        let gone = event(&listed(None, today, None), today).unwrap();
        let marks = vec![
            Mark {
                key: info.key.clone(),
                read: true,
                dismissed: false,
            },
            Mark {
                key: gone.key.clone(),
                read: false,
                dismissed: true,
            },
        ];
        let list = assemble(vec![info.clone(), gone, act.clone()], &marks);
        let keys: Vec<&str> = list.items.iter().map(|n| n.key.as_str()).collect();
        assert_eq!(keys, vec![act.key.as_str(), info.key.as_str()]);
        assert!(list.items[1].read);
        assert_eq!(list.unread, 1);
    }

    #[test]
    fn a_write_marks_only_what_is_listed_now() {
        let today = day(7);
        let a = data_health(2, today).unwrap();
        let list = vec![a.clone()];
        assert_eq!(markable(&list, None), vec![a.key.clone()]);
        let asked = vec![a.key.clone(), "task:invented:2026-12-07".to_string()];
        assert_eq!(markable(&list, Some(&asked)), vec![a.key.clone()]);
        assert!(markable(&list, Some(&[])).is_empty());
    }

    #[test]
    fn today_is_within_a_day_of_the_server() {
        let now = Timestamp::now();
        let utc = now.date();
        assert!(plausible_today(utc, now));
        assert!(plausible_today(utc.next_day().unwrap(), now));
        assert!(plausible_today(utc.previous_day().unwrap(), now));
        assert!(!plausible_today(utc + Duration::days(2), now));
    }

    #[test]
    fn the_weekly_review_is_asked_for_from_its_day_and_keyed_by_it() {
        use crate::when::Weekday::Friday;
        let d = |n: u8| {
            crate::when::Date::from_calendar_date(2026, crate::when::Month::December, n).unwrap()
        };
        assert!(weekly_review(d(17), Friday).is_none());
        let fri = weekly_review(d(18), Friday).unwrap();
        let sun = weekly_review(d(20), Friday).unwrap();
        assert_eq!(fri.key, "review:2026-12-14");
        assert_eq!(fri.key, sun.key, "one item for the week");
        assert_eq!(sun.detail.as_deref(), Some("Since Friday"));
        assert_eq!((fri.kind.tier(), fri.link.as_str()), (Tier::Act, "/review"));
    }
}
