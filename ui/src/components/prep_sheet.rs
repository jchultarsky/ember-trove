//! The prep sheet (readiness, slice 3; #449): one Project on one page,
//! read before a call. `/nodes/:id/prep`.
//!
//! Rules kept here:
//! - **A view over reads that exist.** The node, its Brief, its tasks,
//!   its events (`NodeEvents`), its People, the reader's own company
//!   links, its notes and its History changes: each route keeps its own
//!   rights and redaction, and nothing new is asked of the server. What
//!   is on the sheet and in what order is `common::prep`.
//! - **Each read fails on its own** (`LoadError` naming it); the rest
//!   stays on screen.
//! - **Read only.** Every item links to where it lives: a task to its row
//!   on the Project page, a person or a company to their page.
//! - Titles, names and notes are text. Never `inner_html`, except the
//!   Brief, through the shared `BriefBody`.
//! - It prints without the app's chrome (`.app-chrome` in `input.css`);
//!   its own controls are `print:hidden`.

use std::collections::HashMap;

use common::company_link::CompanyLink;
use common::history::{HistoryItem, merge_with_events};
use common::id::{NodeId, PersonId};
use common::ontology::{Capability, allows};
use common::prep::{
    NEXT_EVENTS, Since, changed_words, changes_since, next_events, start, whose_move,
};
use common::task::{ListedTask, is_overdue};
use common::when::Timestamp;
use leptos::prelude::*;

use crate::components::activity_lines::{action_detail, action_label, actor_display};
use crate::components::events::{MILESTONE_ICON, NodeEvents};
use crate::components::format_helpers::{format_relative_short, local_date, local_today};
use crate::components::load_error::LoadError;
use crate::components::node_brief::BriefBody;
use crate::components::task_row_scaffold::due_badge_view;
use crate::mention::title_words;

/// The palette's and the header's icon.
pub const PREP_ICON: &str = "fact_check";

const SECTION: &str = "rounded-lg border border-stone-200 dark:border-stone-800 \
    bg-white dark:bg-stone-900 p-4 space-y-2 break-inside-avoid";
const H2: &str = "text-sm font-semibold uppercase tracking-wide text-stone-500 dark:text-stone-400";
const H3: &str = "text-xs font-semibold text-stone-500 dark:text-stone-400";
const EMPTY: &str = "text-sm text-stone-500 dark:text-stone-400";
const LINE: &str = "text-sm text-stone-800 dark:text-stone-200 min-w-0 break-words";
const LINK: &str = "text-stone-800 dark:text-stone-100 hover:text-ember underline decoration-stone-300 \
    dark:decoration-stone-600 underline-offset-2";
const META: &str = "text-xs text-stone-500 dark:text-stone-400";

#[component]
pub fn PrepSheet(id: NodeId) -> impl IntoView {
    let node = LocalResource::new(move || crate::api::fetch_node(id));
    view! {
        <div class="max-w-3xl w-full mx-auto px-4 md:px-6 py-6 space-y-4" data-testid="prep-sheet">
            <Transition fallback=|| view! { <p class=EMPTY>"Loading…"</p> }>
                {move || node.get().map(|read| match read {
                    Err(_) => view! {
                        <LoadError what="this project" on_retry=Callback::new(move |()| node.refetch()) />
                    }.into_any(),
                    Ok(n) if !allows(&n.node_type, Capability::Plan) => view! {
                        <div class="space-y-2" data-testid="prep-not-a-project">
                            <p class=LINE>"A prep sheet is for a Project."</p>
                            <a class=LINK href=format!("/nodes/{id}")>"Back to "{n.title.clone()}</a>
                        </div>
                    }.into_any(),
                    Ok(n) => view! { <Sheet id=id title=n.title.clone() /> }.into_any(),
                })}
            </Transition>
        </div>
    }
}

#[component]
fn Sheet(id: NodeId, title: String) -> impl IntoView {
    let brief = LocalResource::new(move || crate::api::fetch_brief(id));
    let tasks = LocalResource::new(move || crate::api::fetch_tasks(id));
    let events = NodeEvents::new(id);
    let people = LocalResource::new(move || crate::api::fetch_node_people(id));
    // The reader's own links: a sharee sees none of the owner's.
    let links = LocalResource::new(crate::api::fetch_company_links);
    let notes = LocalResource::new(move || crate::api::fetch_notes(id));
    let changes = LocalResource::new(move || crate::api::fetch_history_changes(id));
    let since = RwSignal::new(Since::LastEvent);

    view! {
        <header class="flex flex-wrap items-start justify-between gap-2">
            <div class="min-w-0">
                <p class=META>"Prep sheet"</p>
                <h1 class="font-display text-2xl font-semibold text-stone-900 dark:text-stone-100 break-words">
                    {title}
                </h1>
            </div>
            <div class="flex flex-wrap items-center gap-2 print:hidden">
                <a class=LINK href=format!("/nodes/{id}") data-testid="prep-back">"Open the project"</a>
                // The latest call that has taken place (#457).
                {move || events.list.get().and_then(Result::ok).and_then(|l| {
                    common::debrief::last_call(
                        &l.events,
                        crate::components::format_helpers::local_today(),
                        crate::components::debrief::local_time_of_day(),
                    )
                    .filter(|e| e.may_edit)
                    .cloned()
                })
                .map(|e| view! {
                    <crate::components::debrief::DebriefButton node_id=id event=Some(e)
                        label="Debrief the last call" test_id="prep-debrief" />
                })}
                <button
                    type="button"
                    class="flex items-center gap-1 px-3 py-1.5 rounded-lg text-sm border border-stone-200
                        dark:border-stone-700 text-stone-700 dark:text-stone-200 hover:bg-stone-100
                        dark:hover:bg-stone-800"
                    on:click=move |_| {
                        if let Some(w) = web_sys::window() {
                            let _ = w.print();
                        }
                    }
                >
                    <span aria-hidden="true" class="material-symbols-outlined" style="font-size:18px;">"print"</span>
                    "Print"
                </button>
            </div>
        </header>

        <section class=SECTION data-testid="prep-brief" aria-labelledby="prep-brief-h">
            <h2 id="prep-brief-h" class=H2>"Brief"</h2>
            {move || brief.get().map(|read| match read {
                Ok(Some(b)) => view! { <BriefBody brief=b /> }.into_any(),
                Ok(None) => view! { <p class=EMPTY>"No Brief yet."</p> }.into_any(),
                Err(_) => view! {
                    <LoadError what="the Brief" on_retry=Callback::new(move |()| brief.refetch()) />
                }.into_any(),
            })}
        </section>

        <section class=SECTION data-testid="prep-moves" aria-labelledby="prep-moves-h">
            <h2 id="prep-moves-h" class=H2>"Whose move"</h2>
            {move || tasks.get().map(|read| match read {
                Err(_) => view! {
                    <LoadError what="the tasks" on_retry=Callback::new(move |()| tasks.refetch()) />
                }.into_any(),
                Ok(list) => {
                    let moves = whose_move(&list);
                    view! {
                        <div class="grid gap-4 sm:grid-cols-2">
                            <TaskList
                                node=id
                                heading="We owe"
                                testid="prep-we-owe"
                                empty="Nothing open."
                                tasks=moves.we_owe
                                say_changed=false
                            />
                            <TaskList
                                node=id
                                heading="They owe"
                                testid="prep-they-owe"
                                empty="Nothing waiting."
                                tasks=moves.they_owe
                                say_changed=true
                            />
                        </div>
                    }.into_any()
                }
            })}
        </section>

        <section class=SECTION data-testid="prep-next" aria-labelledby="prep-next-h">
            <h2 id="prep-next-h" class=H2>"Coming up"</h2>
            {move || match events.list.get() {
                None => None,
                Some(Err(())) => Some(view! {
                    <LoadError what="the events" on_retry=Callback::new(move |()| events.reread()) />
                }.into_any()),
                Some(Ok(read)) => {
                    let next = next_events(&read.events, local_today());
                    Some(if next.is_empty() {
                        view! { <p class=EMPTY>"Nothing planned."</p> }.into_any()
                    } else {
                        view! {
                            <ul class="space-y-1">
                                {next.into_iter().map(|e| {
                                    let milestone = common::plan::is_milestone(e.event.label.as_deref());
                                    view! {
                                        <li class=LINE data-testid="prep-event">
                                            {milestone.then(|| view! {
                                                <span class="material-symbols-outlined align-middle mr-1 text-stone-500"
                                                    style="font-size:16px;" aria-label="Milestone">{MILESTONE_ICON}</span>
                                            })}
                                            <span class="font-medium">{e.event.title.clone()}</span>
                                            <span class=META>" · "{common::event::when_words(e.event.on_day, e.event.at_time)}</span>
                                        </li>
                                    }
                                }).collect_view()}
                            </ul>
                        }.into_any()
                    })
                }
            }}
            <p class=format!("{META} sr-only")>{format!("At most {NEXT_EVENTS}.")}</p>
        </section>

        <section class=SECTION data-testid="prep-people" aria-labelledby="prep-people-h">
            <h2 id="prep-people-h" class=H2>"Who is involved"</h2>
            {move || people.get().map(|read| match read {
                Err(_) => view! {
                    <LoadError what="the people" on_retry=Callback::new(move |()| people.refetch()) />
                }.into_any(),
                Ok(list) if list.is_empty() => view! { <p class=EMPTY>"Nobody added yet."</p> }.into_any(),
                Ok(list) => {
                    // A secondary read: failed or still loading, no companies.
                    let mut by_person: HashMap<PersonId, Vec<CompanyLink>> = HashMap::new();
                    if let Some(Ok(all)) = links.get() {
                        for link in all {
                            by_person.entry(link.person_id).or_default().push(link);
                        }
                    }
                    view! {
                        <ul class="space-y-1.5">
                            {list.into_iter().map(|m| {
                                let mine = m.person.is_some();
                                let companies = if mine { by_person.remove(&m.person_id).unwrap_or_default() } else { Vec::new() };
                                view! {
                                    <li class=LINE data-testid="prep-person">
                                        {if mine {
                                            view! { <a class=LINK href=format!("/people/{}", m.person_id)>{m.display_name.clone()}</a> }.into_any()
                                        } else {
                                            view! { <span class="font-medium">{m.display_name.clone()}</span> }.into_any()
                                        }}
                                        {m.role.clone().map(|r| view! { <span class=META>" · "{r}</span> })}
                                        {(!companies.is_empty()).then(|| view! {
                                            <span class=META data-testid="prep-person-companies">
                                                " · "
                                                {companies.into_iter().enumerate().map(|(i, l)| view! {
                                                    {(i > 0).then_some(", ")}
                                                    {l.title.clone().map(|t| format!("{t}, "))}
                                                    <a class=LINK href=format!("/companies/{}", l.company.id)>{l.company.name.clone()}</a>
                                                }).collect_view()}
                                            </span>
                                        })}
                                    </li>
                                }
                            }).collect_view()}
                        </ul>
                    }.into_any()
                }
            })}
        </section>

        <section class=SECTION data-testid="prep-changes" aria-labelledby="prep-changes-h">
            <div class="flex flex-wrap items-center justify-between gap-2">
                <h2 id="prep-changes-h" class=H2>"What changed"</h2>
                <div class="flex gap-1 print:hidden" role="group" aria-label="What changed since">
                    <SinceButton since=since value=Since::LastEvent label="Since the last event" />
                    <SinceButton since=since value=Since::Window label="Last 30 days" />
                </div>
            </div>
            {move || {
                let notes_read = notes.get()?;
                let Ok(notes_list) = notes_read else {
                    return Some(view! {
                        <LoadError what="the notes" on_retry=Callback::new(move |()| notes.refetch()) />
                    }.into_any());
                };
                // Each of the other two fails on its own, and says so.
                let (change_list, more, changes_failed) = match changes.get() {
                    Some(Ok((list, more))) => (list, more, false),
                    Some(Err(_)) => (Vec::new(), false, true),
                    None => return None,
                };
                if !events.answered() {
                    return None;
                }
                let occurred = events.occurred();
                let from = start(since.get(), &occurred, Timestamp::now());
                let found = changes_since(merge_with_events(notes_list, change_list, more, occurred), from.at);
                let count = found.items.len();
                Some(view! {
                    <p class=META data-testid="prep-since">
                        {from.words()}" · "{count}{if count == 1 { " entry" } else { " entries" }}
                    </p>
                    {changes_failed.then(|| view! {
                        <p class=META role="alert" data-testid="prep-changes-failed">
                            "Couldn't load the changes; notes and events are shown."
                        </p>
                    })}
                    {events.failed().then(|| view! {
                        <p class=META role="alert">"Couldn't load the events; notes and changes are shown."</p>
                    })}
                    {found.cut.then(|| view! {
                        <p class=META data-testid="prep-changes-cut">"Older changes in that time were not loaded: see History."</p>
                    })}
                    {if count == 0 {
                        view! { <p class=EMPTY>"Nothing in that time."</p> }.into_any()
                    } else {
                        view! {
                            <ul class="space-y-1.5" data-testid="prep-change-list">
                                {found.items.into_iter().map(change_line).collect_view()}
                            </ul>
                        }.into_any()
                    }}
                }.into_any())
            }}
        </section>
    }
}

#[component]
fn SinceButton(since: RwSignal<Since>, value: Since, label: &'static str) -> impl IntoView {
    view! {
        <button
            type="button"
            aria-pressed=move || if since.get() == value { "true" } else { "false" }
            class=move || {
                let on = since.get() == value;
                format!(
                    "px-2 py-1 rounded-md text-xs border {}",
                    if on {
                        "border-stone-400 bg-stone-100 text-stone-900 dark:border-stone-500 dark:bg-stone-800 dark:text-stone-100"
                    } else {
                        "border-stone-200 text-stone-600 dark:border-stone-700 dark:text-stone-300 hover:bg-stone-50 dark:hover:bg-stone-800"
                    }
                )
            }
            on:click=move |_| since.set(value)
        >
            {label}
        </button>
    }
}

#[component]
fn TaskList(
    node: NodeId,
    heading: &'static str,
    testid: &'static str,
    empty: &'static str,
    tasks: Vec<ListedTask>,
    /// Say when each last changed (what they owe: how long it has sat).
    say_changed: bool,
) -> impl IntoView {
    let today = local_today();
    view! {
        <div data-testid=testid class="space-y-1 min-w-0">
            <h3 class=H3>{heading}" ("{tasks.len()}")"</h3>
            {if tasks.is_empty() {
                view! { <p class=EMPTY>{empty}</p> }.into_any()
            } else {
                view! {
                    <ul class="space-y-1">
                        {tasks.into_iter().map(|t| {
                            let words = title_words(&t.title, &t.mentions);
                            let due = t.due_date.map(|d| due_badge_view(d, is_overdue(&t.status, Some(d), today)));
                            // Who it waits on and since when, once recorded (#455);
                            // before that, only when it last changed.
                            let waited = say_changed
                                .then(|| t.waiting.as_ref().map(|w| common::task_waiting::row_words(w, today)))
                                .flatten();
                            let changed = (say_changed && waited.is_none())
                                .then(|| changed_words(local_date(&t.updated_at), today));
                            view! {
                                <li class=LINE data-testid="prep-task" data-prep-task=t.id.to_string()>
                                    <a class=LINK href=format!("/nodes/{node}?task={}", t.id)>{words}</a>
                                    {due.map(|d| view! { <span class="ml-2 text-xs">{d}</span> })}
                                    {waited.map(|w| view! { <span class=format!("ml-2 {META}") data-testid="prep-waiting">{w}</span> })}
                                    {changed.map(|c| view! { <span class=format!("ml-2 {META}") data-testid="prep-changed">{c}</span> })}
                                </li>
                            }
                        }).collect_view()}
                    </ul>
                }.into_any()
            }}
        </div>
    }
}

/// The icon of a line of what changed, by its kind.
fn change_icon(kind: &str) -> &'static str {
    match kind {
        "note" => "sticky_note_2",
        "event" => "event",
        _ => "history",
    }
}

/// One line of what changed. Text only.
fn change_line(item: HistoryItem) -> impl IntoView {
    let when = format_relative_short(&item.at());
    let (kind, text) = match &item {
        HistoryItem::Note(note) => ("note", common::note::note_title(&note.note.body)),
        HistoryItem::Change(entry) => {
            let mut line = format!("{} {}", actor_display(entry), action_label(entry));
            if let Some(detail) = action_detail(entry) {
                line.push_str(" · ");
                line.push_str(&detail);
            }
            ("change", line)
        }
        HistoryItem::Event(occurred) => (
            "event",
            format!(
                "{} · {}",
                occurred.event.event.title,
                common::event::when_words(
                    occurred.event.event.on_day,
                    occurred.event.event.at_time
                )
            ),
        ),
    };
    let icon = change_icon(kind);
    view! {
        <li class="flex items-start gap-2" data-testid="prep-change" data-kind=kind>
            <span aria-hidden="true" class="material-symbols-outlined text-stone-400 mt-0.5" style="font-size:16px;">
                {icon}
            </span>
            <span class=LINE>{text}</span>
            <span class=format!("ml-auto shrink-0 {META}")>{when}</span>
        </li>
    }
}
