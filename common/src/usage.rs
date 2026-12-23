//! Anonymous usage counters (2026-12-05, owner decision).
//!
//! The app counts, per day, how often each page is opened, which page leads
//! to which, and a short list of actions. Nothing else: no account, no time
//! of day, no id, no title, no typed text. The names are a closed list
//! ([`Page`], [`Action`]); the API stores only names it knows and drops the
//! rest, so a tab from an older or newer release never fails.
//!
//! The browser sends a [`UsageBatch`] about once a minute; the API folds it
//! with [`tally`] and adds it to the day's rows. An admin reads the totals
//! as a [`UsageReport`].
//!
//! On an installation with one person the daily counts are that person's.
//! They say how often a page was opened on a day, never what was on it.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// A page of the app, by its route, never by a real path: `/nodes/:id` is
/// [`Page::Node`] whichever node it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    MyDay,
    Captures,
    Calendar,
    Dashboard,
    Graph,
    Search,
    Nodes,
    NodeNew,
    Node,
    NodeEdit,
    PrepSheet,
    Tags,
    Notes,
    NoteTrash,
    People,
    Person,
    Companies,
    Company,
    Events,
    Review,
    Templates,
    DataHealth,
    Vaults,
    Webhooks,
    AdminUsers,
    AdminPermissions,
    AdminBackup,
    AdminPerformance,
    AdminUsage,
    Tokens,
    Other,
}

wire_enum!(Page {
    MyDay => "my_day",
    Captures => "captures",
    Calendar => "calendar",
    Dashboard => "dashboard",
    Graph => "graph",
    Search => "search",
    Nodes => "nodes",
    NodeNew => "node_new",
    Node => "node",
    NodeEdit => "node_edit",
    PrepSheet => "prep_sheet",
    Tags => "tags",
    Notes => "notes",
    NoteTrash => "note_trash",
    People => "people",
    Person => "person",
    Companies => "companies",
    Company => "company",
    Events => "events",
    Review => "review",
    Templates => "templates",
    DataHealth => "data_health",
    Vaults => "vaults",
    Webhooks => "webhooks",
    AdminUsers => "admin_users",
    AdminPermissions => "admin_permissions",
    AdminBackup => "admin_backup",
    AdminPerformance => "admin_performance",
    AdminUsage => "admin_usage",
    Tokens => "tokens",
    Other => "other",
});

impl Page {
    /// The page a path shows. Only the path: a query string or a fragment
    /// must be cut off first ([`Page::of_url_path`] does it). An id in the
    /// path never reaches the result.
    #[must_use]
    pub fn of_path(path: &str) -> Page {
        let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        match parts.as_slice() {
            [] | ["tasks"] | ["tasks", "my-day"] | ["my-day"] => Page::MyDay,
            ["tasks", "captures"] | ["tasks", "inbox"] | ["inbox"] => Page::Captures,
            ["tasks", "calendar"] | ["calendar"] => Page::Calendar,
            ["dashboard"] => Page::Dashboard,
            ["graph"] => Page::Graph,
            ["search"] => Page::Search,
            ["nodes"] => Page::Nodes,
            ["nodes", "new"] => Page::NodeNew,
            ["nodes", _] => Page::Node,
            ["nodes", _, "edit"] => Page::NodeEdit,
            ["nodes", _, "prep"] => Page::PrepSheet,
            ["tags"] => Page::Tags,
            ["notes"] => Page::Notes,
            ["notes", "trash"] => Page::NoteTrash,
            ["people"] => Page::People,
            ["people", _] => Page::Person,
            ["companies"] => Page::Companies,
            ["companies", _] => Page::Company,
            ["events"] => Page::Events,
            ["review"] => Page::Review,
            ["vaults"] => Page::Vaults,
            ["templates"] => Page::Templates,
            ["data-health"] => Page::DataHealth,
            ["webhooks"] => Page::Webhooks,
            ["admin"] | ["admin", "users"] => Page::AdminUsers,
            ["admin", "permissions"] => Page::AdminPermissions,
            ["admin", "backup"] => Page::AdminBackup,
            ["admin", "performance"] => Page::AdminPerformance,
            ["admin", "usage"] => Page::AdminUsage,
            ["tokens"] => Page::Tokens,
            _ => Page::Other,
        }
    }

    /// [`Page::of_path`] of a URL's path part, with any `?…` or `#…` cut.
    #[must_use]
    pub fn of_url_path(url_path: &str) -> Page {
        let end = url_path.find(['?', '#']).unwrap_or(url_path.len());
        Page::of_path(url_path.get(..end).unwrap_or(""))
    }
}

/// Something a person did, counted where the app does it, once per success.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    NodeCreated,
    NodeSaved,
    NoteAdded,
    TaskAdded,
    TaskDone,
    TaskPlannedToday,
    CaptureAdded,
    EventAdded,
    PersonAdded,
    FocusAdded,
    /// A Project declared parked (with or without a handover note).
    ProjectParked,
    /// A debrief saved for a call.
    Debriefed,
    /// A Waiting task given a party or a day.
    WaitingOnSet,
    /// A task marked "Decision needed".
    DecisionMarked,
    PaletteOpened,
    PaletteCommand,
    Shortcut,
}

wire_enum!(Action {
    NodeCreated => "node_created",
    NodeSaved => "node_saved",
    NoteAdded => "note_added",
    TaskAdded => "task_added",
    TaskDone => "task_done",
    TaskPlannedToday => "task_planned_today",
    CaptureAdded => "capture_added",
    EventAdded => "event_added",
    PersonAdded => "person_added",
    FocusAdded => "focus_added",
    ProjectParked => "project_parked",
    Debriefed => "debriefed",
    WaitingOnSet => "waiting_on_set",
    DecisionMarked => "decision_marked",
    PaletteOpened => "palette_opened",
    PaletteCommand => "palette_command",
    Shortcut => "shortcut",
});

impl Action {
    /// What a task update is, by what it asks for: the one reading, for
    /// the app's own count and for a token's ([`Event::ViaToken`]), so the
    /// two can be compared.
    #[must_use]
    pub fn of_task_update(req: &crate::task::UpdateTaskRequest) -> Vec<Action> {
        let mut did = Vec::new();
        if req.status == Some(crate::task::TaskStatus::Done) {
            did.push(Action::TaskDone);
        }
        if matches!(req.focus_date, Some(Some(_))) {
            did.push(Action::TaskPlannedToday);
        }
        if req.decision == Some(true) {
            did.push(Action::DecisionMarked);
        }
        did
    }

    /// What declaring a Project's state is: only parking is counted.
    #[must_use]
    pub fn of_project_state(state: crate::project_state::ProjectState) -> Option<Action> {
        (state == crate::project_state::ProjectState::Parked).then_some(Action::ProjectParked)
    }

    /// The action a successful token call to this route is, where the
    /// route alone says so. `PATCH /tasks/{id}` and the project-state
    /// route depend on what was sent: their handlers count with
    /// [`Action::of_task_update`] and [`Action::of_project_state`].
    /// `pattern` is the matched route, with or without `/api`.
    #[must_use]
    pub fn of_token_route(method: &str, pattern: &str) -> Option<Action> {
        match (method, crate::api_token::bare_pattern(pattern)) {
            ("POST", "/nodes") => Some(Action::NodeCreated),
            ("PUT", "/nodes/{id}") => Some(Action::NodeSaved),
            ("POST", "/nodes/{node_id}/notes" | "/notes") => Some(Action::NoteAdded),
            ("POST", "/nodes/{node_id}/tasks" | "/tasks") => Some(Action::TaskAdded),
            ("POST", "/events") => Some(Action::EventAdded),
            ("POST", "/people") => Some(Action::PersonAdded),
            ("POST", "/nodes/{node_id}/debrief") => Some(Action::Debriefed),
            _ => None,
        }
    }

    /// Whether any token route does this. The rest (a capture, Focus, who
    /// a task waits on, the palette, a shortcut) are the app's alone, and
    /// the report shows no token count for them rather than a zero.
    #[must_use]
    pub fn open_to_tokens(self) -> bool {
        match self {
            Action::NodeCreated
            | Action::NodeSaved
            | Action::NoteAdded
            | Action::TaskAdded
            | Action::TaskDone
            | Action::TaskPlannedToday
            | Action::EventAdded
            | Action::PersonAdded
            | Action::ProjectParked
            | Action::Debriefed
            | Action::DecisionMarked => true,
            Action::CaptureAdded
            | Action::FocusAdded
            | Action::WaitingOnSet
            | Action::PaletteOpened
            | Action::PaletteCommand
            | Action::Shortcut => false,
        }
    }
}

/// How a call made with an API token ended (#470): by its status class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Outcome {
    /// 1xx to 3xx.
    Ok,
    /// 4xx: a missing scope, a stale version, a bad request.
    Refused,
    /// 5xx.
    Failed,
}

impl Outcome {
    /// The outcome of an answer with this status code.
    #[must_use]
    pub fn of_status(status: u16) -> Outcome {
        match status {
            500.. => Outcome::Failed,
            400..=499 => Outcome::Refused,
            _ => Outcome::Ok,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Ok => "ok",
            Outcome::Refused => "refused",
            Outcome::Failed => "failed",
        }
    }

    fn parse(s: &str) -> Option<Outcome> {
        [Outcome::Ok, Outcome::Refused, Outcome::Failed]
            .into_iter()
            .find(|o| o.as_str() == s)
    }
}

/// The route a token called, by its pattern in the token scope table
/// ([`crate::api_token::ROUTES`]), never by its path: `PUT /nodes/{id}`
/// whichever node it saved. A route no scope opens is [`ApiRoute::Closed`]:
/// the router's other patterns are no closed list here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ApiRoute {
    /// An entry of [`crate::api_token::ROUTES`], by its index.
    Listed(usize),
    /// [`crate::api_token::SELF_ROUTE`]: a token reading its own record.
    OwnRecord,
    /// Any route no scope opens, or no route at all.
    Closed,
}

impl ApiRoute {
    /// The route `method` `pattern` stands for. `pattern` is the router's
    /// matched pattern, with or without the `/api` it is nested under: it
    /// is read as the gate reads it ([`crate::api_token::bare_pattern`]).
    #[must_use]
    pub fn of(method: &str, pattern: Option<&str>) -> ApiRoute {
        let Some(pattern) = pattern.map(crate::api_token::bare_pattern) else {
            return ApiRoute::Closed;
        };
        if (method, pattern) == crate::api_token::SELF_ROUTE {
            return ApiRoute::OwnRecord;
        }
        crate::api_token::ROUTES
            .iter()
            .position(|(m, p, _)| *m == method && *p == pattern)
            .map_or(ApiRoute::Closed, ApiRoute::Listed)
    }

    /// `METHOD /pattern`, or `closed`.
    #[must_use]
    pub fn as_string(self) -> String {
        match self {
            ApiRoute::Listed(i) => crate::api_token::ROUTES
                .get(i)
                .map_or_else(|| "closed".to_string(), |(m, p, _)| format!("{m} {p}")),
            ApiRoute::OwnRecord => {
                let (m, p) = crate::api_token::SELF_ROUTE;
                format!("{m} {p}")
            }
            ApiRoute::Closed => "closed".to_string(),
        }
    }

    fn parse(s: &str) -> Option<ApiRoute> {
        if s == "closed" {
            return Some(ApiRoute::Closed);
        }
        let (m, p) = s.split_once(' ')?;
        match ApiRoute::of(m, Some(p)) {
            ApiRoute::Closed => None,
            r => Some(r),
        }
    }
}

/// One counted name: a page opened, an action done, or a call made with
/// an API token (#470).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Event {
    Visit(Page),
    Did(Action),
    /// Counted by the API itself, never read from a browser's batch
    /// ([`tally`] drops it).
    Api(ApiRoute, Outcome),
    /// An [`Action`] done with an API token (2026-12-21): the same closed
    /// list as the app's, so the two counts of one action can be set side
    /// by side. Counted by the API on success, never read from a browser.
    ViaToken(Action),
}

impl Event {
    /// The stored name: `page:<page>`, `action:<action>`,
    /// `api:<outcome>:<route>` or `token_action:<action>`.
    #[must_use]
    pub fn name(&self) -> String {
        match self {
            Event::Visit(p) => format!("page:{}", p.as_str()),
            Event::Did(a) => format!("action:{}", a.as_str()),
            Event::Api(r, o) => format!("api:{}:{}", o.as_str(), r.as_string()),
            Event::ViaToken(a) => format!("token_action:{}", a.as_str()),
        }
    }

    /// The event a stored name stands for; `None` for anything unknown.
    #[must_use]
    pub fn parse(name: &str) -> Option<Event> {
        if let Some(p) = name.strip_prefix("page:") {
            Page::parse(p).map(Event::Visit)
        } else if let Some(a) = name.strip_prefix("action:") {
            Action::parse(a).map(Event::Did)
        } else if let Some(a) = name.strip_prefix("token_action:") {
            Action::parse(a).map(Event::ViaToken)
        } else if let Some(rest) = name.strip_prefix("api:") {
            let (o, r) = rest.split_once(':')?;
            Some(Event::Api(ApiRoute::parse(r)?, Outcome::parse(o)?))
        } else {
            None
        }
    }
}

/// At most this many entries per list in one batch; the rest are dropped.
pub const MAX_ENTRIES: usize = 100;
/// One entry counts at most this many times; a larger count is cut to it.
pub const MAX_COUNT: u32 = 1_000;
/// The largest request body the API reads for a batch, in bytes.
pub const MAX_BODY_BYTES: usize = 16 * 1024;
/// Days of counts kept; the daily sweep deletes older days.
pub const KEPT_DAYS: i32 = 400;
/// Transitions the report lists, most frequent first.
pub const REPORT_PATHS: usize = 50;

/// One name and how often, as the browser sends it. A string, not an enum,
/// so a name this release doesn't know is dropped rather than refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NameCount {
    pub name: String,
    pub count: u32,
}

/// One page leading to another, and how often.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PathCount {
    pub from: String,
    pub to: String,
    pub count: u32,
}

/// What the browser sends: `POST /api/usage`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UsageBatch {
    #[serde(default)]
    pub events: Vec<NameCount>,
    #[serde(default)]
    pub paths: Vec<PathCount>,
}

impl UsageBatch {
    /// Nothing to send.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.events.is_empty() && self.paths.is_empty()
    }
}

/// A batch as the API stores it: known names only, each once, counts cut to
/// [`MAX_COUNT`], in a fixed order (rows are locked in that order).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tally {
    pub events: Vec<(Event, u32)>,
    pub paths: Vec<(Page, Page, u32)>,
}

impl Tally {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.events.is_empty() && self.paths.is_empty()
    }
}

/// Fold a batch: drop unknown names, zero counts, a page "leading" to
/// itself and anything past [`MAX_ENTRIES`]; add up repeats; cut each total
/// to [`MAX_COUNT`].
#[must_use]
pub fn tally(batch: &UsageBatch) -> Tally {
    use std::collections::BTreeMap;
    let mut events: BTreeMap<Event, u32> = BTreeMap::new();
    for nc in batch.events.iter().take(MAX_ENTRIES) {
        // An API call is counted by the API, never by what a browser says.
        if let (Some(e @ (Event::Visit(_) | Event::Did(_))), true) =
            (Event::parse(&nc.name), nc.count > 0)
        {
            let slot = events.entry(e).or_default();
            *slot = slot.saturating_add(nc.count).min(MAX_COUNT);
        }
    }
    let mut paths: BTreeMap<(Page, Page), u32> = BTreeMap::new();
    for pc in batch.paths.iter().take(MAX_ENTRIES) {
        if let (Some(f), Some(t)) = (Page::parse(&pc.from), Page::parse(&pc.to))
            && f != t
            && pc.count > 0
        {
            let slot = paths.entry((f, t)).or_default();
            *slot = slot.saturating_add(pc.count).min(MAX_COUNT);
        }
    }
    Tally {
        events: events.into_iter().collect(),
        paths: paths.into_iter().map(|((f, t), c)| (f, t, c)).collect(),
    }
}

/// What the browser has counted and not yet sent. The page it is on is
/// kept across sends, so the first move after a send still has a "from".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recorder {
    events: std::collections::BTreeMap<Event, u32>,
    paths: std::collections::BTreeMap<(Page, Page), u32>,
    current: Option<Page>,
}

impl Recorder {
    /// The app is showing `page`. Staying on a page (another node, a
    /// query) counts nothing; a move counts the page and the step.
    pub fn visit(&mut self, page: Page) {
        if self.current == Some(page) {
            return;
        }
        self.bump(Event::Visit(page));
        if let Some(from) = self.current {
            let slot = self.paths.entry((from, page)).or_default();
            *slot = slot.saturating_add(1).min(MAX_COUNT);
        }
        self.current = Some(page);
    }

    /// `action` was done.
    pub fn did(&mut self, action: Action) {
        self.bump(Event::Did(action));
    }

    fn bump(&mut self, e: Event) {
        let slot = self.events.entry(e).or_default();
        *slot = slot.saturating_add(1).min(MAX_COUNT);
    }

    /// Everything counted since the last take, as a batch to send.
    pub fn take(&mut self) -> UsageBatch {
        let events = std::mem::take(&mut self.events);
        let paths = std::mem::take(&mut self.paths);
        UsageBatch {
            events: events
                .into_iter()
                .take(MAX_ENTRIES)
                .map(|(e, count)| NameCount {
                    name: e.name(),
                    count,
                })
                .collect(),
            paths: paths
                .into_iter()
                .take(MAX_ENTRIES)
                .map(|((f, t), count)| PathCount {
                    from: f.as_str().to_string(),
                    to: t.as_str().to_string(),
                    count,
                })
                .collect(),
        }
    }
}

/// One name's totals in the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct EventTotal {
    pub name: String,
    /// Over the report's whole window.
    pub total: i64,
    /// The last 7 days, today included.
    pub last_7: i64,
    /// Days of the window on which it was counted at all.
    pub days_used: i64,
}

/// One transition's total over the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PathTotal {
    pub from: String,
    pub to: String,
    pub total: i64,
}

/// `GET /api/admin/usage?days=N`: the counts of the last `days` days.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UsageReport {
    pub days: i32,
    /// Days in the window that have any count.
    pub days_recorded: i64,
    /// The largest total first.
    pub events: Vec<EventTotal>,
    /// The most frequent first, at most [`REPORT_PATHS`].
    pub paths: Vec<PathTotal>,
    /// The database's day the window ends on: the report's "today"
    /// (2026-12-21). `None` from a release before it.
    #[serde(default)]
    #[schema(value_type = Option<String>, format = Date)]
    pub today: Option<crate::when::Date>,
    /// The window day by day, for the report over time
    /// ([`crate::usage_report`]): each name's count on each day it has
    /// one, with a day's token calls summed under
    /// [`crate::usage_report::API_CALLS`]. By day, then name.
    #[serde(default)]
    pub daily: Vec<crate::usage_report::DayCount>,
}

/// The API's own count of calls made with tokens (#470) and of what they
/// did, between two writes to the database. Each key at most
/// [`MAX_COUNT`] a minute, like a browser's batch; it holds at most one
/// entry per route and outcome, and one per action.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApiCounter {
    calls: std::collections::BTreeMap<(ApiRoute, Outcome), u32>,
    actions: std::collections::BTreeMap<Action, u32>,
}

impl ApiCounter {
    /// A call to `route` answered with `status`.
    pub fn count(&mut self, route: ApiRoute, status: u16) {
        let slot = self
            .calls
            .entry((route, Outcome::of_status(status)))
            .or_default();
        *slot = slot.saturating_add(1).min(MAX_COUNT);
    }

    /// A token did `action` (the call succeeded).
    pub fn did(&mut self, action: Action) {
        let slot = self.actions.entry(action).or_default();
        *slot = slot.saturating_add(1).min(MAX_COUNT);
    }

    /// Everything counted since the last take, as a tally to store: the
    /// calls, then the actions, which is [`Event`]'s own order.
    pub fn take(&mut self) -> Tally {
        Tally {
            events: std::mem::take(&mut self.calls)
                .into_iter()
                .map(|((r, o), c)| (Event::Api(r, o), c))
                .chain(
                    std::mem::take(&mut self.actions)
                        .into_iter()
                        .map(|(a, c)| (Event::ViaToken(a), c)),
                )
                .collect(),
            paths: Vec::new(),
        }
    }
}

/// The window a report asks for, held to 1..=[`KEPT_DAYS`]; 90 by default.
#[must_use]
pub fn report_days(asked: Option<i32>) -> i32 {
    asked.unwrap_or(90).clamp(1, KEPT_DAYS)
}

/// What the Usage page shows for a name: "Opened Node" or "Did note added".
#[must_use]
pub fn label(name: &str) -> String {
    match Event::parse(name) {
        Some(Event::Visit(p)) => format!("Opened {}", page_label(p)),
        Some(Event::Did(a)) => a.as_str().replace('_', " "),
        Some(Event::Api(r, o)) => format!("{} ({})", r.as_string(), o.as_str()),
        Some(Event::ViaToken(a)) => format!("{} (with a token)", a.as_str().replace('_', " ")),
        None => name.to_string(),
    }
}

/// One count of an action in the report's window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub total: i64,
    pub last_7: i64,
    pub days_used: i64,
}

/// One action, as often as it was done in the app and with a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionRow {
    pub action: Action,
    pub in_app: Counts,
    /// `None` where no token route does this ([`Action::open_to_tokens`]):
    /// there is nothing to compare, which a zero would not say.
    pub with_token: Option<Counts>,
}

/// The report's actions, the app's count beside the tokens' for each: the
/// largest sum first, then the list's own order. An action counted by
/// neither is left out, and so is a name this release doesn't know.
#[must_use]
pub fn actions_side_by_side(events: &[EventTotal]) -> Vec<ActionRow> {
    let counts = |wanted: Event| {
        events
            .iter()
            .find(|e| Event::parse(&e.name) == Some(wanted))
            .map_or_else(Counts::default, |e| Counts {
                total: e.total,
                last_7: e.last_7,
                days_used: e.days_used,
            })
    };
    let mut rows: Vec<ActionRow> = Action::ALL
        .iter()
        .map(|a| ActionRow {
            action: *a,
            in_app: counts(Event::Did(*a)),
            with_token: a.open_to_tokens().then(|| counts(Event::ViaToken(*a))),
        })
        .filter(|r| r.sum() > 0)
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.sum()));
    rows
}

impl ActionRow {
    fn sum(&self) -> i64 {
        self.in_app
            .total
            .saturating_add(self.with_token.map_or(0, |c| c.total))
    }
}

/// A page's name in words.
#[must_use]
pub fn page_label(p: Page) -> String {
    let s = p.as_str().replace('_', " ");
    let mut c = s.chars();
    match c.next() {
        Some(first) => first.to_uppercase().chain(c).collect(),
        None => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_reads_back_as_itself() {
        for p in Page::ALL {
            assert_eq!(
                Event::parse(&Event::Visit(*p).name()),
                Some(Event::Visit(*p))
            );
            let json = serde_json::to_string(p).unwrap();
            assert_eq!(json, format!("\"{}\"", p.as_str()));
        }
        for a in Action::ALL {
            assert_eq!(Event::parse(&Event::Did(*a).name()), Some(Event::Did(*a)));
            let json = serde_json::to_string(a).unwrap();
            assert_eq!(json, format!("\"{}\"", a.as_str()));
        }
    }

    #[test]
    fn a_name_fits_the_column() {
        // migrations/067: event TEXT CHECK (length(event) <= 64), pages <= 32.
        for p in Page::ALL {
            assert!(p.as_str().len() <= 32);
            assert!(Event::Visit(*p).name().len() <= 64);
        }
        for a in Action::ALL {
            assert!(Event::Did(*a).name().len() <= 64);
        }
    }

    #[test]
    fn a_path_is_its_route_never_its_id() {
        let id = "7c9e6679-7425-40de-944b-e07fc1f90ae7";
        assert_eq!(Page::of_path("/"), Page::MyDay);
        assert_eq!(Page::of_path("/tasks/my-day"), Page::MyDay);
        assert_eq!(Page::of_path("/tasks/inbox"), Page::Captures);
        assert_eq!(Page::of_path(&format!("/nodes/{id}")), Page::Node);
        assert_eq!(Page::of_path(&format!("/nodes/{id}/edit")), Page::NodeEdit);
        assert_eq!(Page::of_path("/nodes/new"), Page::NodeNew);
        assert_eq!(Page::of_path(&format!("/people/{id}")), Page::Person);
        assert_eq!(Page::of_path(&format!("/companies/{id}")), Page::Company);
        assert_eq!(Page::of_path(&format!("/nodes/{id}/prep")), Page::PrepSheet);
        assert_eq!(Page::of_path("/review"), Page::Review);
        assert_eq!(Page::of_path("/vaults"), Page::Vaults);
        assert_eq!(Page::of_path("/admin"), Page::AdminUsers);
        assert_eq!(Page::of_path("/admin/usage"), Page::AdminUsage);
        assert_eq!(Page::of_path("/nodes/a/b/c"), Page::Other);
        assert_eq!(Page::of_path("/something-else"), Page::Other);
        assert_eq!(
            Page::of_url_path("/search?q=secret#frag"),
            Page::Search,
            "the query never matters"
        );
        assert_eq!(Page::of_url_path("/?capture=1#shared=x"), Page::MyDay);
    }

    #[test]
    fn a_batch_keeps_known_names_once_and_drops_the_rest() {
        let batch = UsageBatch {
            events: vec![
                NameCount {
                    name: "page:node".into(),
                    count: 2,
                },
                NameCount {
                    name: "action:note_added".into(),
                    count: 1,
                },
                NameCount {
                    name: "page:node".into(),
                    count: 3,
                },
                NameCount {
                    name: "page:from_the_future".into(),
                    count: 9,
                },
                NameCount {
                    name: "my title".into(),
                    count: 1,
                },
                NameCount {
                    name: "action:task_done".into(),
                    count: 0,
                },
            ],
            paths: vec![
                PathCount {
                    from: "my_day".into(),
                    to: "node".into(),
                    count: 1,
                },
                PathCount {
                    from: "my_day".into(),
                    to: "node".into(),
                    count: 1,
                },
                PathCount {
                    from: "node".into(),
                    to: "node".into(),
                    count: 4,
                },
                PathCount {
                    from: "node".into(),
                    to: "nowhere".into(),
                    count: 1,
                },
            ],
        };
        let t = tally(&batch);
        assert_eq!(
            t.events,
            vec![
                (Event::Visit(Page::Node), 5),
                (Event::Did(Action::NoteAdded), 1),
            ]
        );
        assert_eq!(t.paths, vec![(Page::MyDay, Page::Node, 2)]);
    }

    #[test]
    fn a_batch_is_bounded() {
        let batch = UsageBatch {
            events: (0..MAX_ENTRIES + 50)
                .map(|_| NameCount {
                    name: "page:graph".into(),
                    count: u32::MAX,
                })
                .collect(),
            paths: vec![],
        };
        assert_eq!(
            tally(&batch).events,
            vec![(Event::Visit(Page::Graph), MAX_COUNT)]
        );
        let mut events: Vec<NameCount> = (0..MAX_ENTRIES)
            .map(|_| NameCount {
                name: "junk".into(),
                count: 1,
            })
            .collect();
        events.push(NameCount {
            name: "page:graph".into(),
            count: 1,
        });
        assert!(
            tally(&UsageBatch {
                events,
                paths: vec![]
            })
            .is_empty(),
            "past the cap"
        );
    }

    #[test]
    fn the_window_is_held_to_what_is_kept() {
        assert_eq!(report_days(None), 90);
        assert_eq!(report_days(Some(0)), 1);
        assert_eq!(report_days(Some(-5)), 1);
        assert_eq!(report_days(Some(100_000)), KEPT_DAYS);
    }

    #[test]
    fn labels_are_words() {
        assert_eq!(label("page:my_day"), "Opened My day");
        assert_eq!(label("action:note_added"), "note added");
        assert_eq!(label("page:prep_sheet"), "Opened Prep sheet");
        assert_eq!(label("action:project_parked"), "project parked");
        assert_eq!(label("action:debriefed"), "debriefed");
        assert_eq!(label("action:waiting_on_set"), "waiting on set");
        assert_eq!(label("action:decision_marked"), "decision marked");
        assert_eq!(label("weird"), "weird");
    }

    #[test]
    fn the_recorder_counts_moves_not_stays() {
        let mut r = Recorder::default();
        r.visit(Page::MyDay);
        r.visit(Page::Node);
        r.visit(Page::Node); // another node: no new visit, no step
        r.did(Action::NoteAdded);
        r.visit(Page::MyDay);
        let b = r.take();
        let t = tally(&b);
        assert_eq!(
            t.events,
            vec![
                (Event::Visit(Page::MyDay), 2),
                (Event::Visit(Page::Node), 1),
                (Event::Did(Action::NoteAdded), 1),
            ]
        );
        assert_eq!(
            t.paths,
            vec![(Page::MyDay, Page::Node, 1), (Page::Node, Page::MyDay, 1)]
        );
        assert!(r.take().is_empty(), "a take empties it");
        r.visit(Page::Graph);
        assert_eq!(
            tally(&r.take()).paths,
            vec![(Page::MyDay, Page::Graph, 1)],
            "the page it was on survives a send"
        );
    }

    #[test]
    fn every_api_route_reads_back_as_itself_and_fits_the_column() {
        let mut routes: Vec<ApiRoute> = (0..crate::api_token::ROUTES.len())
            .map(ApiRoute::Listed)
            .collect();
        routes.extend([ApiRoute::OwnRecord, ApiRoute::Closed]);
        for r in routes {
            for o in [Outcome::Ok, Outcome::Refused, Outcome::Failed] {
                let e = Event::Api(r, o);
                assert_eq!(Event::parse(&e.name()), Some(e), "{}", e.name());
                assert!(e.name().len() <= 64, "{}", e.name());
            }
        }
    }

    #[test]
    fn an_api_route_is_its_pattern_never_its_path() {
        let id = "7c9e6679-7425-40de-944b-e07fc1f90ae7";
        let save = ApiRoute::of("PUT", Some("/nodes/{id}"));
        assert_eq!(save.as_string(), "PUT /nodes/{id}");
        assert_eq!(
            Event::Api(save, Outcome::Ok).name(),
            "api:ok:PUT /nodes/{id}"
        );
        // A path is no pattern: it is no listed route.
        assert_eq!(
            ApiRoute::of("PUT", Some(&format!("/nodes/{id}"))),
            ApiRoute::Closed
        );
        assert_eq!(
            ApiRoute::of("GET", Some("/tokens/current")),
            ApiRoute::OwnRecord
        );
        // The pattern as production matches it: nested under `/api`
        // (2026-12-21: every call was counted as `closed` without this).
        assert_eq!(ApiRoute::of("PUT", Some("/api/nodes/{id}")), save);
        assert_eq!(ApiRoute::of("PUT", Some("/api/nodes/{id}/")), save);
        assert_eq!(
            ApiRoute::of("GET", Some("/api/tokens/current")),
            ApiRoute::OwnRecord
        );
        assert_eq!(ApiRoute::of("GET", Some("/api/people")), ApiRoute::Closed);
        // A route no scope opens, and no route at all.
        assert_eq!(ApiRoute::of("GET", Some("/people")), ApiRoute::Closed);
        assert_eq!(ApiRoute::of("GET", None), ApiRoute::Closed);
        // Stored names that are not one: a path, a made-up route, no outcome.
        assert_eq!(Event::parse(&format!("api:ok:PUT /nodes/{id}")), None);
        assert_eq!(Event::parse("api:ok:GET /people"), None);
        assert_eq!(Event::parse("api:maybe:closed"), None);
        assert_eq!(Event::parse("api:closed"), None);
    }

    /// The counter and the gate must read a pattern the same way: a route
    /// a token is let through to is never counted as `closed`.
    #[test]
    fn a_route_the_gate_opens_is_never_counted_as_closed() {
        for (method, pattern, scope) in crate::api_token::ROUTES {
            for mounted in [(*pattern).to_string(), format!("/api{pattern}")] {
                assert!(
                    crate::api_token::token_may_call(&[*scope], method, &mounted),
                    "{method} {mounted}"
                );
                let route = ApiRoute::of(method, Some(&mounted));
                assert_eq!(route.as_string(), format!("{method} {pattern}"));
            }
        }
    }

    #[test]
    fn a_token_route_is_the_action_the_app_counts_for_it() {
        let of = |m, p| Action::of_token_route(m, p);
        assert_eq!(of("POST", "/nodes"), Some(Action::NodeCreated));
        assert_eq!(of("PUT", "/api/nodes/{id}"), Some(Action::NodeSaved));
        assert_eq!(
            of("POST", "/nodes/{node_id}/notes"),
            Some(Action::NoteAdded)
        );
        assert_eq!(of("POST", "/notes"), Some(Action::NoteAdded));
        assert_eq!(
            of("POST", "/nodes/{node_id}/tasks"),
            Some(Action::TaskAdded)
        );
        assert_eq!(of("POST", "/tasks"), Some(Action::TaskAdded));
        assert_eq!(of("POST", "/events"), Some(Action::EventAdded));
        assert_eq!(of("POST", "/people"), Some(Action::PersonAdded));
        assert_eq!(
            of("POST", "/api/nodes/{node_id}/debrief"),
            Some(Action::Debriefed)
        );
        // What the request decides is not the route's to say.
        assert_eq!(of("PATCH", "/tasks/{id}"), None);
        assert_eq!(of("PUT", "/nodes/{id}/project-state"), None);
        // A read, and a route no token may call.
        assert_eq!(of("GET", "/nodes/{id}"), None);
        assert_eq!(of("POST", "/captures"), None);
        // Every route that is an action is one a scope opens, and every
        // action a token can do says so.
        for (m, p, _) in crate::api_token::ROUTES {
            if let Some(a) = of(m, p) {
                assert!(a.open_to_tokens(), "{m} {p}");
            }
        }
        for a in Action::ALL {
            let by_route = crate::api_token::ROUTES
                .iter()
                .any(|(m, p, _)| of(m, p) == Some(*a));
            let by_request = matches!(
                a,
                Action::TaskDone
                    | Action::TaskPlannedToday
                    | Action::DecisionMarked
                    | Action::ProjectParked
            );
            assert_eq!(a.open_to_tokens(), by_route || by_request, "{a:?}");
        }
    }

    #[test]
    fn a_task_update_and_a_state_are_the_same_actions_for_the_app_and_a_token() {
        use crate::project_state::ProjectState;
        use crate::task::{TaskStatus, UpdateTaskRequest};
        let none = UpdateTaskRequest::default();
        assert_eq!(Action::of_task_update(&none), vec![]);
        let done = UpdateTaskRequest {
            status: Some(TaskStatus::Done),
            ..Default::default()
        };
        assert_eq!(Action::of_task_update(&done), vec![Action::TaskDone]);
        let all = UpdateTaskRequest {
            status: Some(TaskStatus::Open),
            decision: Some(true),
            focus_date: Some(Some(crate::when::ymd(2026, 12, 21).unwrap())),
            ..Default::default()
        };
        assert_eq!(
            Action::of_task_update(&all),
            vec![Action::TaskPlannedToday, Action::DecisionMarked]
        );
        let cleared = UpdateTaskRequest {
            decision: Some(false),
            focus_date: Some(None),
            ..Default::default()
        };
        assert_eq!(Action::of_task_update(&cleared), vec![]);
        assert_eq!(
            Action::of_project_state(ProjectState::Parked),
            Some(Action::ProjectParked)
        );
        assert_eq!(Action::of_project_state(ProjectState::Active), None);
        assert_eq!(Action::of_project_state(ProjectState::Complete), None);
    }

    #[test]
    fn a_token_action_has_a_name_of_its_own_and_a_browser_cannot_send_it() {
        for a in Action::ALL {
            let e = Event::ViaToken(*a);
            assert_eq!(e.name(), format!("token_action:{}", a.as_str()));
            assert_eq!(Event::parse(&e.name()), Some(e));
            assert!(e.name().len() <= 64);
        }
        assert_eq!(
            label("token_action:note_added"),
            "note added (with a token)"
        );
        let batch = UsageBatch {
            events: vec![NameCount {
                name: "token_action:note_added".into(),
                count: 5,
            }],
            paths: vec![],
        };
        assert!(tally(&batch).is_empty());
        // The API's own counter holds them beside the calls, in the
        // order the rows are locked in.
        let mut c = ApiCounter::default();
        c.did(Action::TaskDone);
        c.did(Action::NoteAdded);
        c.did(Action::NoteAdded);
        c.count(ApiRoute::Closed, 403);
        let events = c.take().events;
        assert_eq!(
            events,
            vec![
                (Event::Api(ApiRoute::Closed, Outcome::Refused), 1),
                (Event::ViaToken(Action::NoteAdded), 2),
                (Event::ViaToken(Action::TaskDone), 1),
            ]
        );
        let mut sorted = events.clone();
        sorted.sort();
        assert_eq!(events, sorted);
        assert!(c.take().is_empty());
    }

    #[test]
    fn the_report_puts_the_app_and_tokens_side_by_side_per_action() {
        let total = |name: &str, total, last_7, days_used| EventTotal {
            name: name.into(),
            total,
            last_7,
            days_used,
        };
        let rows = actions_side_by_side(&[
            total("page:node", 100, 10, 9),
            total("action:note_added", 6, 1, 4),
            total("token_action:note_added", 40, 12, 8),
            total("token_action:task_done", 3, 3, 1),
            total("action:palette_opened", 12, 0, 3),
            total("api:ok:PUT /nodes/{id}", 60, 15, 7),
            total("action:from_the_future", 9, 9, 9),
        ]);
        let said: Vec<(Action, i64, Option<i64>)> = rows
            .iter()
            .map(|r| (r.action, r.in_app.total, r.with_token.map(|c| c.total)))
            .collect();
        assert_eq!(
            said,
            vec![
                (Action::NoteAdded, 6, Some(40)),
                // No token can open the palette: no count, not a zero.
                (Action::PaletteOpened, 12, None),
                (Action::TaskDone, 0, Some(3)),
            ],
            "the largest sum first; an action counted nowhere is left out"
        );
        assert_eq!(rows[0].with_token.map(|c| c.last_7), Some(12));
        assert_eq!(rows[0].in_app.days_used, 4);
    }

    #[test]
    fn a_browser_cannot_count_an_api_call() {
        let batch = UsageBatch {
            events: vec![
                NameCount {
                    name: "api:ok:PUT /nodes/{id}".into(),
                    count: 5,
                },
                NameCount {
                    name: "page:node".into(),
                    count: 1,
                },
            ],
            paths: vec![],
        };
        assert_eq!(tally(&batch).events, vec![(Event::Visit(Page::Node), 1)]);
    }

    #[test]
    fn api_calls_are_counted_by_route_and_outcome() {
        let save = ApiRoute::of("PUT", Some("/nodes/{id}"));
        let mut c = ApiCounter::default();
        c.count(save, 200);
        c.count(save, 204);
        c.count(save, 412);
        c.count(save, 403);
        c.count(save, 500);
        c.count(ApiRoute::Closed, 403);
        assert_eq!(
            c.take().events,
            vec![
                (Event::Api(save, Outcome::Ok), 2),
                (Event::Api(save, Outcome::Refused), 2),
                (Event::Api(save, Outcome::Failed), 1),
                (Event::Api(ApiRoute::Closed, Outcome::Refused), 1),
            ]
        );
        assert!(c.take().is_empty());
        for _ in 0..(MAX_COUNT + 5) {
            c.count(save, 200);
        }
        assert_eq!(
            c.take().events,
            vec![(Event::Api(save, Outcome::Ok), MAX_COUNT)]
        );
        assert_eq!(
            label("api:refused:PUT /nodes/{id}"),
            "PUT /nodes/{id} (refused)"
        );
    }
}
