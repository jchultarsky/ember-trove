//! The weekly review (#460, slice 1): one page, read once a week, over
//! reads the app already makes. Rules in `common::review`.
//!
//! - **Each read fails on its own** (the Calendar's rule): the tasks
//!   (`/tasks/all`: sections "They owe" and "We owe, overdue", and the
//!   tasks of "Next week"), the week's events (`/events`), and the quiet
//!   review (its own section, as on the dashboard).
//! - Nothing here writes; every row is a link to where the thing is
//!   changed. A title, a name and a label are text.
//! - Every day is the reader's own (`local_today`).

use common::review::{
    AheadItem, ahead, preps, they_owe, we_owe_overdue, week_ahead, younger_words,
};
use common::task::MyDayTask;
use common::task_waiting::age_words;
use common::when::{Date, Strf};
use leptos::prelude::*;

use crate::components::format_helpers::local_today;
use crate::components::load_error::LoadError;
use crate::components::page_header::PageHeader;
use crate::components::prep_sheet::PREP_ICON;
use crate::markdown::markdown_inline_plain_text;

/// The icon of the review, in the sidebar and on its page.
pub const REVIEW_ICON: &str = "fact_check";

const SECTION: &str = "rounded-lg border border-stone-200 dark:border-stone-800 bg-white \
    dark:bg-stone-900 px-4 py-3 space-y-2";
const H2: &str = "text-sm font-semibold text-stone-800 dark:text-stone-200";
const META: &str = "text-xs text-stone-500 dark:text-stone-400";
const LINK: &str = "underline decoration-stone-300 dark:decoration-stone-600 underline-offset-2 \
    hover:text-ember";
const ROW: &str = "text-sm text-stone-800 dark:text-stone-200 min-w-0 break-words";

fn task_href(t: &MyDayTask) -> String {
    format!("/nodes/{}?task={}", t.task.node_id, t.task.id)
}

/// A task as a row: its title (a link to it), its Project, and `extra`.
fn task_row(t: &MyDayTask, extra: Option<String>) -> impl IntoView + use<> {
    let title = markdown_inline_plain_text(&t.task.title);
    let project = t.node_title.clone();
    view! {
        <li class=ROW data-testid="review-task" data-task-id=t.task.id.to_string()>
            <a class=LINK href=task_href(t)>{title}</a>
            {project.map(|p| view! { <span class=META>" · "{p}</span> })}
            {extra.map(|e| view! { <span class=META>" · "{e}</span> })}
        </li>
    }
}

#[component]
pub fn ReviewView() -> impl IntoView {
    let today = local_today();
    let tasks = LocalResource::new(crate::api::list_open_tasks);
    let (from, to) = week_ahead(today);
    let events = LocalResource::new(move || crate::api::fetch_events(from, to));
    let quiet_refresh = RwSignal::new(0u32);

    view! {
        <div class="flex flex-col h-full" data-testid="review-page">
            <PageHeader icon=REVIEW_ICON title="Weekly review" />
            <div class="flex-1 overflow-y-auto px-4 md:px-6 py-4 space-y-4 max-w-3xl">
                {move || match tasks.get() {
                    None => view! { <p class=META>"Loading\u{2026}"</p> }.into_any(),
                    Some(Err(_)) => view! {
                        <LoadError what="your tasks" on_retry=Callback::new(move |()| tasks.refetch()) />
                    }.into_any(),
                    Some(Ok(list)) => view! {
                        <TheyOweSection tasks=list.clone() today=today />
                        <OverdueSection tasks=list today=today />
                    }.into_any(),
                }}
                <AheadSection tasks=tasks events=events today=today />
                <section class=SECTION data-testid="review-quiet" aria-labelledby="review-quiet-h">
                    <h2 id="review-quiet-h" class=H2>"Quiet projects"</h2>
                    <crate::components::quiet_review::QuietReviewSection refresh=quiet_refresh />
                    <p class=META>"Projects nobody has touched in a while show here, and on the dashboard."</p>
                </section>
            </div>
        </div>
    }
}

/// Section 1: what others owe us, by party, the longest waiting first.
#[component]
fn TheyOweSection(tasks: Vec<MyDayTask>, today: Date) -> impl IntoView {
    let owed = they_owe(&tasks, today);
    let rest = younger_words(&owed);
    let empty = owed.parties.is_empty();
    view! {
        <section class=SECTION data-testid="review-they-owe" aria-labelledby="review-they-owe-h">
            <h2 id="review-they-owe-h" class=H2>"They owe, waiting longest"</h2>
            {empty.then(|| view! {
                <p class=META data-testid="review-they-owe-none">"Nothing has waited a week or more."</p>
            })}
            {owed.parties.into_iter().map(|p| {
                let name = p.party.name().unwrap_or("Someone").to_string();
                let link = p.party.link();
                let longest = age_words(today - common::when::Duration::days(p.longest(today)), today);
                view! {
                    <div data-testid="review-party">
                        <h3 class="text-sm font-medium text-stone-700 dark:text-stone-300">
                            {match link {
                                Some(href) => view! { <a class=LINK href=href>{name}</a> }.into_any(),
                                None => view! { <span>{name}</span> }.into_any(),
                            }}
                            <span class=META>" · longest "{longest}</span>
                        </h3>
                        <ul class="space-y-1 mt-1">
                            {p.tasks.iter().map(|t| {
                                let age = t.waiting.as_ref().map(|w| age_words(w.since, today));
                                task_row(t, age)
                            }).collect_view()}
                        </ul>
                    </div>
                }
            }).collect_view()}
            {rest.map(|r| view! { <p class=META data-testid="review-they-owe-rest">{r}</p> })}
        </section>
    }
}

/// Section 3: what we owe that is overdue.
#[component]
fn OverdueSection(tasks: Vec<MyDayTask>, today: Date) -> impl IntoView {
    let overdue = we_owe_overdue(&tasks, today);
    let empty = overdue.is_empty();
    view! {
        <section class=SECTION data-testid="review-overdue" aria-labelledby="review-overdue-h">
            <h2 id="review-overdue-h" class=H2>"We owe, overdue"</h2>
            {empty.then(|| view! { <p class=META data-testid="review-overdue-none">"Nothing overdue."</p> })}
            <ul class="space-y-1">
                {overdue.iter().map(|t| {
                    let due = t.task.due_date.map(|d| format!("due {}", d.strf("%a %-d %b")));
                    task_row(t, due)
                }).collect_view()}
            </ul>
        </section>
    }
}

/// Section 4: the week ahead, by day, with a Prep link per Project.
#[component]
fn AheadSection(
    tasks: LocalResource<Result<Vec<MyDayTask>, crate::error::UiError>>,
    events: LocalResource<Result<common::event::EventList, crate::error::UiError>>,
    today: Date,
) -> impl IntoView {
    move || {
        let evs = match events.get() {
            None => return view! { <section class=SECTION><p class=META>"Loading\u{2026}"</p></section> }.into_any(),
            Some(Err(_)) => {
                return view! {
                    <section class=SECTION data-testid="review-ahead">
                        <LoadError what="the week ahead" on_retry=Callback::new(move |()| events.refetch()) />
                    </section>
                }
                .into_any();
            }
            Some(Ok(l)) => l.events,
        };
        // Without the tasks (their own failure is said above), the week
        // shows its events alone.
        let ts = tasks.get().and_then(Result::ok).unwrap_or_default();
        let days = ahead(&evs, &ts, today);
        let prep = preps(&days);
        let empty = days.is_empty();
        view! {
            <section class=SECTION data-testid="review-ahead" aria-labelledby="review-ahead-h">
                <h2 id="review-ahead-h" class=H2>"Next week"</h2>
                {empty.then(|| view! { <p class=META data-testid="review-ahead-none">"Nothing planned for the next seven days."</p> })}
                {days.into_iter().map(|d| view! {
                    <div class="grid grid-cols-[6rem_1fr] gap-2" data-testid="review-day" data-date=d.day.to_string()>
                        <h3 class="text-xs font-medium text-stone-500 dark:text-stone-400 pt-0.5">
                            {common::plan::day_words(d.day, today)}
                        </h3>
                        <ul class="space-y-1 min-w-0">
                            {d.items.into_iter().map(|item| match item {
                                AheadItem::Milestone(e) | AheadItem::Event(e) => {
                                    let milestone = common::plan::is_milestone(e.event.label.as_deref());
                                    let time = e.event.at_time.map(|t| t.strf("%H:%M").to_string());
                                    view! {
                                        <li class=ROW data-testid="review-event" data-milestone=milestone.then_some("true")>
                                            {milestone.then(|| view! {
                                                <span class="material-symbols-outlined align-middle mr-1" style="font-size:14px;"
                                                    aria-label="Milestone">{crate::components::events::MILESTONE_ICON}</span>
                                            })}
                                            {time.map(|t| view! { <span class="tabular-nums text-stone-500 mr-1">{t}</span> })}
                                            <span class="font-medium">{e.event.title.clone()}</span>
                                            {e.event.node_id.zip(e.node_title.clone()).map(|(id, title)| view! {
                                                <span class=META>" · "<a class=LINK href=format!("/nodes/{id}")>{title}</a></span>
                                            })}
                                        </li>
                                    }.into_any()
                                }
                                AheadItem::Task(t) => task_row(&t, Some("due".to_string())).into_any(),
                            }).collect_view()}
                        </ul>
                    </div>
                }).collect_view()}
                {(!prep.is_empty()).then(|| view! {
                    <p class="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs" data-testid="review-preps">
                        <span class=META>"Prepare:"</span>
                        {prep.into_iter().map(|(id, title)| view! {
                            <a class=format!("{LINK} inline-flex items-center gap-0.5") href=format!("/nodes/{id}/prep")
                                data-testid="review-prep">
                                <span aria-hidden="true" class="material-symbols-outlined" style="font-size:14px;">{PREP_ICON}</span>
                                {title}
                            </a>
                        }).collect_view()}
                    </p>
                })}
            </section>
        }
        .into_any()
    }
}
