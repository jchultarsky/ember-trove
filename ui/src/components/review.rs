//! The weekly review (#460, slice 1): one page, read once a week, over
//! reads the app already makes. Rules in `common::review`.
//!
//! - **Each read fails on its own** (the Calendar's rule): the tasks
//!   (`/tasks/all`: sections "They owe" and "We owe, overdue", and the
//!   tasks of "Next week"), the week's events (`/events`), and the quiet
//!   review (its own section, as on the dashboard).
//! - Nothing here writes but slice 2's two controls on a call (#460):
//!   Debrief (the shared `DebriefButton`) and "No debrief needed" (the
//!   reader's own mark, with Undo). Every other row is a link to where
//!   the thing is changed. A title, a name and a label are text.
//! - The calls are a read of their own (`/events` over
//!   `review::calls_window`); `review::calls_to_debrief` decides which.
//! - Every day is the reader's own (`local_today`).
//! - **The undated sweep** (#467) closes the page: the reader's open tasks
//!   with no date and no next step (`review::undated`), from the tasks
//!   read and the reader's own keeps (`/review/kept-tasks`, a read of its
//!   own). Each row offers Date it, Decision and Keep undated; each
//!   applies at once (`PATCH /tasks/{id}`, or the keep), and the row
//!   leaves the list.

use common::event::ListedEvent;
use common::id::EventId;
use common::review::{
    AheadItem, ahead, calls_to_debrief, calls_window, preps, they_owe, undated, undated_words,
    we_owe_overdue, week_ahead, younger_words,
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
    let (calls_from, calls_to) = calls_window(today);
    let calls = LocalResource::new(move || crate::api::fetch_events(calls_from, calls_to));
    // A debrief saved here: the call leaves the list, and its tasks show.
    provide_context(crate::components::debrief::DebriefWritten(Callback::new(
        move |()| {
            calls.refetch();
            tasks.refetch();
        },
    )));

    view! {
        <div class="flex flex-col h-full" data-testid="review-page">
            <PageHeader icon=REVIEW_ICON title="Weekly review">
                <ReviewControls />
            </PageHeader>
            <div class="flex-1 overflow-y-auto px-4 md:px-6 py-4 space-y-4 max-w-3xl">
                {move || match tasks.get() {
                    None => view! { <p class=META>"Loading\u{2026}"</p> }.into_any(),
                    Some(Err(_)) => view! {
                        <LoadError what="your tasks" on_retry=Callback::new(move |()| tasks.refetch()) />
                    }.into_any(),
                    Some(Ok(list)) => view! { <TheyOweSection tasks=list today=today /> }.into_any(),
                }}
                <CallsSection calls=calls today=today />
                {move || tasks.get().and_then(Result::ok).map(|list| view! {
                    <OverdueSection tasks=list today=today />
                })}
                <AheadSection tasks=tasks events=events today=today />
                <section class=SECTION data-testid="review-quiet" aria-labelledby="review-quiet-h">
                    <h2 id="review-quiet-h" class=H2>"Quiet projects"</h2>
                    <crate::components::quiet_review::QuietReviewSection refresh=quiet_refresh />
                    <p class=META>"Projects nobody has touched in a while show here, and on the dashboard."</p>
                </section>
                <UndatedSection tasks=tasks today=today />
            </div>
        </div>
    }
}

/// The review day and "Reviewed" (#460, slice 3). "Reviewed" dismisses
/// this week's bell item, and is offered only while the bell has one: the
/// list is the server's, so nothing here decides the week.
#[component]
fn ReviewControls() -> impl IntoView {
    use common::notification::Kind;
    let bell = use_context::<crate::components::notifications::Notifications>();
    let day = LocalResource::new(crate::api::fetch_review_day);
    let item = move || {
        bell.and_then(|b| b.list.get())
            .and_then(|l| l.items.into_iter().find(|n| n.kind == Kind::WeeklyReview))
    };
    let busy = RwSignal::new(false);
    let reviewed = move |key: String| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        leptos::task::spawn_local(async move {
            match crate::api::dismiss_notification(local_today(), key).await {
                Ok(()) => {
                    if let Some(b) = bell {
                        b.load();
                    }
                    crate::components::toast::push_toast(
                        crate::components::toast::ToastLevel::Success,
                        "Reviewed for this week.",
                    );
                }
                Err(e) => crate::components::toast::push_toast(
                    crate::components::toast::ToastLevel::Error,
                    format!("Couldn\u{2019}t mark it reviewed: {e}"),
                ),
            }
            busy.try_set(false);
        });
    };
    let choose = move |ev: web_sys::Event| {
        let Ok(n) = event_target_value(&ev).parse::<u8>() else {
            return;
        };
        leptos::task::spawn_local(async move {
            match crate::api::set_review_day(n).await {
                Ok(_) => {
                    if let Some(b) = bell {
                        b.load();
                    }
                }
                Err(e) => crate::components::toast::push_toast(
                    crate::components::toast::ToastLevel::Error,
                    format!("Couldn\u{2019}t change the review day: {e}"),
                ),
            }
        });
    };
    const DAYS: [&str; 7] = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    view! {
        <div class="flex flex-wrap items-center gap-2">
            {move || day.get().and_then(Result::ok).map(|d| view! {
                <label class=META for="review-day">"Review on"</label>
                <select id="review-day" data-testid="review-day"
                    class="text-xs rounded-md border border-stone-200 dark:border-stone-700 \
                        bg-white dark:bg-stone-900 px-1.5 py-1"
                    on:change=choose>
                    {DAYS.iter().enumerate().map(|(i, name)| {
                        let n = u8::try_from(i + 1).unwrap_or(5);
                        view! { <option value=n.to_string() selected=n == d.weekday>{*name}</option> }
                    }).collect_view()}
                </select>
            })}
            {move || item().map(|n| {
                let key = n.key.clone();
                view! {
                    <button type="button" data-testid="review-done"
                        class="inline-flex items-center gap-1 rounded-md bg-ember text-white text-xs \
                            font-medium px-2.5 py-1 hover:opacity-90"
                        aria-disabled=move || busy.get().to_string()
                        on:click=move |_| reviewed(key.clone())>
                        <span aria-hidden="true" class="material-symbols-outlined" style="font-size:16px;">"check"</span>
                        "Reviewed"
                    </button>
                }
            })}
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

/// Section 2: calls of the last two weeks with no debrief (D7).
#[component]
fn CallsSection(
    calls: LocalResource<Result<common::event::EventList, crate::error::UiError>>,
    today: Date,
) -> impl IntoView {
    // Calls marked here, gone from the list until Undo or the next read.
    let hidden: RwSignal<Vec<EventId>> = RwSignal::new(Vec::new());
    move || {
        let list = match calls.get() {
            None => return view! { <section class=SECTION><p class=META>"Loading\u{2026}"</p></section> }.into_any(),
            Some(Err(_)) => {
                return view! {
                    <section class=SECTION data-testid="review-calls">
                        <LoadError what="your calls" on_retry=Callback::new(move |()| calls.refetch()) />
                    </section>
                }
                .into_any();
            }
            Some(Ok(l)) => l.events,
        };
        let now = crate::components::debrief::local_time_of_day();
        let shown = Signal::derive(move || {
            let hide = hidden.get();
            calls_to_debrief(&list, today, now)
                .into_iter()
                .filter(|e| !hide.contains(&e.event.id))
                .collect::<Vec<_>>()
        });
        view! {
            <section class=SECTION data-testid="review-calls" aria-labelledby="review-calls-h">
                <h2 id="review-calls-h" class=H2>"Calls not debriefed"</h2>
                {move || shown.get().is_empty().then(|| view! {
                    <p class=META data-testid="review-calls-none">"Every call of the last two weeks is debriefed."</p>
                })}
                <ul class="space-y-1">
                    <For each=move || shown.get() key=|e| e.event.id let:e>
                        {call_row(e, today, hidden)}
                    </For>
                </ul>
            </section>
        }
        .into_any()
    }
}

/// One call: when, its title, its Project, Debrief and "No debrief needed".
fn call_row(e: ListedEvent, today: Date, hidden: RwSignal<Vec<EventId>>) -> impl IntoView {
    let id = e.event.id;
    let title = e.event.title.clone();
    let when = format!(
        "{}{}",
        common::plan::day_words(e.event.on_day, today),
        e.event
            .at_time
            .map(|t| format!(" {}", t.strf("%H:%M")))
            .unwrap_or_default()
    );
    let project = e.event.node_id.zip(e.node_title.clone());
    let node = e.event.node_id;
    let busy = RwSignal::new(false);
    let mark = Callback::new(move |()| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            match crate::api::mark_no_debrief_needed(id, true).await {
                Ok(()) => {
                    hidden.try_update(|h| h.push(id));
                    crate::components::toast::push_undo_toast(
                        "Marked: no debrief needed.",
                        std::sync::Arc::new(move || {
                            wasm_bindgen_futures::spawn_local(async move {
                                match crate::api::mark_no_debrief_needed(id, false).await {
                                    Ok(()) => {
                                        hidden.try_update(|h| h.retain(|x| *x != id));
                                    }
                                    Err(err) => crate::components::toast::push_toast(
                                        crate::components::toast::ToastLevel::Error,
                                        format!("Couldn\u{2019}t undo: {err}"),
                                    ),
                                }
                            });
                        }),
                    );
                }
                Err(err) => crate::components::toast::push_toast(
                    crate::components::toast::ToastLevel::Error,
                    format!("Couldn\u{2019}t mark the call: {err}"),
                ),
            }
            busy.try_set(false);
        });
    });
    view! {
        <li class="flex flex-wrap items-center gap-x-2 gap-y-1" data-testid="review-call"
            data-event-id=id.to_string()>
            <span class=format!("{META} tabular-nums")>{when}</span>
            <span class=format!("{ROW} font-medium")>{title.clone()}</span>
            {project.map(|(pid, ptitle)| view! {
                <span class=META>" · "<a class=LINK href=format!("/nodes/{pid}")>{ptitle}</a></span>
            })}
            <span class="ml-auto flex items-center gap-1">
                {node.map(|n| view! {
                    <crate::components::debrief::DebriefButton node_id=n event=Some(e.clone())
                        label=format!("Debrief {title}") test_id="review-debrief" />
                })}
                <crate::components::icon_button::IconButton icon="check"
                    label=format!("No debrief needed for {title}") on_click=mark />
            </span>
        </li>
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

/// The last section (#467): open tasks with no date and no next step.
/// Not there while either read is pending; a failed keeps read says so
/// (the tasks' own failure is said at the top of the page).
#[component]
fn UndatedSection(
    tasks: LocalResource<Result<Vec<MyDayTask>, crate::error::UiError>>,
    today: Date,
) -> impl IntoView {
    let kept = LocalResource::new(crate::api::fetch_kept_tasks);
    // Rows dealt with on this page: they leave at once, whatever the
    // next read says.
    let done: RwSignal<Vec<common::id::TaskId>> = RwSignal::new(Vec::new());
    move || {
        let list = tasks.get().and_then(Result::ok)?;
        let keeps = match kept.get()? {
            Ok(k) => k,
            Err(_) => {
                return Some(
                    view! {
                        <section class=SECTION data-testid="review-undated">
                            <LoadError what="what you kept undated"
                                on_retry=Callback::new(move |()| kept.refetch()) />
                        </section>
                    }
                    .into_any(),
                );
            }
        };
        let gone = done.get();
        let rows: Vec<MyDayTask> = undated(&list, &keeps, today, common::when::Timestamp::now())
            .into_iter()
            .filter(|t| !gone.contains(&t.task.id))
            .collect();
        let heading = if rows.is_empty() {
            "No open task without a date".to_string()
        } else {
            undated_words(rows.len())
        };
        Some(
            view! {
                <section class=SECTION data-testid="review-undated" aria-labelledby="review-undated-h">
                    <h2 id="review-undated-h" class=H2>{heading}</h2>
                    <p class=META>
                        "Date it, mark it as a decision for My Day, or keep it undated for four weeks."
                    </p>
                    <ul class="space-y-2">
                        {rows.into_iter().map(|t| undated_row(t, today, done)).collect_view()}
                    </ul>
                </section>
            }
            .into_any(),
        )
    }
}

fn undated_row(
    t: MyDayTask,
    today: Date,
    done: RwSignal<Vec<common::id::TaskId>>,
) -> impl IntoView {
    use crate::components::icon_button::IconButton;
    use crate::components::toast::{ToastLevel, push_toast};
    use common::task::UpdateTaskRequest;

    let id = t.task.id;
    let title = markdown_inline_plain_text(&t.task.title);
    let since = t.task.created_at.date().strf("%-d %b").to_string();
    let busy = RwSignal::new(false);
    let day = RwSignal::new(String::new());
    let date_id = format!("undated-day-{id}");

    // One write at a time per row; on success the row leaves.
    let act = move |what: &'static str, req: Option<UpdateTaskRequest>| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let res = match req {
                Some(req) => crate::api::update_task(id, &req).await.map(|_| ()),
                None => crate::api::keep_task_undated(id).await.map(|_| ()),
            };
            match res {
                Ok(()) => {
                    done.try_update(|d| d.push(id));
                }
                Err(err) => push_toast(ToastLevel::Error, format!("Couldn\u{2019}t {what}: {err}")),
            }
            busy.try_set(false);
        });
    };
    let date_it = Callback::new(move |()| {
        let Some(due) = common::when::parse_date(day.get_untracked().trim()) else {
            push_toast(ToastLevel::Error, "Choose a day first.".to_string());
            return;
        };
        act(
            "date the task",
            Some(UpdateTaskRequest {
                due_date: Some(Some(due)),
                ..Default::default()
            }),
        );
    });
    let decide = Callback::new(move |()| {
        act(
            "mark the decision",
            Some(UpdateTaskRequest {
                decision: Some(true),
                today: Some(today),
                ..Default::default()
            }),
        );
    });
    let keep = Callback::new(move |()| act("keep the task undated", None));

    view! {
        <li class="flex flex-wrap items-center gap-x-2 gap-y-1" data-testid="review-undated-task"
            data-undated-task=id.to_string() aria-busy=move || busy.get().to_string()>
            <a class=format!("{LINK} {ROW}") href=task_href(&t)>{title.clone()}</a>
            {t.node_title.clone().map(|p| view! { <span class=META>" · "{p}</span> })}
            <span class=META>{format!(" · since {since}")}</span>
            <span class="ml-auto flex items-center gap-1">
                <label class="sr-only" for=date_id.clone()>{format!("Due date for {title}")}</label>
                <input type="date" id=date_id data-testid="undated-day"
                    class="text-xs rounded border border-stone-300 dark:border-stone-700
                           bg-white dark:bg-stone-900 px-1 py-0.5"
                    prop:value=move || day.get()
                    on:input=move |ev| day.set(event_target_value(&ev))
                />
                <IconButton icon="event" label=format!("Date {title}") on_click=date_it />
                <IconButton icon=crate::components::task_row_scaffold::DECISION_ICON
                    label=format!("Mark {title} as a decision") on_click=decide />
                <IconButton icon="schedule" label=format!("Keep {title} undated for four weeks")
                    on_click=keep />
            </span>
        </li>
    }
}
