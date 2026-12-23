//! The usage report (2026-12-21, owner request): what the daily counts of
//! [`crate::usage`] say when read over time.
//!
//! Three readings of one series ([`DayCount`], the report's `daily`):
//! - [`weekly_actions`]: actions done in the app beside actions done with
//!   an API token, week by week;
//! - [`feature_use`]: each feature, by purpose, with when it was last used;
//! - [`rhythm`]: the days the installation was used at all, by a person in
//!   the app and by a token.
//!
//! Everything is decided here, from names and counts: the page only draws.
//! The series holds what the counters hold and nothing more: a day, a name
//! from the closed list, a count. "Today" is the database's day, sent with
//! the report, never the browser's.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::usage::{Action, Event, Page};
use crate::when::{Date, Duration, Weekday};

/// One name's count on one day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DayCount {
    #[schema(value_type = String, format = Date)]
    pub day: Date,
    pub name: String,
    pub count: i64,
}

/// The name the series gives all of a day's token calls together
/// (`api:<outcome>:<route>` summed): the report over time asks only
/// whether a token was used that day, and by route the series would hold
/// a row per route, outcome and day.
pub const API_CALLS: &str = "api:calls";

/// Who did what a name counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A person, in the app: a page opened, an action done.
    App,
    /// An API token: a call, or an action done with one.
    Token,
}

impl Source {
    /// The source of a stored name; `None` for one this release doesn't
    /// know.
    #[must_use]
    pub fn of(name: &str) -> Option<Source> {
        if name == API_CALLS {
            return Some(Source::Token);
        }
        match Event::parse(name)? {
            Event::Visit(_) | Event::Did(_) => Some(Source::App),
            Event::Api(..) | Event::ViaToken(_) => Some(Source::Token),
        }
    }
}

/// One week's actions: the app's beside the tokens'.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Week {
    /// The week's Monday.
    pub start: Date,
    pub in_app: i64,
    pub with_token: i64,
}

/// The Monday of `day`'s week.
#[must_use]
pub fn monday_of(day: Date) -> Date {
    let back = i64::from(day.weekday().number_days_from_monday());
    day.checked_sub(Duration::days(back)).unwrap_or(day)
}

/// The first day of a window of `days` days that ends on `today`.
#[must_use]
pub fn window_start(today: Date, days: i32) -> Date {
    let back = i64::from(days.max(1) - 1);
    today.checked_sub(Duration::days(back)).unwrap_or(today)
}

/// Actions per week over the window, the oldest week first, every week of
/// the window present (a week with nothing is a week of zeros, not a gap).
/// Only actions: a page opened and a raw call have no twin on the other
/// side, so they would compare nothing.
#[must_use]
pub fn weekly_actions(daily: &[DayCount], today: Date, days: i32) -> Vec<Week> {
    let first = monday_of(window_start(today, days));
    let last = monday_of(today);
    let mut weeks: Vec<Week> = Vec::new();
    let mut start = first;
    while start <= last {
        weeks.push(Week {
            start,
            in_app: 0,
            with_token: 0,
        });
        match start.checked_add(Duration::weeks(1)) {
            Some(next) => start = next,
            None => break,
        }
    }
    for d in daily {
        let monday = monday_of(d.day);
        let Some(week) = weeks.iter_mut().find(|w| w.start == monday) else {
            continue;
        };
        match Event::parse(&d.name) {
            Some(Event::Did(_)) => week.in_app = week.in_app.saturating_add(d.count),
            Some(Event::ViaToken(_)) => week.with_token = week.with_token.saturating_add(d.count),
            _ => {}
        }
    }
    weeks
}

/// The rhythm strip shows at most this many days, the newest: more would
/// not fit a screen as days.
pub const RHYTHM_DAYS: i32 = 91;

/// One day of the rhythm strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RhythmDay {
    pub day: Date,
    /// Anything counted for a person in the app.
    pub app: bool,
    /// Anything counted for a token.
    pub token: bool,
}

/// Every day of the window's last [`RHYTHM_DAYS`], the oldest first, with
/// whether the app and a token were used on it.
#[must_use]
pub fn rhythm(daily: &[DayCount], today: Date, days: i32) -> Vec<RhythmDay> {
    let shown = days.clamp(1, RHYTHM_DAYS);
    let mut out: Vec<RhythmDay> = Vec::new();
    let mut day = window_start(today, shown);
    while day <= today {
        out.push(RhythmDay {
            day,
            app: false,
            token: false,
        });
        match day.next_day() {
            Some(next) => day = next,
            None => break,
        }
    }
    for d in daily.iter().filter(|d| d.count > 0) {
        if let Some(slot) = out.iter_mut().find(|r| r.day == d.day) {
            match Source::of(&d.name) {
                Some(Source::App) => slot.app = true,
                Some(Source::Token) => slot.token = true,
                None => {}
            }
        }
    }
    out
}

/// What a feature is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Purpose {
    Journal,
    Planning,
    Readiness,
    People,
    Finding,
}

impl Purpose {
    pub const ALL: [Purpose; 5] = [
        Purpose::Journal,
        Purpose::Planning,
        Purpose::Readiness,
        Purpose::People,
        Purpose::Finding,
    ];

    #[must_use]
    pub fn heading(self) -> &'static str {
        match self {
            Purpose::Journal => "Journal",
            Purpose::Planning => "Planning",
            Purpose::Readiness => "Readiness",
            Purpose::People => "People",
            Purpose::Finding => "Finding things",
        }
    }
}

/// A feature of the app: the pages and actions that are its use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Feature {
    pub name: &'static str,
    pub purpose: Purpose,
    pub pages: &'static [Page],
    pub actions: &'static [Action],
}

/// The features the report lists, by purpose. A page or an action is in
/// at most one, and every action is in one
/// (`every_action_is_in_one_feature_and_nothing_is_in_two`): a new
/// [`Action`] joins a feature here in the change that adds it. Admin and
/// settings pages are in none.
pub const FEATURES: &[Feature] = &[
    Feature {
        name: "Reading a node",
        purpose: Purpose::Journal,
        pages: &[Page::Node, Page::Nodes],
        actions: &[],
    },
    Feature {
        name: "Writing a node",
        purpose: Purpose::Journal,
        pages: &[Page::NodeEdit, Page::NodeNew],
        actions: &[Action::NodeSaved, Action::NodeCreated],
    },
    Feature {
        name: "Notes",
        purpose: Purpose::Journal,
        pages: &[Page::Notes, Page::NoteTrash],
        actions: &[Action::NoteAdded],
    },
    Feature {
        name: "Captures",
        purpose: Purpose::Journal,
        pages: &[Page::Captures],
        actions: &[Action::CaptureAdded],
    },
    Feature {
        name: "My Day",
        purpose: Purpose::Planning,
        pages: &[Page::MyDay],
        actions: &[Action::TaskPlannedToday],
    },
    Feature {
        name: "Tasks",
        purpose: Purpose::Planning,
        pages: &[],
        actions: &[Action::TaskAdded, Action::TaskDone],
    },
    Feature {
        name: "Dashboard and Focus",
        purpose: Purpose::Planning,
        pages: &[Page::Dashboard],
        actions: &[Action::FocusAdded],
    },
    Feature {
        name: "Calendar",
        purpose: Purpose::Planning,
        pages: &[Page::Calendar],
        actions: &[],
    },
    Feature {
        name: "Events",
        purpose: Purpose::Planning,
        pages: &[Page::Events],
        actions: &[Action::EventAdded],
    },
    Feature {
        name: "Decisions",
        purpose: Purpose::Planning,
        pages: &[],
        actions: &[Action::DecisionMarked],
    },
    Feature {
        name: "Weekly review",
        purpose: Purpose::Readiness,
        pages: &[Page::Review],
        actions: &[],
    },
    Feature {
        name: "Prep sheet",
        purpose: Purpose::Readiness,
        pages: &[Page::PrepSheet],
        actions: &[],
    },
    Feature {
        name: "Debrief",
        purpose: Purpose::Readiness,
        pages: &[],
        actions: &[Action::Debriefed],
    },
    Feature {
        name: "Parking a project",
        purpose: Purpose::Readiness,
        pages: &[],
        actions: &[Action::ProjectParked],
    },
    Feature {
        name: "Waiting on",
        purpose: Purpose::Readiness,
        pages: &[],
        actions: &[Action::WaitingOnSet],
    },
    Feature {
        name: "People",
        purpose: Purpose::People,
        pages: &[Page::People, Page::Person],
        actions: &[Action::PersonAdded],
    },
    Feature {
        name: "Companies",
        purpose: Purpose::People,
        pages: &[Page::Companies, Page::Company],
        actions: &[],
    },
    Feature {
        name: "Search",
        purpose: Purpose::Finding,
        pages: &[Page::Search],
        actions: &[],
    },
    Feature {
        name: "Command palette",
        purpose: Purpose::Finding,
        pages: &[],
        actions: &[Action::PaletteOpened, Action::PaletteCommand],
    },
    Feature {
        name: "Keyboard shortcuts",
        purpose: Purpose::Finding,
        pages: &[],
        actions: &[Action::Shortcut],
    },
    Feature {
        name: "Graph",
        purpose: Purpose::Finding,
        pages: &[Page::Graph],
        actions: &[],
    },
    Feature {
        name: "Tags",
        purpose: Purpose::Finding,
        pages: &[Page::Tags],
        actions: &[],
    },
];

impl Feature {
    fn source_of(&self, name: &str) -> Option<Source> {
        match Event::parse(name)? {
            Event::Visit(p) if self.pages.contains(&p) => Some(Source::App),
            Event::Did(a) if self.actions.contains(&a) => Some(Source::App),
            Event::ViaToken(a) if self.actions.contains(&a) => Some(Source::Token),
            _ => None,
        }
    }

    /// Whether any token route does any of its actions: where none does,
    /// the report shows no token count, not a zero.
    #[must_use]
    pub fn open_to_tokens(&self) -> bool {
        self.actions.iter().any(|a| a.open_to_tokens())
    }
}

/// A feature not used for this many days is marked quiet.
pub const QUIET_AFTER_DAYS: i64 = 30;

/// How a feature was used in the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeatureUse {
    pub feature: Feature,
    /// Its pages opened and its actions done in the app.
    pub in_app: i64,
    /// Its actions done with a token; `None` where no token route does
    /// any of them.
    pub with_token: Option<i64>,
    /// The last day of the window it was used, by either.
    pub last_used: Option<Date>,
    /// Days of the window on which it was used, by either.
    pub days_used: i64,
}

impl FeatureUse {
    /// Not used in the window, or not for [`QUIET_AFTER_DAYS`].
    #[must_use]
    pub fn is_quiet(&self, today: Date) -> bool {
        self.last_used
            .is_none_or(|d| crate::when::days_between(d, today) >= QUIET_AFTER_DAYS)
    }

    /// When it was last used, in words: "today", "yesterday", "5 days
    /// ago", or "not in this window".
    #[must_use]
    pub fn last_used_words(&self, today: Date) -> String {
        match self.last_used.map(|d| crate::when::days_between(d, today)) {
            None => "not in this window".to_string(),
            Some(..=0) => "today".to_string(),
            Some(1) => "yesterday".to_string(),
            Some(n) => format!("{n} days ago"),
        }
    }
}

/// Every feature of [`FEATURES`], in its order, as used in the series.
#[must_use]
pub fn feature_use(daily: &[DayCount]) -> Vec<FeatureUse> {
    FEATURES
        .iter()
        .map(|f| {
            let mut in_app = 0i64;
            let mut with_token = 0i64;
            let mut days: std::collections::BTreeSet<Date> = std::collections::BTreeSet::new();
            for d in daily.iter().filter(|d| d.count > 0) {
                match f.source_of(&d.name) {
                    Some(Source::App) => in_app = in_app.saturating_add(d.count),
                    Some(Source::Token) => with_token = with_token.saturating_add(d.count),
                    None => continue,
                }
                days.insert(d.day);
            }
            FeatureUse {
                feature: *f,
                in_app,
                with_token: f.open_to_tokens().then_some(with_token),
                last_used: days.last().copied(),
                days_used: i64::try_from(days.len()).unwrap_or(i64::MAX),
            }
        })
        .collect()
}

/// The top of a chart's value axis for a largest value of `max`: the next
/// of 1, 2 or 5 times a power of ten, so the ticks are round numbers.
#[must_use]
pub fn axis_top(max: i64) -> i64 {
    let max = max.max(1);
    let mut step = 1i64;
    loop {
        for m in [1, 2, 5] {
            let top = step.saturating_mul(m);
            if top >= max {
                return top;
            }
        }
        match step.checked_mul(10) {
            Some(next) => step = next,
            None => return i64::MAX,
        }
    }
}

/// Whether `day` starts a week, for the strip's labels.
#[must_use]
pub fn is_monday(day: Date) -> bool {
    day.weekday() == Weekday::Monday
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::when::ymd;

    fn day(d: u32) -> Date {
        ymd(2026, 12, d).unwrap()
    }

    fn on(d: u32, name: &str, count: i64) -> DayCount {
        DayCount {
            day: day(d),
            name: name.into(),
            count,
        }
    }

    #[test]
    fn a_name_is_the_apps_or_a_tokens() {
        assert_eq!(Source::of("page:node"), Some(Source::App));
        assert_eq!(Source::of("action:note_added"), Some(Source::App));
        assert_eq!(Source::of("token_action:note_added"), Some(Source::Token));
        assert_eq!(Source::of("api:ok:GET /nodes/{id}"), Some(Source::Token));
        assert_eq!(Source::of("api:refused:closed"), Some(Source::Token));
        assert_eq!(Source::of(API_CALLS), Some(Source::Token));
        assert_eq!(Source::of("page:from_the_future"), None);
        assert_eq!(Source::of("what someone typed"), None);
    }

    #[test]
    fn weeks_start_on_monday_and_none_is_left_out() {
        // 2026-12-21 is a Monday.
        assert_eq!(monday_of(day(21)), day(21));
        assert_eq!(monday_of(day(27)), day(21));
        assert_eq!(monday_of(day(20)), day(14));
        assert_eq!(window_start(day(22), 7), day(16));
        assert_eq!(window_start(day(22), 1), day(22));
        assert_eq!(window_start(day(22), 0), day(22));
        let daily = [
            on(8, "action:note_added", 3),
            on(9, "action:task_done", 2),
            on(9, "token_action:note_added", 10),
            // Not actions: a page and a call compare nothing.
            on(9, "page:node", 50),
            on(9, API_CALLS, 400),
            // The week of the 14th has nothing at all.
            on(22, "token_action:task_done", 4),
            on(22, "action:from_the_future", 9),
            // Before the window: not in it.
            on(1, "action:note_added", 99),
        ];
        // 15 days ending Tuesday the 22nd: the 8th to the 22nd.
        let weeks = weekly_actions(&daily, day(22), 15);
        assert_eq!(
            weeks,
            vec![
                Week {
                    start: day(7),
                    in_app: 5,
                    with_token: 10
                },
                Week {
                    start: day(14),
                    in_app: 0,
                    with_token: 0
                },
                Week {
                    start: day(21),
                    in_app: 0,
                    with_token: 4
                },
            ]
        );
    }

    #[test]
    fn the_rhythm_has_every_day_and_says_who_was_there() {
        let daily = [
            on(20, "page:my_day", 2),
            on(21, API_CALLS, 220),
            on(22, "page:my_day", 1),
            on(22, "token_action:note_added", 1),
            on(22, "unknown", 5),
            on(19, "page:node", 0),
        ];
        let r = rhythm(&daily, day(22), 4);
        let said: Vec<(Date, bool, bool)> = r.iter().map(|d| (d.day, d.app, d.token)).collect();
        assert_eq!(
            said,
            vec![
                (day(19), false, false),
                (day(20), true, false),
                (day(21), false, true),
                (day(22), true, true),
            ]
        );
        // A longer window shows its newest days only.
        let long = rhythm(&daily, day(22), 365);
        assert_eq!(i32::try_from(long.len()).unwrap(), RHYTHM_DAYS);
        assert_eq!(long.last().map(|d| d.day), Some(day(22)));
    }

    #[test]
    fn every_action_is_in_one_feature_and_nothing_is_in_two() {
        for a in Action::ALL {
            let n = FEATURES.iter().filter(|f| f.actions.contains(a)).count();
            assert_eq!(n, 1, "{a:?}");
        }
        for p in Page::ALL {
            let n = FEATURES.iter().filter(|f| f.pages.contains(p)).count();
            assert!(n <= 1, "{p:?}");
        }
        for f in FEATURES {
            assert!(!f.pages.is_empty() || !f.actions.is_empty(), "{}", f.name);
        }
        // In the order the report shows them: by purpose.
        let purposes: Vec<Purpose> = FEATURES.iter().map(|f| f.purpose).collect();
        let mut sorted = purposes.clone();
        sorted.sort();
        assert_eq!(purposes, sorted);
        for p in Purpose::ALL {
            assert!(FEATURES.iter().any(|f| f.purpose == p), "{p:?}");
        }
    }

    #[test]
    fn a_features_use_is_its_pages_and_actions_from_both_sides() {
        let daily = [
            on(1, "page:notes", 2),
            on(1, "action:note_added", 1),
            on(5, "token_action:note_added", 40),
            on(5, "token_action:note_added", 2),
            on(20, "page:review", 1),
            on(22, "action:palette_opened", 3),
            on(22, API_CALLS, 100),
        ];
        let used = feature_use(&daily);
        assert_eq!(used.len(), FEATURES.len());
        let of = |name: &str| *used.iter().find(|u| u.feature.name == name).unwrap();
        let notes = of("Notes");
        assert_eq!(
            (notes.in_app, notes.with_token, notes.days_used),
            (3, Some(42), 2)
        );
        assert_eq!(notes.last_used, Some(day(5)));
        let today = ymd(2027, 1, 4).unwrap();
        assert!(notes.is_quiet(today), "30 days since the 5th");
        assert!(!notes.is_quiet(ymd(2027, 1, 3).unwrap()));
        assert_eq!(notes.last_used_words(day(5)), "today");
        assert_eq!(notes.last_used_words(day(6)), "yesterday");
        assert_eq!(notes.last_used_words(day(22)), "17 days ago");
        // A page only: no token route does anything of it.
        let review = of("Weekly review");
        assert_eq!((review.in_app, review.with_token), (1, None));
        assert_eq!(of("Command palette").with_token, None);
        // Open to tokens and not used by one: a zero.
        assert_eq!(of("Debrief").with_token, Some(0));
        let never = of("Graph");
        assert_eq!(
            (never.in_app, never.last_used, never.days_used),
            (0, None, 0)
        );
        assert!(never.is_quiet(day(22)));
        assert_eq!(never.last_used_words(day(22)), "not in this window");
    }

    #[test]
    fn an_axis_ends_on_a_round_number() {
        for (max, top) in [
            (0, 1),
            (1, 1),
            (2, 2),
            (3, 5),
            (5, 5),
            (6, 10),
            (47, 50),
            (51, 100),
            (220, 500),
            (8845, 10_000),
        ] {
            assert_eq!(axis_top(max), top, "{max}");
        }
        assert_eq!(axis_top(i64::MAX), i64::MAX);
        assert!(is_monday(day(21)));
        assert!(!is_monday(day(22)));
    }

    #[test]
    fn a_day_count_is_a_day_a_name_and_a_number() {
        let json = serde_json::to_value(on(22, "page:node", 3)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"day": "2026-12-22", "name": "page:node", "count": 3})
        );
    }
}
