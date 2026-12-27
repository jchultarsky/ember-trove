use crate::when::{Date, Strf, Timestamp};
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::id::{NodeId, TaskId};
use crate::project_state::{ProjectState, lets_tasks_ask};

/// A Task's lifecycle (ONTOLOGY §9.3): Open, Waiting, Done or Cancelled.
///
/// There was an `in_progress` until S5a (#314); it became Open (owner
/// decision, 2026-10-30). The database keeps it out with a CHECK.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    /// Reads `"in_progress"` too: a backup made before S5a still restores,
    /// and a client that sends the old word is not refused. It is never
    /// written, and [`TaskStatus::parse`] (the database's words) rejects it.
    #[serde(alias = "in_progress")]
    Open,
    /// On someone or something else. What it waits on is in the task's text.
    Waiting,
    /// Completed. Carries the completion date ([`Task::completed_at`]).
    Done,
    /// Something prevented it, for good. No completion date.
    Cancelled,
}

wire_enum!(TaskStatus {
    Open => "open",
    Waiting => "waiting",
    Done => "done",
    Cancelled => "cancelled",
});

impl TaskStatus {
    /// The states a person sets by hand, in the task editor's picker
    /// (owner decision, 2026-11-13). Done is not among them: it is the
    /// checkbox, which also stamps the completion date's day in My Day.
    pub const PICKABLE: [Self; 3] = [Self::Open, Self::Waiting, Self::Cancelled];

    /// Whether its person can act on the task now: Open only. A Waiting
    /// task is on someone or something else, so My Day doesn't carry it
    /// over or list it as overdue (owner decision, 2026-11-13); it stays
    /// in the backlog and on its Project.
    #[must_use]
    pub fn is_actionable(&self) -> bool {
        matches!(self, TaskStatus::Open)
    }

    /// The user-facing name, for every badge and picker.
    pub fn label(&self) -> &'static str {
        match self {
            TaskStatus::Open => "Open",
            TaskStatus::Waiting => "Waiting",
            TaskStatus::Done => "Done",
            TaskStatus::Cancelled => "Cancelled",
        }
    }

    /// `true` for terminal statuses (Done, Cancelled) — the ones a task
    /// checkbox renders as ticked.
    pub fn is_terminal(&self) -> bool {
        matches!(self, TaskStatus::Done | TaskStatus::Cancelled)
    }

    /// The status a done-toggle (checkbox click, My Day `Space`) moves to:
    /// a ticked task reopens, anything else completes. Every task list
    /// shares this rule so a Cancelled task behaves the same everywhere.
    pub fn toggled(&self) -> TaskStatus {
        if self.is_terminal() {
            TaskStatus::Open
        } else {
            TaskStatus::Done
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskPriority {
    Low,
    Medium,
    High,
}

wire_enum!(TaskPriority {
    Low => "low",
    Medium => "medium",
    High => "high",
});

impl TaskPriority {
    /// The user-facing name. `ALL` + `label` is the single option list that
    /// every priority control renders (#132; it used to be written out in
    /// each editor and the add-task form).
    pub fn label(&self) -> &'static str {
        match self {
            TaskPriority::Low => "Low",
            TaskPriority::Medium => "Medium",
            TaskPriority::High => "High",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Task {
    pub id: TaskId,
    /// The task's Project (ONTOLOGY §9.3: exactly one). The database
    /// requires it (migration 054). An archive may still hold a task
    /// without one: that is a [`crate::backup::BackupTask`], never this.
    pub node_id: NodeId,
    pub owner_id: String,
    pub title: String,
    pub status: TaskStatus,
    pub priority: TaskPriority,
    /// Non-null when this task is in the user's My Day for that date.
    pub focus_date: Option<Date>,
    pub due_date: Option<Date>,
    /// Manual ordering within My Day (0 = default, higher = later in list).
    pub sort_order: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// When the task became Done (§9.3); cleared when it is reopened.
    /// `None` for every other state, and for a task completed before S5a:
    /// that date was never recorded, and is not made up.
    #[serde(default)]
    pub completed_at: Option<Timestamp>,
    /// Since when the task has asked its person for a decision (#467):
    /// set only on an Open task, stamped with the setter's own today, and
    /// cleared by the statement that takes the task out of Open
    /// (`DECISION_AFTER` in repo/task.rs; migration 081's CHECK). `None`
    /// from an answer of a release before it.
    #[serde(default)]
    pub decision_since: Option<Date>,
}

/// Past its due date and still to do. Done and Cancelled are never
/// overdue. The one rule for every badge and list (#281, 3.5: it was
/// written three times in the UI, and one copy read the status only once,
/// so its badge stayed red after the task was ticked).
#[must_use]
pub fn is_overdue(status: &TaskStatus, due: Option<Date>, today: Date) -> bool {
    !status.is_terminal() && due.is_some_and(|d| d < today)
}

impl Task {
    /// See [`is_overdue`].
    #[must_use]
    pub fn is_overdue(&self, today: Date) -> bool {
        is_overdue(&self.status, self.due_date, today)
    }

    /// Whether the task may ask for its person's attention now: it can be
    /// acted on ([`TaskStatus::is_actionable`], Open only) **and** its
    /// Project is not set aside or closed
    /// (`project_state::lets_tasks_ask`; S6a, owner decision 2026-11-13).
    /// `project` is the state of the task's Project, `None` for a task on
    /// a node that is not a Project (older data).
    ///
    /// The one rule behind My Day's carry-over and its Overdue zone. Both
    /// take the project's state as a required argument, so no caller can
    /// decide without it: a task that one place counted out of Today and
    /// another out of the Backlog would be in neither.
    #[must_use]
    pub fn asks_for_attention(&self, project: Option<ProjectState>) -> bool {
        self.status.is_actionable() && lets_tasks_ask(project)
    }

    /// Whether the task is in `today`'s My Day, by the server's
    /// carry-forward rule (`list_my_day`): focused on `today` exactly, or
    /// focused on an earlier day and still asking for attention
    /// ([`Task::asks_for_attention`]). A task that is done, cancelled or
    /// waiting doesn't carry over (waiting since S5a), nor does one whose
    /// Project is parked or closed (S6a). A task its person put in today's
    /// list stays there whatever its state or its project's.
    #[must_use]
    pub fn in_my_day(&self, today: Date, project: Option<ProjectState>) -> bool {
        match self.focus_date {
            Some(d) if d == today => true,
            Some(d) if d < today => self.asks_for_attention(project),
            _ => false,
        }
    }

    /// Whether My Day lists the task under Overdue: past its due date and
    /// asking for attention. A Waiting task past its due date, or one on a
    /// parked project, keeps the red date on its row ([`is_overdue`] is
    /// the fact), but is not put in front of its person as something to do
    /// now.
    #[must_use]
    pub fn in_overdue_zone(&self, today: Date, project: Option<ProjectState>) -> bool {
        self.asks_for_attention(project) && self.is_overdue(today)
    }

    /// Whether My Day pins the task under Decisions (#467): it carries
    /// the decision flag **and** asks for attention now
    /// ([`Task::asks_for_attention`]; owner decision 2026-12-13: a parked
    /// or closed Project's decision is not pinned, and the flag stays).
    /// A task pinned there is in no other zone of My Day.
    #[must_use]
    pub fn asks_for_decision(&self, project: Option<ProjectState>) -> bool {
        self.decision_since.is_some() && self.asks_for_attention(project)
    }
}

/// Lightweight task summary attached to a project in the dashboard.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TaskCounts {
    pub open: u32,
    pub waiting: u32,
    pub done: u32,
    pub cancelled: u32,
}

/// A task enriched with its parent node's title, returned by the My Day endpoint.
/// The feeds leave out a task whose node the caller can no longer see
/// (2026-11-10), so `node_title` is set on every row they return; it stays
/// an `Option` so a row without one can only read as "unavailable" (#230).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MyDayTask {
    #[serde(flatten)]
    pub task: Task,
    pub node_title: Option<String>,
    /// The declared state of the task's Project (S6a), from the same
    /// visibility-scoped read as `node_title`: `None` for a task on a node
    /// that is not a Project (older data). A task on a node its reader
    /// can't see is not in the feeds at all, so this says nothing about a
    /// hidden node.
    #[serde(default)]
    pub project_state: Option<ProjectState>,
    /// How many tasks this one still waits for (S5d): its prerequisites
    /// that are live, on a node this reader can view, and not Done
    /// (`task_dependency::holds_back`). 0 from an answer cached before
    /// the count existed.
    #[serde(default)]
    pub blocked_by: u32,
    /// The people its title mentions, as this reader may know them
    /// (#426; `repo::mention::for_tasks`). Per reader, so never on
    /// [`Task`]. Empty from an answer of a release before it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<crate::mention::MentionName>,
    /// Who a Waiting task waits on and since when, as this reader is
    /// told (#455; `repo::task_waiting::for_tasks`). Per reader, so never
    /// on [`Task`]. `None` when the task is not Waiting or has no day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<crate::task_waiting::Waiting>,
}

/// A task in its node's list, for one reader (S5d): the task, and how
/// many tasks it still waits for.
///
/// A wrapper, not a field of [`Task`]: the count is worked out per reader
/// and never stored, and a `Task` is also what a write answers with and
/// what a backup reads, where there is no reader.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ListedTask {
    #[serde(flatten)]
    pub task: Task,
    /// See [`MyDayTask::blocked_by`].
    #[serde(default)]
    pub blocked_by: u32,
    /// See [`MyDayTask::mentions`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<crate::mention::MentionName>,
    /// See [`MyDayTask::waiting`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<crate::task_waiting::Waiting>,
}

impl std::ops::Deref for ListedTask {
    type Target = Task;
    fn deref(&self) -> &Task {
        &self.task
    }
}

impl MyDayTask {
    /// [`Task::in_my_day`], with this task's own project.
    #[must_use]
    pub fn in_my_day(&self, today: Date) -> bool {
        self.task.in_my_day(today, self.project_state)
    }

    /// [`Task::in_overdue_zone`], with this task's own project.
    #[must_use]
    pub fn in_overdue_zone(&self, today: Date) -> bool {
        self.task.in_overdue_zone(today, self.project_state)
    }

    /// [`Task::asks_for_decision`], with this task's own project.
    #[must_use]
    pub fn asks_for_decision(&self) -> bool {
        self.task.asks_for_decision(self.project_state)
    }

    /// Whether My Day sets the task aside (#478): its project is parked or
    /// closed, so it asks for no attention. The Backlog keeps such tasks in
    /// a closed fold (owner decision, 2026-12-14), and the Agenda leaves
    /// them out. The task itself is unchanged and is back in the Backlog as
    /// soon as its project is active again.
    #[must_use]
    pub fn set_aside(&self) -> bool {
        !lets_tasks_ask(self.project_state)
    }
}

/// The Backlog's closed fold of set-aside tasks (#478): "3 tasks on
/// parked projects", or "… parked or closed projects" when one of them is
/// on a closed project (an open task survives a close only where its
/// closer could not edit it).
#[must_use]
pub fn set_aside_words(tasks: &[MyDayTask]) -> String {
    let closed = tasks
        .iter()
        .any(|t| t.project_state.is_some_and(|s| s.is_terminal()));
    let whose = if closed {
        "parked or closed projects"
    } else {
        "parked projects"
    };
    match tasks.len() {
        1 if closed => "1 task on a parked or closed project".to_string(),
        1 => "1 task on a parked project".to_string(),
        n => format!("{n} tasks on {whose}"),
    }
}

/// Where a feed task (`MyDayTask`) lives, for its parent chip (#230).
///
/// Every task has a node (S5c), and the feeds list only tasks whose node
/// the caller sees, so a row normally has its title. One without is
/// shown as unavailable, never with a title the caller may not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskParent {
    /// A task on a node the caller can see, with its title.
    Node(String),
    /// A task on a node the caller can no longer see.
    Unavailable,
}

impl TaskParent {
    /// From the feed's `node_title`: `None` is a node its reader can't see.
    pub fn of(node_title: Option<String>) -> Self {
        node_title.map_or(Self::Unavailable, Self::Node)
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Node(title) => title,
            Self::Unavailable => "Node unavailable",
        }
    }

    /// Material Symbols glyph for the chip.
    pub fn icon(&self) -> &'static str {
        match self {
            Self::Node(_) => "rocket_launch",
            Self::Unavailable => "lock",
        }
    }

    /// Whether a click can open the task's home. The node page of an
    /// unavailable node only answers with an error.
    pub fn is_reachable(&self) -> bool {
        !matches!(self, Self::Unavailable)
    }
}

/// Compact task info for display inside dashboard project cards.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TaskSummary {
    pub id: TaskId,
    pub title: String,
    pub status: TaskStatus,
    pub priority: TaskPriority,
    pub due_date: Option<Date>,
    /// See [`MyDayTask::mentions`]: for the reader of the dashboard.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<crate::mention::MentionName>,
}

/// One row in the Project Dashboard — a project node plus its task counts.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectDashboardEntry {
    pub node_id: crate::id::NodeId,
    pub title: String,
    pub node_status: String,
    pub task_counts: TaskCounts,
    /// The project's status token (#143).
    #[serde(default)]
    pub project_status: Option<String>,
    /// The project's declared state (S6a). The dashboard's Area groups
    /// show active projects and its Parked group the parked ones; a
    /// complete or cancelled project is not listed at all.
    #[serde(default)]
    pub project_state: Option<crate::project_state::ProjectState>,
    /// When that state was last declared, if anyone has
    /// (`Node::project_state_at`): "Parked since Nov 13".
    #[serde(default)]
    pub project_state_at: Option<Timestamp>,
    /// Up to 10 tasks still to do: open ones first, then waiting ones, each
    /// by priority then due date.
    pub open_tasks: Vec<TaskSummary>,
    /// `true` when more open tasks exist beyond the returned slice.
    pub has_more_tasks: bool,
    /// Most recent activity across the project's own metadata and its tasks.
    /// Equals `MAX(node.updated_at, MAX(tasks.updated_at))`; used to sort
    /// the dashboard so currently-active projects rise to the top.
    pub last_activity_at: Timestamp,
    /// `true` when the user has pinned this project — pinned projects sort
    /// above non-pinned within their group on the dashboard (v2.9.0).
    #[serde(default)]
    pub pinned: bool,
    /// Optional parent Area (via `edge_type = 'contains'`).  When `Some`,
    /// the dashboard groups this project under the named Area (PARA);
    /// when `None`, the project lands in the "Ungrouped" group (v2.9.0).
    #[serde(default)]
    pub area_id: Option<crate::id::NodeId>,
    #[serde(default)]
    pub area_title: Option<String>,
    /// The project's current Brief (#282), if it has one: the narrative.
    /// It replaced the `## Status` section the dashboard used to read out
    /// of the body (retired 2026-11-12).
    #[serde(default)]
    pub brief: Option<crate::brief::ProjectBrief>,
    /// How many of the Project's own dependencies are not met, among
    /// those this reader can see (S7b; `ViewedNode::blocked_by`). The
    /// card says "Blocked" by `blockers::is_blocked`. It never changes
    /// where the card stands: surfaced, never enforced (§6.4).
    #[serde(default)]
    pub blocked_by: u32,
    /// How many of the Project's tasks still to do wait for a task that
    /// is not done (S7b, owner decision 2026-11-17): the tasks that say
    /// "Blocked" in its list, counted for this reader.
    #[serde(default)]
    pub blocked_tasks: u32,
    /// The Project's next milestone (S12b, #388): its earliest event
    /// labelled `milestone` on or after the day the reader called today.
    /// `None` when it has none, and when the request named no day: the
    /// server never guesses a reader's today.
    #[serde(default)]
    pub next_milestone: Option<crate::plan::NextMilestone>,
}

/// Why a task can't be made without a Project or taken off its own
/// (S5c, ONTOLOGY §9.3: "exactly one Project. No orphan Tasks"). The
/// loose thing is a capture (§9.1).
pub const A_TASK_NEEDS_A_PROJECT: &str = "a task needs a Project";

/// An update may move a task to another Project; it may not leave it on
/// none. Decided from the request alone, before any task is looked up,
/// so the refusal says nothing about the task it names.
fn a_move_not_a_detach(node_id: &Option<Option<NodeId>>, _ctx: &()) -> garde::Result {
    match node_id {
        Some(None) => Err(garde::Error::new(A_TASK_NEEDS_A_PROJECT)),
        None | Some(Some(_)) => Ok(()),
    }
}

/// Deserialises `Option<Option<T>>` correctly:
/// - field absent        → `None`           (via `#[serde(default)]`)
/// - field present/null  → `Some(None)`
/// - field present/value → `Some(Some(v))`
pub fn deser_double_opt<'de, T, D>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    T: serde::Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::<T>::deserialize(d)?))
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, Validate)]
pub struct CreateTaskRequest {
    #[garde(length(min = 1, max = 500), custom(crate::node::not_blank))]
    pub title: String,
    /// The task's Project. `POST /nodes/{id}/tasks` takes it from the
    /// path; `POST /tasks` needs it here and refuses a request without
    /// it ([`A_TASK_NEEDS_A_PROJECT`]; S5c, ONTOLOGY §9.3).
    #[garde(skip)]
    pub node_id: Option<NodeId>,
    #[garde(skip)]
    pub status: Option<TaskStatus>,
    #[garde(skip)]
    pub priority: Option<TaskPriority>,
    #[garde(skip)]
    pub focus_date: Option<Date>,
    #[garde(skip)]
    pub due_date: Option<Date>,
}

/// Every field is optional; `Default` is the no-op PATCH, so callers write
/// `UpdateTaskRequest { status: Some(s), ..Default::default() }`.
///
/// Validated like [`CreateTaskRequest`] (#281, 1.5): an empty title used to
/// reach the database's CHECK and come back as a 500.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, Validate)]
pub struct UpdateTaskRequest {
    #[garde(length(min = 1, max = 500), custom(crate::node::not_blank_if_set))]
    pub title: Option<String>,
    #[garde(skip)]
    pub status: Option<TaskStatus>,
    #[garde(skip)]
    pub priority: Option<TaskPriority>,
    /// `None` = leave unchanged · `Some(None)` = clear · `Some(Some(d))` = set to date
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deser_double_opt"
    )]
    #[garde(skip)]
    pub focus_date: Option<Option<Date>>,
    /// `None` = leave unchanged · `Some(None)` = clear · `Some(Some(d))` = set to date
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deser_double_opt"
    )]
    #[garde(skip)]
    pub due_date: Option<Option<Date>>,
    /// `None` = leave unchanged · `Some(Some(id))` = move to that Project.
    /// `Some(None)` (an explicit null) asked to take the task off its
    /// node; it is refused since S5c (`a_move_not_a_detach`). It stays
    /// a double option so that the refusal is ours, with its reason, and
    /// not a parser's.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deser_double_opt"
    )]
    #[garde(custom(a_move_not_a_detach))]
    pub node_id: Option<Option<NodeId>>,
    /// The caller's own today (#455): the day a task that becomes
    /// Waiting is stamped with. Absent (an older tab), the server's. Read
    /// leniently: a tab from before S5b sent a `today` of its own, and
    /// whatever it holds must not refuse the save.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_day"
    )]
    #[garde(skip)]
    pub today: Option<Date>,
    /// The decision flag (#467): `true` sets it (stamped with `today`, or
    /// the stored day kept), `false` clears it, absent leaves it. Only an
    /// Open task carries it: `true` beside a status that is not Open is
    /// refused from the request alone ([`A_DECISION_IS_FOR_OPEN_TASKS`]),
    /// and on a stored task that is not Open by the route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub decision: Option<bool>,
}

/// The refusal of a decision flag on a task that is not Open (#467).
pub const A_DECISION_IS_FOR_OPEN_TASKS: &str = "only an open task can need a decision";

impl UpdateTaskRequest {
    /// Whether the request asks for the flag on a status that can't carry
    /// it: decided from the request alone, before any lookup, so the
    /// refusal says nothing about a task.
    #[must_use]
    pub fn decision_refused(&self) -> bool {
        self.decision == Some(true) && self.status.as_ref().is_some_and(|s| *s != TaskStatus::Open)
    }

    /// Whether a stored task in `status` refuses this request's flag:
    /// the request sets it and the task, after the request, is not Open.
    #[must_use]
    pub fn decision_refused_on(&self, stored: &TaskStatus) -> bool {
        self.decision == Some(true) && self.status.as_ref().unwrap_or(stored) != &TaskStatus::Open
    }
}

/// A day if the value is one, else none: for fields an older client may
/// fill with something else.
fn lenient_day<'de, D>(d: D) -> Result<Option<Date>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Lenient {
        Day(Date),
        Other(serde::de::IgnoredAny),
    }
    Ok(match Option::<Lenient>::deserialize(d)? {
        Some(Lenient::Day(day)) => Some(day),
        _ => None,
    })
}

/// A done-toggle expressed as PATCHes: the change, and the one that undoes it.
#[derive(Debug, Clone)]
pub struct DoneToggle {
    /// Status the task moves to ([`TaskStatus::toggled`]).
    pub next: TaskStatus,
    pub request: UpdateTaskRequest,
    /// Restores the pre-toggle status (and `focus_date`, if it was stamped).
    pub revert: UpdateTaskRequest,
}

impl DoneToggle {
    /// `true` when the toggle completes the task (offer Undo, strike a spark).
    pub fn completes(&self) -> bool {
        self.next == TaskStatus::Done
    }
}

/// Build the done-toggle for a task with `current` status and `focus_date`,
/// given the viewer's local `today`.
///
/// Completing a task carried over from an earlier day re-stamps `focus_date`
/// to `today` ("done today"): My Day keeps done tasks only when focused on
/// the viewed day, so without the stamp the task would vanish on completion
/// and never count toward "X / Y done". Computed client-side because "today"
/// is the viewer's local date, not the server's UTC date.
///
/// Only a task that **was** carried over is stamped: one that asked for
/// attention ([`Task::asks_for_attention`]: open, on a project that is
/// active, or on a node that is not a Project). A waiting task, or one of a parked or closed
/// project, sat in the Backlog; ticking it there must not drop it into
/// Today as done, where it never was. `project` is the state of the task's
/// Project, required for the same reason as in [`Task::in_my_day`].
pub fn done_toggle(
    current: &TaskStatus,
    focus_date: Option<Date>,
    today: Date,
    project: Option<ProjectState>,
) -> DoneToggle {
    let next = current.toggled();
    let mut request = UpdateTaskRequest {
        status: Some(next.clone()),
        ..Default::default()
    };
    let mut revert = UpdateTaskRequest {
        status: Some(current.clone()),
        ..Default::default()
    };
    if next == TaskStatus::Done {
        let carried = current.is_actionable() && lets_tasks_ask(project);
        if let Some(earlier) = focus_date.filter(|d| *d < today && carried) {
            request.focus_date = Some(Some(today));
            revert.focus_date = Some(Some(earlier));
        }
    }
    DoneToggle {
        next,
        request,
        revert,
    }
}

/// Readable echo for a due-date input: the date spelled out plus where it
/// sits relative to today, so a mistyped segment (Oct → Jan) is obvious
/// before Save. Native `<input type="date">` segments can't be annotated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueHint {
    /// e.g. `"Fri, Oct 30 · in 7 days"`; the year appears when it isn't
    /// `today`'s year.
    pub label: String,
    /// `due` is before `today`.
    pub past: bool,
}

/// Build the [`DueHint`] for `due`, relative to the viewer's local `today`.
pub fn due_hint(due: Date, today: Date) -> DueHint {
    let date = if due.year() == today.year() {
        due.strf("%a, %b %-d").to_string()
    } else {
        due.strf("%a, %b %-d, %Y").to_string()
    };
    let days = (due - today).whole_days();
    let n = days.unsigned_abs();
    let span = |count: u64, unit: &str| {
        let plural = if count == 1 { "" } else { "s" };
        if days > 0 {
            format!("in {count} {unit}{plural}")
        } else {
            format!("{count} {unit}{plural} ago")
        }
    };
    let relative = match days {
        0 => "today".to_string(),
        1 => "tomorrow".to_string(),
        -1 => "yesterday".to_string(),
        _ if n <= 13 => span(n, "day"),
        _ if n < 56 => span(n / 7, "week"),
        // Rounded so 56 days reads "2 months", not "1 month".
        _ if n < 365 => span((n + 15) / 30, "month"),
        _ => span((n + 182) / 365, "year"),
    };
    DueHint {
        label: format!("{date} · {relative}"),
        past: days < 0,
    }
}

/// Should a due-date field warn "this date is in the past"? Only when the
/// date was changed (or newly set) to a day before `today`: editing just the
/// title of an already-overdue task must not nag. A warning, never a block —
/// back-dating is legitimate.
pub fn warn_past_due(new: Option<Date>, original: Option<Date>, today: Date) -> bool {
    new.is_some_and(|d| d < today && Some(d) != original)
}

/// What an editor's state picker shows once the task's own state has moved
/// from `base` to `now` outside the editor (the checkbox, another tab, or
/// the editor's own save landing). `sent` is the state the editor's last
/// Save sent, if it sent one.
///
/// The pick stays only while it is a choice still waiting to be saved:
/// made in the editor, not yet sent, on a task that still has a picker.
/// Otherwise the picker follows the task:
/// - untouched (`picked == base`);
/// - already sent: the task has moved since that Save, whether because it
///   landed or for another reason, so the pick is history, not intent
///   (re-sending it un-completed a task ticked after the save);
/// - the task is now done: a done task has no picker, and a pick must not
///   outlive the control that shows it.
///
/// The state differs from an editor's other fields in this: it changes
/// outside the editor, so "what the editor last sent" says nothing about
/// what the task is now.
#[must_use]
pub fn rebased_state(picked: &str, base: &str, now: &str, sent: Option<&str>) -> String {
    let untouched = picked == base;
    let already_sent = sent == Some(picked);
    let no_picker = now == TaskStatus::Done.as_str();
    if untouched || already_sent || no_picker {
        now
    } else {
        picked
    }
    .to_string()
}

/// The state an editor's save sends: the one picked, and only when it
/// differs from the task's own (`base`). An unknown word sends nothing.
#[must_use]
pub fn changed_state(picked: &str, base: &str) -> Option<TaskStatus> {
    (picked != base)
        .then(|| TaskStatus::parse(picked))
        .flatten()
}

/// The PATCH for an inline task edit, from its form values (the strings the
/// edit form's inputs hold). `None` when the title is blank. An empty due date
/// clears it; an unknown priority is Medium. `status` is the
/// state picked in the editor, and only when it was changed there: an
/// edit of the title must not re-send the state the task happens to have.
/// Shared by every task list's inline editor (`task_actions::TaskEditDraft`).
pub fn task_edit_request(
    title: &str,
    priority: &str,
    due: &str,
    status: Option<TaskStatus>,
    decision: Option<bool>,
) -> Option<UpdateTaskRequest> {
    let title = title.trim();
    if title.is_empty() {
        return None;
    }
    Some(UpdateTaskRequest {
        title: Some(title.to_string()),
        status,
        priority: Some(TaskPriority::parse(priority).unwrap_or(TaskPriority::Medium)),
        due_date: Some(crate::when::parse_date(due.trim())),
        decision,
        ..Default::default()
    })
}

/// The decision flag an editor's save sends (#467): the one picked, only
/// when it differs from the task's own (`base`), and never `true` for a
/// state that can't carry it (the switch is hidden then, but a pick made
/// before the state changed must not be sent). Clearing is always sent
/// when it differs: leaving Open clears it on the server anyway.
#[must_use]
pub fn changed_decision(picked: bool, base: bool, state_after: &TaskStatus) -> Option<bool> {
    if picked == base || (picked && *state_after != TaskStatus::Open) {
        None
    } else {
        Some(picked)
    }
}

/// One entry in a bulk sort-order update (drag-to-reorder in My Day).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReorderTaskEntry {
    pub id: TaskId,
    pub sort_order: i32,
}

/// Request body for `PUT /tasks/reorder`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReorderTasksRequest {
    pub tasks: Vec<ReorderTaskEntry>,
}

/// How many of a person's tasks were completed in a stretch of time: the
/// answer of `GET /tasks/done-count`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoneCount {
    pub count: u32,
}

/// The longest stretch `GET /tasks/done-count` counts over, in hours. It
/// answers for one day, and a day is 25 hours long when the clocks go back.
pub const DONE_COUNT_MAX_HOURS: i64 = 25;

/// Whether `from..to` is a stretch the count is answered for.
#[must_use]
pub fn is_a_day_at_most(from: Timestamp, to: Timestamp) -> bool {
    from < to && to - from <= crate::when::Duration::hours(DONE_COUNT_MAX_HOURS)
}

/// My Day's line for the tasks completed today, wherever they were ticked.
/// None says nothing: a zero is no reward.
#[must_use]
pub fn accomplished_words(count: u32) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 task accomplished today".to_string()),
        n => Some(format!("{n} tasks accomplished today")),
    }
}

#[cfg(test)]
mod accomplished_tests {
    use super::{accomplished_words, is_a_day_at_most};
    use crate::when::Timestamp;

    #[test]
    fn the_line_counts_in_words_and_never_says_zero() {
        assert_eq!(accomplished_words(0), None);
        assert_eq!(
            accomplished_words(1).as_deref(),
            Some("1 task accomplished today")
        );
        assert_eq!(
            accomplished_words(12).as_deref(),
            Some("12 tasks accomplished today")
        );
    }

    #[test]
    fn a_count_is_for_one_day_the_longest_included() {
        let at = |s: &str| Timestamp::parse(s).expect("timestamp");
        let from = at("2026-11-01T04:00:00Z");
        // New York's day of 25 hours.
        assert!(is_a_day_at_most(from, at("2026-11-02T05:00:00Z")));
        assert!(!is_a_day_at_most(from, at("2026-11-02T05:00:01Z")));
        assert!(!is_a_day_at_most(from, from));
        assert!(!is_a_day_at_most(from, at("2026-10-31T04:00:00Z")));
    }
}

#[cfg(test)]
mod overdue_tests {
    use super::{TaskStatus, is_overdue};
    use crate::when::Date;

    fn day(d: u32) -> Date {
        crate::when::ymd(2026, 11, d).expect("date")
    }

    #[test]
    fn overdue_is_unfinished_and_strictly_past_due() {
        let today = day(10);
        assert!(is_overdue(&TaskStatus::Open, Some(day(9)), today));
        // Waiting is still to do: its due date is a fact either way.
        assert!(is_overdue(&TaskStatus::Waiting, Some(day(9)), today));
        // Due today is not overdue yet; no due date never is.
        assert!(!is_overdue(&TaskStatus::Open, Some(today), today));
        assert!(!is_overdue(&TaskStatus::Open, None, today));
        // Finished one way or the other: never overdue.
        assert!(!is_overdue(&TaskStatus::Done, Some(day(1)), today));
        assert!(!is_overdue(&TaskStatus::Cancelled, Some(day(1)), today));
    }
}

#[cfg(test)]
mod update_validation_tests {
    use super::UpdateTaskRequest;
    use garde::Validate;

    #[test]
    fn a_task_update_cannot_blank_or_overfill_the_title() {
        let with = |title: &str| UpdateTaskRequest {
            title: Some(title.to_string()),
            ..Default::default()
        };
        // #281, 1.5: these reached the database's CHECK and answered 500.
        assert!(with("").validate().is_err());
        assert!(with("  ").validate().is_err());
        assert!(with(&"a".repeat(501)).validate().is_err());
        assert!(with(&"a".repeat(500)).validate().is_ok());
        // The no-op PATCH, and one that doesn't touch the title.
        assert!(UpdateTaskRequest::default().validate().is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// S5c (ONTOLOGY §9.3): a task belongs to exactly one Project, so an
    /// update may move it and may not take it off. Refused from the
    /// request alone, so the answer says nothing about any task.
    #[test]
    fn a_task_update_may_move_the_task_but_not_take_it_off_its_project() {
        let from = |json: &str| serde_json::from_str::<UpdateTaskRequest>(json).expect("parses");
        let detach = from(r#"{"node_id": null}"#);
        assert_eq!(detach.node_id, Some(None), "an explicit null is read");
        let refused = detach.validate().expect_err("a detach is refused");
        assert!(
            refused.to_string().contains(A_TASK_NEEDS_A_PROJECT),
            "{refused}"
        );
        let node = uuid::Uuid::from_u128(7);
        assert!(
            from(&format!(r#"{{"node_id": "{node}"}}"#))
                .validate()
                .is_ok()
        );
        assert!(from(r#"{"title": "renamed"}"#).validate().is_ok());
    }

    #[test]
    fn task_parent_tells_a_node_the_reader_sees_from_one_they_cannot() {
        let shown = TaskParent::of(Some("Plan".into()));
        assert_eq!(shown, TaskParent::Node("Plan".into()));
        assert_eq!((shown.label(), shown.icon()), ("Plan", "rocket_launch"));
        assert!(shown.is_reachable());
        // #230: a node the caller lost access to has no title. The chip
        // says so, and its page is not offered.
        let gone = TaskParent::of(None);
        assert_eq!(gone, TaskParent::Unavailable);
        assert_eq!((gone.label(), gone.icon()), ("Node unavailable", "lock"));
        assert!(!gone.is_reachable());
    }

    #[test]
    fn priority_labels_cover_every_variant_once_in_ascending_order() {
        // `ALL` is the one option list every priority control renders (#132).
        let labels: Vec<_> = TaskPriority::ALL.iter().map(TaskPriority::label).collect();
        assert_eq!(labels, ["Low", "Medium", "High"]);
        for p in TaskPriority::ALL {
            assert_eq!(TaskPriority::parse(p.as_str()).as_ref(), Some(p));
        }
    }

    #[test]
    fn terminal_statuses_are_done_and_cancelled() {
        assert!(TaskStatus::Done.is_terminal());
        assert!(TaskStatus::Cancelled.is_terminal());
        assert!(!TaskStatus::Open.is_terminal());
        assert!(!TaskStatus::Waiting.is_terminal());
    }

    #[test]
    fn toggle_completes_open_and_waiting() {
        assert_eq!(TaskStatus::Open.toggled(), TaskStatus::Done);
        assert_eq!(TaskStatus::Waiting.toggled(), TaskStatus::Done);
    }

    #[test]
    fn in_progress_is_read_as_open_and_never_written() {
        // S5a (#314): archives made before it, and old clients, still say
        // "in_progress".
        let read = |json: &str| serde_json::from_str::<TaskStatus>(json).expect(json);
        assert_eq!(read(r#""in_progress""#), TaskStatus::Open);
        assert_eq!(read(r#""open""#), TaskStatus::Open);
        assert_eq!(read(r#""waiting""#), TaskStatus::Waiting);
        assert_eq!(
            serde_json::to_string(&TaskStatus::Open).expect("json"),
            r#""open""#
        );
        // The database's words are strict: no row may hold it any more.
        assert_eq!(TaskStatus::parse("in_progress"), None);
        assert_eq!(TaskStatus::parse("waiting"), Some(TaskStatus::Waiting));
        assert!(serde_json::from_str::<TaskStatus>(r#""started""#).is_err());
    }

    fn task_in(status: TaskStatus, focus: Option<Date>, due: Option<Date>) -> Task {
        Task {
            id: TaskId(uuid::Uuid::from_u128(1)),
            node_id: NodeId(uuid::Uuid::from_u128(2)),
            owner_id: "alice".to_string(),
            title: "t".to_string(),
            status,
            priority: TaskPriority::Medium,
            focus_date: focus,
            due_date: due,
            sort_order: 0,
            created_at: Timestamp::now(),
            updated_at: Timestamp::now(),
            completed_at: None,
            decision_since: None,
        }
    }

    /// Every project a task can be on: none, and each declared state.
    fn projects() -> Vec<Option<ProjectState>> {
        std::iter::once(None)
            .chain(ProjectState::ALL.iter().copied().map(Some))
            .collect()
    }

    /// #467: My Day pins a task under Decisions only while it is flagged
    /// and asks for attention (owner decision, 2026-12-13: a parked or
    /// closed Project's decision is not pinned).
    #[test]
    fn a_decision_is_pinned_only_while_it_asks_for_attention() {
        let day = crate::when::ymd(2026, 12, 13).expect("date");
        for status in TaskStatus::ALL {
            for project in projects() {
                let mut t = task_in(status.clone(), None, None);
                assert!(!t.asks_for_decision(project), "no flag, never pinned");
                t.decision_since = Some(day);
                assert_eq!(
                    t.asks_for_decision(project),
                    t.asks_for_attention(project),
                    "{status:?} on {project:?}"
                );
            }
        }
    }

    #[test]
    fn the_flag_is_refused_beside_a_state_that_is_not_open() {
        let with = |status: Option<TaskStatus>, decision: Option<bool>| UpdateTaskRequest {
            status,
            decision,
            ..Default::default()
        };
        assert!(with(Some(TaskStatus::Waiting), Some(true)).decision_refused());
        assert!(with(Some(TaskStatus::Done), Some(true)).decision_refused());
        assert!(!with(Some(TaskStatus::Open), Some(true)).decision_refused());
        assert!(
            !with(None, Some(true)).decision_refused(),
            "decided by the stored state"
        );
        assert!(!with(Some(TaskStatus::Waiting), Some(false)).decision_refused());
        // Against the stored state: the request's own state wins.
        assert!(with(None, Some(true)).decision_refused_on(&TaskStatus::Waiting));
        assert!(!with(None, Some(true)).decision_refused_on(&TaskStatus::Open));
        assert!(
            !with(Some(TaskStatus::Open), Some(true)).decision_refused_on(&TaskStatus::Waiting)
        );
        assert!(!with(None, Some(false)).decision_refused_on(&TaskStatus::Done));
        assert!(!with(None, None).decision_refused_on(&TaskStatus::Done));
    }

    #[test]
    fn an_editor_sends_the_flag_only_when_it_changed_and_can_hold() {
        let open = TaskStatus::Open;
        assert_eq!(changed_decision(true, false, &open), Some(true));
        assert_eq!(changed_decision(false, true, &open), Some(false));
        assert_eq!(changed_decision(true, true, &open), None);
        assert_eq!(changed_decision(false, false, &open), None);
        // A pick made before the state left Open is not sent.
        assert_eq!(changed_decision(true, false, &TaskStatus::Waiting), None);
        assert_eq!(
            changed_decision(false, true, &TaskStatus::Waiting),
            Some(false)
        );
        let r = task_edit_request("x", "low", "", None, Some(true)).expect("request");
        assert_eq!(r.decision, Some(true));
        let json = serde_json::to_value(task_edit_request("x", "low", "", None, None).expect("r"))
            .expect("json");
        assert!(json.get("decision").is_none(), "absent leaves the flag");
    }

    #[test]
    fn a_task_from_an_older_release_has_no_flag() {
        let mut v = serde_json::to_value(task_in(TaskStatus::Open, None, None)).expect("json");
        v.as_object_mut().expect("object").remove("decision_since");
        let t: Task = serde_json::from_value(v).expect("reads");
        assert_eq!(t.decision_since, None);
    }

    #[test]
    fn a_task_asks_for_attention_only_when_open_on_an_active_project_or_none() {
        for status in TaskStatus::ALL {
            for project in projects() {
                let expected = *status == TaskStatus::Open
                    && matches!(project, None | Some(ProjectState::Active));
                assert_eq!(
                    task_in(status.clone(), None, None).asks_for_attention(project),
                    expected,
                    "{status:?} on {project:?}"
                );
            }
        }
    }

    #[test]
    fn my_day_carries_over_only_what_asks_for_attention() {
        let today = day(12);
        for status in TaskStatus::ALL {
            for project in projects() {
                let what = format!("{status:?} on {project:?}");
                // Focused today: in My Day, whatever its state or its
                // project's. Its person put it there.
                assert!(
                    task_in(status.clone(), Some(today), None).in_my_day(today, project),
                    "{what} today"
                );
                // Focused on an earlier day: carried over only while it
                // still asks for attention.
                let carried = task_in(status.clone(), Some(day(9)), None);
                assert_eq!(
                    carried.in_my_day(today, project),
                    carried.asks_for_attention(project),
                    "{what} carried over"
                );
                // Never focused, or for a later day: not in today's.
                assert!(!task_in(status.clone(), None, None).in_my_day(today, project));
                assert!(!task_in(status.clone(), Some(day(20)), None).in_my_day(today, project));
            }
        }
        // Spelled out once: an open task on a parked project stays behind.
        let open = task_in(TaskStatus::Open, Some(day(9)), None);
        assert!(open.in_my_day(today, None));
        assert!(open.in_my_day(today, Some(ProjectState::Active)));
        assert!(!open.in_my_day(today, Some(ProjectState::Parked)));
        assert!(!open.in_my_day(today, Some(ProjectState::Complete)));
    }

    #[test]
    fn the_overdue_zone_takes_only_what_asks_for_attention() {
        let today = day(12);
        let late = Some(day(9));
        assert!(task_in(TaskStatus::Open, None, late).in_overdue_zone(today, None));
        // A waiting task past its date: the date is a fact, but it isn't
        // put in front of its person as something to do now.
        let waiting = task_in(TaskStatus::Waiting, None, late);
        assert!(waiting.is_overdue(today));
        assert!(!waiting.in_overdue_zone(today, None));
        for closed in [TaskStatus::Done, TaskStatus::Cancelled] {
            assert!(!task_in(closed, None, late).in_overdue_zone(today, None));
        }
        assert!(!task_in(TaskStatus::Open, None, Some(today)).in_overdue_zone(today, None));
        assert!(!task_in(TaskStatus::Open, None, None).in_overdue_zone(today, None));
        // Nor is an open, late task of a project that is parked or closed
        // (S6a): its date stays red on its row, and it stays in the Backlog.
        let open_late = task_in(TaskStatus::Open, None, late);
        for project in projects() {
            assert_eq!(
                open_late.in_overdue_zone(today, project),
                matches!(project, None | Some(ProjectState::Active)),
                "{project:?}"
            );
            assert!(open_late.is_overdue(today));
        }
    }

    #[test]
    fn my_day_sets_aside_the_tasks_of_a_project_that_is_not_active() {
        let on = |project: Option<ProjectState>| MyDayTask {
            task: task_in(TaskStatus::Open, None, None),
            node_title: project.map(|_| "p".to_string()),
            project_state: project,
            blocked_by: 0,
            mentions: vec![],
            waiting: None,
        };
        for project in projects() {
            let t = on(project);
            assert_eq!(
                t.set_aside(),
                !matches!(project, None | Some(ProjectState::Active)),
                "{project:?}"
            );
            // The same rule that keeps a task out of Today's carry-over.
            assert_eq!(t.set_aside(), !t.task.asks_for_attention(project));
        }

        let parked = on(Some(ProjectState::Parked));
        let closed = on(Some(ProjectState::Cancelled));
        assert_eq!(
            set_aside_words(std::slice::from_ref(&parked)),
            "1 task on a parked project"
        );
        assert_eq!(
            set_aside_words(&[parked.clone(), parked.clone()]),
            "2 tasks on parked projects"
        );
        assert_eq!(
            set_aside_words(&[parked, closed.clone()]),
            "2 tasks on parked or closed projects"
        );
        assert_eq!(
            set_aside_words(&[closed]),
            "1 task on a parked or closed project"
        );
    }

    #[test]
    fn a_feed_task_carries_its_projects_state_into_the_rules() {
        let today = day(12);
        let on = |project: Option<ProjectState>| MyDayTask {
            task: task_in(TaskStatus::Open, Some(day(9)), Some(day(9))),
            node_title: project.map(|_| "p".to_string()),
            project_state: project,
            blocked_by: 0,
            mentions: vec![],
            waiting: None,
        };
        for project in projects() {
            let t = on(project);
            assert_eq!(t.in_my_day(today), t.task.in_my_day(today, project));
            assert_eq!(
                t.in_overdue_zone(today),
                t.task.in_overdue_zone(today, project)
            );
        }
        // A feed from before S6a has no such field: nothing is held back.
        let old: MyDayTask = serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::from_u128(1), "node_id": uuid::Uuid::from_u128(2),
            "owner_id": "alice",
            "title": "t", "status": "open", "priority": "medium",
            "focus_date": null, "due_date": null, "recurrence": null, "sort_order": 0,
            "created_at": Timestamp::now(), "updated_at": Timestamp::now(), "node_title": null,
        }))
        .expect("an older feed row");
        assert_eq!(old.project_state, None);
    }

    #[test]
    fn only_an_open_task_is_actionable_and_done_is_not_picked_by_hand() {
        for status in TaskStatus::ALL {
            assert_eq!(
                status.is_actionable(),
                *status == TaskStatus::Open,
                "{status:?}"
            );
        }
        assert_eq!(
            TaskStatus::PICKABLE,
            [TaskStatus::Open, TaskStatus::Waiting, TaskStatus::Cancelled]
        );
    }

    #[test]
    fn every_status_has_its_own_label() {
        let labels: Vec<&str> = TaskStatus::ALL.iter().map(TaskStatus::label).collect();
        assert_eq!(labels, ["Open", "Waiting", "Done", "Cancelled"]);
    }

    #[test]
    fn a_task_from_before_s5a_has_no_completion_date() {
        // `Task` still reads JSON without `completed_at`, and reads
        // `in_progress` as open: a client may send the old word, and it
        // is never refused. (What an archive of that age holds is read as
        // a `backup::BackupTask`; its tests are there.)
        let mut old = one_time_task_json();
        old["status"] = serde_json::json!("in_progress");
        old.as_object_mut().expect("object").remove("completed_at");
        let task: Task = serde_json::from_value(old).expect("an old task");
        assert_eq!(task.status, TaskStatus::Open);
        assert_eq!(task.completed_at, None);
    }

    /// S5c (ONTOLOGY §9.3): a task has exactly one Project, and the type
    /// says so. JSON with no node is not a task: nothing live answers with
    /// one since migration 054, and an archive's tasks are read as
    /// `backup::BackupTask`, which may have none.
    #[test]
    fn a_task_without_a_node_is_not_a_task() {
        let mut loose = one_time_task_json();
        loose["node_id"] = serde_json::Value::Null;
        assert!(serde_json::from_value::<Task>(loose.clone()).is_err());
        loose.as_object_mut().expect("object").remove("node_id");
        assert!(serde_json::from_value::<Task>(loose).is_err());
        let task: Task = serde_json::from_value(one_time_task_json()).expect("a task");
        assert_eq!(task.node_id, NodeId(uuid::Uuid::from_u128(2)));
    }

    #[test]
    fn toggle_reopens_terminal_statuses() {
        assert_eq!(TaskStatus::Done.toggled(), TaskStatus::Open);
        // Regression: the node panel and Inbox compared against the string
        // "done", so a (ticked) Cancelled task was re-marked Done instead of
        // reopening.
        assert_eq!(TaskStatus::Cancelled.toggled(), TaskStatus::Open);
    }

    fn day(d: u32) -> Date {
        crate::when::ymd(2026, 3, d).unwrap()
    }

    #[test]
    fn completing_a_carried_over_task_stamps_today() {
        for project in [None, Some(ProjectState::Active)] {
            let t = done_toggle(&TaskStatus::Open, Some(day(9)), day(12), project);
            assert!(t.completes());
            assert_eq!(t.request.status, Some(TaskStatus::Done));
            assert_eq!(t.request.focus_date, Some(Some(day(12))), "{project:?}");
            // Undo restores both the status and the original commitment date.
            assert_eq!(t.revert.status, Some(TaskStatus::Open));
            assert_eq!(t.revert.focus_date, Some(Some(day(9))));
        }
    }

    #[test]
    fn completing_a_task_that_was_not_carried_over_stamps_nothing() {
        // It sat in the Backlog: it must not land in Today as done.
        // A waiting task focused on an earlier day...
        let t = done_toggle(&TaskStatus::Waiting, Some(day(9)), day(12), None);
        assert!(t.completes());
        assert_eq!(t.request.focus_date, None);
        assert_eq!(t.revert.focus_date, None);
        assert_eq!(t.revert.status, Some(TaskStatus::Waiting));
        // ...and an open one whose project is parked or closed (S6a).
        for project in [
            ProjectState::Parked,
            ProjectState::Complete,
            ProjectState::Cancelled,
        ] {
            let t = done_toggle(&TaskStatus::Open, Some(day(9)), day(12), Some(project));
            assert!(t.completes());
            assert_eq!(t.request.status, Some(TaskStatus::Done));
            assert_eq!(t.request.focus_date, None, "{project:?}");
            assert_eq!(t.revert.focus_date, None, "{project:?}");
        }
        // The stamp is given exactly when the task was in My Day by
        // carry-over: one rule, with `Task::in_my_day`.
        for status in TaskStatus::ALL {
            for project in projects() {
                let t = done_toggle(status, Some(day(9)), day(12), project);
                let task = task_in(status.clone(), Some(day(9)), None);
                assert_eq!(
                    t.request.focus_date.is_some(),
                    t.completes() && task.in_my_day(day(12), project),
                    "{status:?} on {project:?}"
                );
            }
        }
    }

    #[test]
    fn completing_without_carry_over_leaves_focus_alone() {
        for focus in [None, Some(day(12)), Some(day(20))] {
            let t = done_toggle(&TaskStatus::Waiting, focus, day(12), None);
            assert!(t.completes());
            assert_eq!(t.request.focus_date, None, "focus {focus:?}");
            assert_eq!(t.revert.focus_date, None);
            // Undo returns to Waiting, not a generic Open.
            assert_eq!(t.revert.status, Some(TaskStatus::Waiting));
        }
    }

    #[test]
    fn reopening_never_touches_focus() {
        for from in [TaskStatus::Done, TaskStatus::Cancelled] {
            let t = done_toggle(&from, Some(day(9)), day(12), None);
            assert!(!t.completes());
            assert_eq!(t.request.status, Some(TaskStatus::Open));
            assert_eq!(t.request.focus_date, None);
        }
    }

    fn date(y: i32, m: u32, d: u32) -> Date {
        crate::when::ymd(y, m, d).unwrap()
    }

    #[test]
    fn due_hint_relative_bands() {
        let today = date(2026, 10, 23); // a Friday
        let cases = [
            (date(2026, 10, 23), "Fri, Oct 23 · today"),
            (date(2026, 10, 24), "Sat, Oct 24 · tomorrow"),
            (date(2026, 10, 22), "Thu, Oct 22 · yesterday"),
            (date(2026, 10, 30), "Fri, Oct 30 · in 7 days"),
            (date(2026, 11, 5), "Thu, Nov 5 · in 13 days"),
            (date(2026, 11, 6), "Fri, Nov 6 · in 2 weeks"),
            (date(2026, 10, 9), "Fri, Oct 9 · 2 weeks ago"),
            (date(2026, 12, 18), "Fri, Dec 18 · in 2 months"),
            (date(2027, 10, 23), "Sat, Oct 23, 2027 · in 1 year"),
        ];
        for (due, want) in cases {
            assert_eq!(due_hint(due, today).label, want, "{due}");
        }
    }

    #[test]
    fn due_hint_makes_the_month_slip_obvious() {
        // The reported accident: a stray "1" in the Month segment turned
        // Oct 30 into Jan 30 — the echo must read as clearly wrong.
        let hint = due_hint(date(2026, 1, 30), date(2026, 10, 23));
        assert_eq!(hint.label, "Fri, Jan 30 · 9 months ago");
        assert!(hint.past);
        assert!(!due_hint(date(2026, 10, 23), date(2026, 10, 23)).past);
    }

    #[test]
    fn due_hint_shows_year_outside_current_year() {
        let hint = due_hint(date(2025, 12, 31), date(2026, 1, 2));
        assert_eq!(hint.label, "Wed, Dec 31, 2025 · 2 days ago");
    }

    #[test]
    fn past_due_warning_only_for_changed_past_dates() {
        let today = date(2026, 10, 23);
        let past = Some(date(2026, 10, 1));
        // Changed to the past → warn (new task or edited date).
        assert!(warn_past_due(past, None, today));
        assert!(warn_past_due(past, Some(date(2026, 11, 1)), today));
        // An already-overdue task whose date was left alone → no nagging.
        assert!(!warn_past_due(past, past, today));
        // Today, future, or cleared → fine.
        assert!(!warn_past_due(Some(today), None, today));
        assert!(!warn_past_due(Some(date(2026, 12, 1)), past, today));
        assert!(!warn_past_due(None, past, today));
    }

    /// A task as this release answers with it: no `recurrence` key. (A tab
    /// from before S5b reads it too: its field was a plain `Option`, and
    /// that was checked on the code before the removal. Nothing here can
    /// hold older code to it.)
    fn one_time_task_json() -> serde_json::Value {
        serde_json::json!({
            "id": uuid::Uuid::from_u128(1), "node_id": uuid::Uuid::from_u128(2),
            "owner_id": "alice",
            "title": "t", "status": "open", "priority": "medium",
            "focus_date": null, "due_date": null, "sort_order": 0,
            "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z",
            "completed_at": null,
        })
    }

    #[test]
    fn a_task_that_repeated_reads_as_a_one_time_task() {
        // S5b (ONTOLOGY §9): an older archive, a cached answer or an older
        // API may still say `recurrence`. It is read past, and never
        // written again.
        for rule in ["weekly", "fortnightly"] {
            let mut old = one_time_task_json();
            old["recurrence"] = serde_json::json!(rule);
            let task: Task = serde_json::from_value(old.clone()).expect(rule);
            let written = serde_json::to_value(&task).expect("json");
            assert!(written.get("recurrence").is_none(), "{written}");
            old["node_title"] = serde_json::Value::Null;
            let fed: MyDayTask = serde_json::from_value(old).expect(rule);
            let written = serde_json::to_value(&fed).expect("json");
            assert!(written.get("recurrence").is_none(), "{written}");
        }
    }

    #[test]
    fn a_request_from_an_older_tab_is_read_without_its_repeat_rule() {
        // A tab left open across the release still sends `recurrence`, and
        // `today` with a completion. Neither is an error, whatever it holds:
        // the task saves as a one-time task.
        for (rule, today) in [("weekly", "2026-11-15"), ("fortnightly", "x")] {
            let create: CreateTaskRequest = serde_json::from_value(serde_json::json!({
                "title": "t", "recurrence": rule,
            }))
            .expect(rule);
            let written = serde_json::to_value(&create).expect("json");
            assert!(written.get("recurrence").is_none(), "{written}");

            let update: UpdateTaskRequest = serde_json::from_value(serde_json::json!({
                "status": "done", "recurrence": rule, "today": today,
            }))
            .expect(rule);
            assert_eq!(update.status, Some(TaskStatus::Done));
            let written = serde_json::to_value(&update).expect("json");
            assert!(written.get("recurrence").is_none(), "{written}");
            // Since #455 `today` is a field again: kept where it is a day
            // (the stamp of a task that becomes Waiting), dropped otherwise.
            let kept = (today != "x").then(|| serde_json::json!(today));
            assert_eq!(written.get("today").cloned(), kept, "{written}");
        }
        // Clearing the rule, as an older editor's save does, is as harmless.
        let cleared: UpdateTaskRequest =
            serde_json::from_value(serde_json::json!({ "title": "t", "recurrence": null }))
                .expect("null rule");
        assert_eq!(cleared.title.as_deref(), Some("t"));
    }

    #[test]
    fn completing_a_task_sends_its_state_and_nothing_about_a_next_one() {
        let today = crate::when::ymd(2026, 11, 15).expect("date");
        let keys = |req: &UpdateTaskRequest| -> Vec<String> {
            let written = serde_json::to_value(req).expect("json");
            let mut keys: Vec<String> = written
                .as_object()
                .expect("object")
                .iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, _)| k.clone())
                .collect();
            keys.sort();
            keys
        };
        let done = done_toggle(&TaskStatus::Open, None, today, None);
        assert_eq!(keys(&done.request), ["status"]);
        assert_eq!(keys(&done.revert), ["status"]);
        // Carried over from an earlier day: the stamp, and still no more.
        let earlier = crate::when::ymd(2026, 11, 14).expect("date");
        let carried = done_toggle(&TaskStatus::Open, Some(earlier), today, None);
        assert_eq!(keys(&carried.request), ["focus_date", "status"]);
        assert_eq!(keys(&carried.revert), ["focus_date", "status"]);
    }

    #[test]
    fn task_edit_request_maps_form_values() {
        let r = task_edit_request("  Ship it  ", "high", "2026-11-03", None, None).unwrap();
        assert_eq!(r.status, None, "an unchanged state is not sent");
        assert_eq!(r.title.as_deref(), Some("Ship it"));
        assert_eq!(r.priority, Some(TaskPriority::High));
        assert_eq!(r.due_date, Some(crate::when::ymd(2026, 11, 3)));
        // Nothing else rides along: the task's day and node are not the
        // editor's to send.
        assert_eq!(r.focus_date, None);
        assert_eq!(r.node_id, None);
        // An empty due date clears it (Some(None)); unknown priority = Medium.
        let r = task_edit_request("x", "bogus", "", Some(TaskStatus::Waiting), None).unwrap();
        assert_eq!(r.status, Some(TaskStatus::Waiting));
        assert_eq!(r.priority, Some(TaskPriority::Medium));
        assert_eq!(r.due_date, Some(None));
        // A due date that is no date clears it too, and is never a priority.
        let r = task_edit_request("x", "low", "high", None, None).unwrap();
        assert_eq!(r.priority, Some(TaskPriority::Low));
        assert_eq!(r.due_date, Some(None));
        // Blank title: no request at all.
        assert!(task_edit_request("   ", "high", "", None, None).is_none());
    }

    #[test]
    fn an_untouched_picker_follows_the_task_and_a_choice_stays() {
        // Untouched: the task was set to waiting elsewhere; the editor follows.
        assert_eq!(rebased_state("open", "open", "waiting", None), "waiting");
        // A choice made in the editor and not yet saved survives the task
        // moving under it.
        assert_eq!(
            rebased_state("cancelled", "open", "waiting", None),
            "cancelled"
        );
        // The editor's own save landing: the choice is now the task's.
        assert_eq!(
            rebased_state("waiting", "open", "waiting", Some("waiting")),
            "waiting"
        );
    }

    #[test]
    fn a_pick_already_sent_or_on_a_done_task_does_not_come_back() {
        // Saved as waiting, then ticked done with the checkbox: the editor
        // must not hold "waiting" and send it with the next title edit.
        assert_eq!(
            rebased_state("waiting", "open", "done", Some("waiting")),
            "done"
        );
        // Saved as waiting, then cancelled elsewhere: same.
        assert_eq!(
            rebased_state("waiting", "open", "cancelled", Some("waiting")),
            "cancelled"
        );
        // An unsaved pick, and the task is ticked done in another tab: a
        // done task has no picker, so the pick goes with it.
        assert_eq!(rebased_state("waiting", "open", "done", None), "done");
        // A different pick from the one sent is still a choice.
        assert_eq!(
            rebased_state("cancelled", "open", "waiting", Some("waiting")),
            "cancelled"
        );
    }

    #[test]
    fn a_state_is_sent_only_when_it_differs_from_the_tasks_own() {
        assert_eq!(changed_state("open", "open"), None);
        assert_eq!(changed_state("waiting", "open"), Some(TaskStatus::Waiting));
        // A save that failed leaves the task as it was, so the retry
        // sends the state again: nothing "already sent" is remembered.
        assert_eq!(changed_state("waiting", "open"), Some(TaskStatus::Waiting));
        // Once the task has it, there is nothing to send.
        assert_eq!(changed_state("waiting", "waiting"), None);
        assert_eq!(changed_state("bogus", "open"), None);
    }

    #[test]
    fn default_update_request_serializes_as_noop() {
        let json = serde_json::to_value(UpdateTaskRequest::default()).unwrap();
        // Double-option fields are skipped entirely (absent = leave unchanged);
        // plain options serialize as null, which the API also reads as None.
        assert_eq!(
            json,
            serde_json::json!({ "title": null, "status": null, "priority": null })
        );
        let back: UpdateTaskRequest = serde_json::from_value(json).unwrap();
        assert!(back.focus_date.is_none() && back.due_date.is_none());
    }

    /// S5d: the blocked count rides beside the task, in the task's own
    /// words, and an answer from before the count reads as "not blocked".
    #[test]
    fn a_listed_task_is_the_task_plus_its_blocked_count() {
        let task = task_in(TaskStatus::Open, None, None);
        let plain = serde_json::to_value(&task).expect("serializes");
        let listed = serde_json::to_value(ListedTask {
            task: task.clone(),
            blocked_by: 2,
            mentions: vec![],
            waiting: None,
        })
        .expect("serializes");
        let mut expected = plain.clone();
        expected["blocked_by"] = serde_json::json!(2);
        assert_eq!(listed, expected);

        let old: ListedTask = serde_json::from_value(plain.clone()).expect("an older answer");
        assert_eq!(old.blocked_by, 0);
        assert_eq!(old.title, task.title, "it reads as its task");

        let mut feed = plain;
        feed["node_title"] = serde_json::json!("p");
        let old: MyDayTask = serde_json::from_value(feed).expect("an older feed row");
        assert_eq!(old.blocked_by, 0);
        // A Task itself never carries the count: it is per reader.
        assert!(
            serde_json::to_value(&task)
                .expect("serializes")
                .get("blocked_by")
                .is_none()
        );
    }
}
