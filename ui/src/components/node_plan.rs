//! The Project Plan (S12, #386; ONTOLOGY §10): what will happen on a
//! Project, in time order. It takes the place of the Events section on a
//! Project's page (owner decision, 2026-11-30); an Area keeps Events.
//!
//! Rules kept here:
//! - **A view over two reads the page already makes**: the node's events
//!   (`NodeEvents`, shared with History) and its tasks (the resource the
//!   Tasks section reads). Nothing new is asked of the server, and both
//!   reads follow the node, so there is no rule of sight to restate.
//! - **What is listed, and in what order, is `common::plan::plan`.**
//!   Nothing is sorted, counted or called a milestone in the browser any
//!   other way.
//! - **Each read fails on its own.** Failed events leave the tasks' due
//!   dates on screen; failed tasks leave the events. "Nothing planned
//!   yet" is said only when both reads answered well.
//! - **The rows are a keyed list**: a task ticked in the Tasks section
//!   reads the tasks again, and an event's open form here must stay.
//! - An event is the shared `EventRow` (its form, its People). A task is
//!   shown, not edited: its title goes to its row in Tasks, above.
//! - A task's title is text. Never `inner_html`.

use common::event::ListedEvent;
use common::id::NodeId;
use common::plan::{Plan, PlanItem, day_words, due_by_words, month_words, plan, undated_words};
use common::task::ListedTask;
use common::when::Date;
use leptos::prelude::*;

use crate::components::events::{EventForm, EventRow, MILESTONE_ICON, NodeEvents};
use crate::components::format_helpers::local_today;
use crate::components::icon_button::IconButton;
use crate::components::load_error::LoadError;
use crate::components::node_section::{NodeSection, NodeSections, SectionShell};
use crate::components::task_row_scaffold::{blocked_badge_view, due_badge_view, state_badge_view};
use crate::error::UiError;

/// A Project's tasks as its page read them: one read for the Tasks
/// section and the Plan.
pub type NodeTasks = LocalResource<Result<Vec<ListedTask>, UiError>>;

const HEADING: &str = "px-4 pt-3 pb-1 text-xs font-semibold uppercase tracking-wide text-stone-500 dark:text-stone-400";
/// The day, then what is on it. The day's column is fixed, so a long
/// title wraps in its own and the page never scrolls sideways.
const ROW: &str = "grid grid-cols-[4.5rem_minmax(0,1fr)] items-start";
const DAY: &str = "pl-4 pt-2.5 text-xs text-stone-500 dark:text-stone-400";

/// One line of the section.
#[derive(Clone)]
enum Row {
    Heading {
        text: String,
        testid: &'static str,
    },
    Event {
        /// Said on the first thing of a day only.
        day: Option<String>,
        event: ListedEvent,
        /// A milestone's count of tasks due by its day.
        due_by: Option<usize>,
    },
    Task {
        day: Option<String>,
        task: ListedTask,
        overdue: bool,
    },
}

impl Row {
    /// Changes when the row must be drawn again, and only then.
    fn key(&self) -> String {
        match self {
            Row::Heading { text, .. } => format!("h {text}"),
            Row::Event { day, event, due_by } => format!(
                "e {} {} {} {day:?} {due_by:?}",
                event.event.id, event.event.updated_at, event.may_edit
            ),
            Row::Task { day, task, overdue } => format!(
                "t {} {} {} {day:?} {overdue}",
                task.id, task.updated_at, task.blocked_by
            ),
        }
    }
}

/// The plan as the lines the section draws, top to bottom.
fn rows(plan: Plan, today: Date) -> Vec<Row> {
    let mut out = Vec::new();
    if !plan.overdue.is_empty() {
        out.push(Row::Heading {
            text: "Overdue".into(),
            testid: "plan-overdue-heading",
        });
        out.extend(plan.overdue.into_iter().map(|task| Row::Task {
            day: None,
            task,
            overdue: true,
        }));
    }
    for month in plan.months {
        out.push(Row::Heading {
            text: month_words(month.year, month.month),
            testid: "plan-month",
        });
        for d in month.days {
            let mut said = Some(day_words(d.day, today));
            for item in d.items {
                let day = said.take();
                out.push(match item {
                    PlanItem::Milestone { event, due_by } => Row::Event {
                        day,
                        event,
                        due_by: Some(due_by),
                    },
                    PlanItem::Event(event) => Row::Event {
                        day,
                        event,
                        due_by: None,
                    },
                    PlanItem::Task(task) => Row::Task {
                        day,
                        task,
                        overdue: false,
                    },
                });
            }
        }
    }
    out
}

/// A task in the Plan: what it is and how it stands. Its title goes to
/// its row in the Tasks section, where it is changed.
#[component]
fn PlanTask(task: ListedTask, overdue: bool) -> impl IntoView {
    let id = task.id;
    let title = crate::mention::title_words(&task.title, &task.mentions);
    let sections = use_context::<NodeSections>();
    let show = move |_| {
        // Not in the DOM while Tasks is folded: open it, and the reader
        // finds the task there.
        if !crate::focus_task::focus_task_here(id.0)
            && let Some(sections) = sections
        {
            sections.jump.try_set(Some(NodeSection::Tasks));
        }
    };
    view! {
        <div class="px-4 py-2 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs"
            data-testid="plan-task" data-plan-task=id.to_string()>
            <span class="material-symbols-outlined text-stone-400" style="font-size:14px;"
                aria-hidden="true">"check_box"</span>
            <button type="button"
                class="min-w-0 text-left text-sm text-stone-800 dark:text-stone-200 break-words \
                       hover:underline cursor-pointer"
                title="Show this task in Tasks"
                on:click=show>
                {title}
            </button>
            {state_badge_view(&task.status)}
            {(task.blocked_by > 0).then(|| blocked_badge_view(task.blocked_by))}
            {task.due_date.filter(|_| overdue).map(|due| due_badge_view(due, true))}
        </div>
    }
}

/// The Plan section of a Project's page.
#[component]
pub fn NodePlanSection(node_id: NodeId, events: NodeEvents, tasks: NodeTasks) -> impl IntoView {
    let open = RwSignal::new(true);
    let adding = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let reread = Callback::new(move |()| events.reread());
    let added = Callback::new(move |()| {
        adding.try_set(false);
        events.reread();
    });
    let cancel_adding = Callback::new(move |()| {
        adding.try_set(false);
    });
    // `None`: not answered yet. `Some(false)`: the read failed.
    let events_read = Memo::new(move |_| events.list.with(|l| l.as_ref().map(Result::is_ok)));
    let tasks_read = Memo::new(move |_| tasks.with(|t| t.as_ref().map(Result::is_ok)));
    // Derived, not memos: a memo read beside one made from it can leave a
    // closure behind (`.claude/rules/leptos.md`, 2026-11-17).
    let built = Signal::derive(move || {
        let read = events.list.get().and_then(Result::ok);
        let listed = tasks.get().and_then(Result::ok).unwrap_or_default();
        plan(
            read.as_ref().map_or(&[][..], |r| &r.events),
            &listed,
            local_today(),
        )
    });
    let lines = Signal::derive(move || rows(built.get(), local_today()));
    let may_add = Signal::derive(move || {
        events
            .list
            .with(|l| matches!(l, Some(Ok(read)) if read.may_add))
    });
    let cut = Signal::derive(move || {
        events
            .list
            .with(|l| matches!(l, Some(Ok(read)) if read.more))
    });
    let count = Signal::derive(move || {
        (events_read.get().is_some() || tasks_read.get().is_some()).then(|| built.get().listed())
    });
    let add_button: ChildrenFn = std::sync::Arc::new(move || {
        view! {
            {move || may_add.get().then(|| view! {
                <IconButton icon="add" label="Add an event or a milestone"
                    on_click=Callback::new(move |()| {
                        open.set(true);
                        adding.set(true);
                    }) />
            })}
        }
        .into_any()
    });

    view! {
        <SectionShell section=NodeSection::Plan open=open count=count actions=add_button>
            {move || (adding.get() && may_add.get()).then(|| view! {
                <div class="mb-3">
                    <EventForm fixed_node=Some(node_id) busy=busy on_done=added on_cancel=cancel_adding />
                </div>
            })}
            {move || (events_read.get() == Some(false)).then(|| view! {
                <LoadError what="this project\u{2019}s events" on_retry=reread />
            })}
            {move || (tasks_read.get() == Some(false)).then(|| view! {
                <p class="mb-2 text-xs text-stone-500 dark:text-stone-400" role="alert"
                    data-testid="plan-tasks-failed">
                    "The tasks couldn\u{2019}t be read, so their due dates are missing here."
                </p>
            })}
            {move || {
                if !lines.with(Vec::is_empty) {
                    return ().into_any();
                }
                match (events_read.get(), tasks_read.get()) {
                    // Empty only when both reads say so.
                    (Some(true), Some(true)) => view! {
                        <p class="text-xs text-stone-400 dark:text-stone-600 italic py-2"
                            data-testid="plan-empty">"Nothing planned yet."</p>
                    }.into_any(),
                    (None, _) | (_, None) => view! {
                        <p class="text-xs text-stone-400">"Loading\u{2026}"</p>
                    }.into_any(),
                    _ => ().into_any(),
                }
            }}
            {move || (!lines.with(Vec::is_empty)).then(|| view! {
                <div class="rounded-lg border border-stone-200 dark:border-stone-800 pb-1"
                    data-testid="plan-list">
                    <For
                        each=move || lines.get()
                        key=Row::key
                        children=move |row| match row {
                            Row::Heading { text, testid } => view! {
                                <h3 class=HEADING data-testid=testid>{text}</h3>
                            }.into_any(),
                            Row::Event { day, event, due_by } => view! {
                                <div class=ROW data-testid="plan-row"
                                    data-kind=if due_by.is_some() { "milestone" } else { "event" }>
                                    <span class=DAY data-testid="plan-day">{day}</span>
                                    <div class="min-w-0">
                                        <EventRow event=event show_node=false fixed_node=Some(node_id)
                                            busy=busy on_changed=reread />
                                        {due_by.map(|n| view! {
                                            <p class="px-4 pb-2 -mt-1 inline-flex items-center gap-1 text-xs \
                                                      text-stone-500 dark:text-stone-400"
                                                data-testid="milestone-due-by">
                                                <span class="material-symbols-outlined" style="font-size:12px;"
                                                    aria-hidden="true">{MILESTONE_ICON}</span>
                                                {due_by_words(n)}
                                            </p>
                                        })}
                                    </div>
                                </div>
                            }.into_any(),
                            Row::Task { day, task, overdue } => view! {
                                <div class=ROW data-testid="plan-row" data-kind="task">
                                    <span class=DAY data-testid="plan-day">{day}</span>
                                    <div class="min-w-0">
                                        <PlanTask task=task overdue=overdue />
                                    </div>
                                </div>
                            }.into_any(),
                        }
                    />
                </div>
            })}
            {move || undated_words(built.get().undated).map(|said| view! {
                <p class="mt-2 text-xs text-stone-500 dark:text-stone-400" data-testid="plan-undated">
                    {said}
                </p>
            })}
            {move || {
                let n = built.get().earlier_events;
                (n > 0).then(|| view! {
                    <p class="mt-2 text-xs text-stone-500 dark:text-stone-400"
                        data-testid="earlier-events-note">
                        {format!("{} earlier: in History, below.", common::event::how_many(n))}
                    </p>
                })
            }}
            {move || cut.get().then(|| view! {
                <p class="mt-2 text-xs text-stone-500 dark:text-stone-400" data-testid="events-more">
                    "This project has more events than are shown here."
                </p>
            })}
        </SectionShell>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::event::Event;
    use common::id::{EventId, TaskId};
    use common::task::{Task, TaskPriority, TaskStatus};
    use common::when::{Date, Timestamp};
    use uuid::Uuid;

    fn day(d: u32) -> Date {
        common::when::ymd(2026, 12, d).unwrap()
    }

    fn event(n: u128, on: Date, label: Option<&str>) -> ListedEvent {
        ListedEvent {
            event: Event {
                id: EventId(Uuid::from_u128(n)),
                owner_id: "me".into(),
                node_id: None,
                title: format!("event {n}"),
                on_day: on,
                at_time: None,
                label: label.map(str::to_string),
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

    fn task(n: u128, due: Option<Date>) -> ListedTask {
        ListedTask {
            task: Task {
                id: TaskId(Uuid::from_u128(n)),
                node_id: NodeId(Uuid::from_u128(1)),
                owner_id: "me".into(),
                title: format!("task {n}"),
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
            blocked_by: 0,
            mentions: vec![],
            waiting: None,
        }
    }

    fn said(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::Heading { text, .. } => format!("# {text}"),
                Row::Event { day, event, due_by } => {
                    format!("{day:?} {} {due_by:?}", event.event.title)
                }
                Row::Task { day, task, overdue } => format!("{day:?} {} {overdue}", task.title),
            })
            .collect()
    }

    #[test]
    fn the_lines_say_a_day_once_and_lead_with_what_is_overdue() {
        let today = day(1);
        let events = [
            event(1, day(10), Some("milestone")),
            event(2, day(10), None),
        ];
        let tasks = [
            task(3, Some(day(10))),
            task(4, Some(common::when::ymd(2026, 11, 20).unwrap())),
            task(5, Some(day(2))),
        ];
        let lines = rows(plan(&events, &tasks, today), today);
        assert_eq!(
            said(&lines),
            [
                "# Overdue",
                "None task 4 true",
                "# December 2026",
                "Some(\"Tomorrow\") task 5 false",
                "Some(\"Thu 10\") event 1 Some(3)",
                "None event 2 None",
                "None task 3 false",
            ]
        );
    }

    #[test]
    fn a_line_is_drawn_again_only_when_what_it_shows_changed() {
        let today = day(1);
        let events = [event(1, day(10), Some("milestone"))];
        let before = rows(plan(&events, &[task(3, Some(day(20)))], today), today);
        // A task due before the milestone changes the milestone's count,
        // and so its line; the other task's line is the same line.
        let after = rows(
            plan(
                &events,
                &[task(3, Some(day(20))), task(4, Some(day(5)))],
                today,
            ),
            today,
        );
        let keys = |rows: &[Row]| rows.iter().map(Row::key).collect::<Vec<_>>();
        let (before, after) = (keys(&before), keys(&after));
        assert_ne!(before[1], after[2], "the milestone's count changed");
        assert_eq!(before[2], after[3], "task 3 is untouched");
        // No two lines share a key.
        let mut unique = after.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), after.len());
    }
}
