use common::birthday::BirthdayOn;
use common::calendar::{Compose, DayItem, event_opens, event_words, on_day, two_months};
use common::event::{EventInput, ListedEvent, normalize, parse_time_field};
use common::node::NodeType;
use common::task::{CreateTaskRequest, MyDayTask};
#[allow(unused_imports)]
use common::when::{Date, Strf, Weekday};
use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::app::TaskRefresh;
use crate::components::node_picker::NodePicker;
use crate::components::page_header::PageHeader;
use crate::components::task_common::{priority_color_hex, status_done};
use crate::components::task_row_scaffold::ComposeKindPicker;
use crate::components::toast::{ToastLevel, push_toast};
use leptos_router::hooks::use_navigate;

fn next_month(year: i32, month: u32) -> (i32, u32) {
    if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    }
}

fn prev_month(year: i32, month: u32) -> (i32, u32) {
    if month == 1 {
        (year - 1, 12)
    } else {
        (year, month - 1)
    }
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let (ny, nm) = next_month(year, month);
    common::when::ymd(ny, nm, 1)
        .and_then(|d| d.previous_day())
        .map(|d| u32::from(d.day()))
        .unwrap_or(30)
}

fn first_weekday(year: i32, month: u32) -> usize {
    common::when::ymd(year, month, 1)
        .map(|d| match d.weekday() {
            Weekday::Monday => 0,
            Weekday::Tuesday => 1,
            Weekday::Wednesday => 2,
            Weekday::Thursday => 3,
            Weekday::Friday => 4,
            Weekday::Saturday => 5,
            Weekday::Sunday => 6,
        })
        .unwrap_or(0)
}

const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn month_name(month: u32) -> &'static str {
    MONTH_NAMES[(month as usize).saturating_sub(1).min(11)]
}

/// Format the header label spanning two months.
/// Same year: "April \u{2013} May 2026". Different years: "December 2025 \u{2013} January 2026".
fn two_month_label(y1: i32, m1: u32, y2: i32, m2: u32) -> String {
    if y1 == y2 {
        format!("{} \u{2013} {} {}", month_name(m1), month_name(m2), y1)
    } else {
        format!(
            "{} {} \u{2013} {} {}",
            month_name(m1),
            y1,
            month_name(m2),
            y2
        )
    }
}

/// The kinds of node an event may be about (`common::event::kind_holds_events`).
const EVENT_NODES: &[NodeType] = &[NodeType::Project, NodeType::Area];

/// A chip's shape, shared by the three kinds; each adds its own tone and
/// its own icon, so a kind is never told by colour alone.
const CHIP: &str = "flex items-center gap-1 w-full text-left text-xs rounded px-1.5 py-0.5 \
     transition-colors hover:opacity-80 cursor-pointer";

/// Whether a click landed on a link or a button inside a day (a chip):
/// the day's own click, which opens the composer, then stands down.
fn on_a_control(ev: &web_sys::MouseEvent) -> bool {
    ev.target()
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        .and_then(|el| el.closest("a, button").ok().flatten())
        .is_some()
}

/// Puts the keyboard back on a day's cell when its composer closes: the
/// composer goes with what had the focus, and the next key would
/// otherwise go to the page's shortcuts.
fn focus_day(date: Date) {
    let cell = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| {
            d.query_selector(&format!("[data-date=\"{date}\"]"))
                .ok()
                .flatten()
        })
        .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok());
    if let Some(cell) = cell {
        let _ = cell.focus();
    }
}

/// A rule's words ("the title is required") as a sentence.
fn sentence(rule: &str) -> String {
    let mut chars = rule.chars();
    match chars.next() {
        Some(first) => format!("{}{}.", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

// ── DayComposer ──────────────────────────────────────────────────────────────

/// The composer of one day (#234; S11b, #383). Owner decision of
/// 2026-11-30: it makes a task, an event or a capture, by an explicit
/// choice.
/// - A task is its Project's, due that day (§9.3: a task has a Project).
/// - An event is on that day, on a Project or an Area or on none.
/// - A capture is led by the date (`capture::dated`): it has none of its
///   own.
#[component]
fn DayComposer(
    date: Date,
    composing: RwSignal<Option<Date>>,
    refresh: RwSignal<u32>,
) -> impl IntoView {
    let kind = RwSignal::new(Compose::Task.as_str().to_string());
    let title = RwSignal::new(String::new());
    let time = RwSignal::new(String::new());
    let node = RwSignal::new(None::<(common::id::NodeId, String)>);
    let refused = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    // A node chosen for one kind is not carried to another: an Area holds
    // an event and no task.
    Effect::new(move |before: Option<String>| {
        let now = kind.get();
        if before.is_some_and(|b| b != now) {
            node.set(None);
            refused.set(None);
        }
        now
    });

    let submit = move || {
        if busy.get_untracked() {
            return;
        }
        let what = Compose::parse(&kind.get_untracked());
        let typed = title.get_untracked().trim().to_string();
        if typed.is_empty() {
            return;
        }
        let chosen = node.get_untracked();
        if let Some(why) = what.refusal(chosen.is_some()) {
            refused.set(Some(why.to_string()));
            return;
        }
        // An event is checked here by the API's own rule, without the
        // round trip.
        let event = if what == Compose::Event {
            let made = parse_time_field(&time.get_untracked())
                .map_err(|e| sentence(&e.to_string()))
                .and_then(|at_time| {
                    normalize(EventInput {
                        title: typed.clone(),
                        on_day: date,
                        at_time,
                        label: None,
                        body: None,
                        node_id: chosen.as_ref().map(|(id, _)| *id),
                    })
                    .map_err(|e| sentence(&e.to_string()))
                });
            match made {
                Ok(input) => Some(input),
                Err(said) => {
                    refused.set(Some(said));
                    return;
                }
            }
        } else {
            None
        };
        busy.set(true);
        refused.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            let done = match (what, chosen, event) {
                (Compose::Task, Some((node_id, name)), _) => {
                    let req = CreateTaskRequest {
                        title: typed,
                        node_id: Some(node_id),
                        status: None,
                        priority: None,
                        focus_date: None,
                        due_date: Some(date),
                    };
                    crate::api::create_task(node_id, &req).await.map(|_| {
                        format!("Task added to {name} \u{2014} due {}", date.strf("%b %-d"))
                    })
                }
                (Compose::Event, _, Some(input)) => crate::api::create_event(&input)
                    .await
                    .map(|_| format!("Event added for {}", date.strf("%a %-d %b"))),
                _ => crate::api::create_capture(&common::capture::dated(date, &typed))
                    .await
                    .map(|_| format!("Added to Captures, dated {}", date.strf("%a %-d %b"))),
            };
            // The page may be gone by now.
            busy.try_set(false);
            match done {
                Ok(msg) => {
                    composing.try_set(None);
                    push_toast(ToastLevel::Success, msg);
                    refresh.try_update(|n| *n += 1);
                }
                Err(e) => {
                    refused.try_set(Some(format!("Couldn\u{2019}t add it: {e}")));
                }
            }
        });
    };

    let title_ref: NodeRef<leptos::html::Input> = NodeRef::new();
    // Tracked in an effect, not a frame callback (`.claude/rules/leptos.md`).
    Effect::new(move |_| {
        if let Some(el) = title_ref.get() {
            let _ = el.focus();
        }
    });
    const FIELD: &str = "w-full text-sm rounded-lg border border-stone-300 dark:border-stone-700 \
         bg-white dark:bg-stone-800 text-stone-800 dark:text-stone-200 px-2 py-1 \
         focus:outline-none focus:ring-1 focus:ring-amber-500";

    view! {
        <div class="mb-2 p-3 rounded-lg border border-amber-400 bg-white dark:bg-stone-900 space-y-2"
            data-testid="calendar-composer"
            role="group"
            aria-label=format!("Add to {}", date.strf("%A, %B %-d"))
            on:keydown=move |ev: web_sys::KeyboardEvent| {
                if ev.key() == "Escape" {
                    // The composer's own: it must not reach the page.
                    ev.stop_propagation();
                    composing.set(None);
                    focus_day(date);
                }
            }>
            <div class="flex flex-wrap items-center justify-between gap-2">
                <span class="text-sm font-semibold text-stone-700 dark:text-stone-300"
                    data-testid="composer-day">
                    {date.strf("%a %-d %b").to_string()}
                </span>
                <ComposeKindPicker value=kind />
            </div>
            <input type="text" node_ref=title_ref class=FIELD
                aria-label="Title" placeholder="Title\u{2026}" autocomplete="off"
                prop:value=move || title.get()
                on:input=move |ev| title.set(event_target_value(&ev))
                on:keydown=move |ev: web_sys::KeyboardEvent| {
                    if ev.key() == "Enter" {
                        ev.prevent_default();
                        submit();
                    }
                } />
            {move || match Compose::parse(&kind.get()) {
                Compose::Task => view! {
                    <NodePicker selected=node placeholder="Project\u{2026}"
                        only_type=NodeType::Project />
                }.into_any(),
                Compose::Event => view! {
                    <div class="grid gap-2 sm:grid-cols-[8rem_1fr]">
                        <input type="time" class=FIELD aria-label="Time (optional)"
                            data-testid="composer-time"
                            prop:value=move || time.get()
                            on:input=move |ev| time.set(event_target_value(&ev)) />
                        <NodePicker selected=node only_types=EVENT_NODES
                            placeholder="A Project or an Area (optional)\u{2026}" />
                    </div>
                    <p class="text-xs text-stone-500 dark:text-stone-400">
                        "On a Project or an Area, everyone who can see it sees this event. \
                         On none, only you do."
                    </p>
                }.into_any(),
                Compose::Capture => view! {
                    <p class="text-xs text-stone-500 dark:text-stone-400">
                        "Goes to Captures, with the date in front."
                    </p>
                }.into_any(),
            }}
            {move || refused.get().map(|said| view! {
                <p class="text-sm text-red-600 dark:text-red-400" role="alert">{said}</p>
            })}
            <div class="flex justify-end gap-2">
                <button type="button"
                    class="px-3 py-1 text-sm rounded-lg text-stone-600 dark:text-stone-400 \
                           hover:bg-stone-100 dark:hover:bg-stone-800 cursor-pointer"
                    on:click=move |_| {
                        composing.set(None);
                        focus_day(date);
                    }>"Cancel"</button>
                <button type="button"
                    class="inline-flex items-center gap-1 px-3 py-1 text-sm rounded-lg \
                           bg-amber-600 hover:bg-amber-700 text-white cursor-pointer \
                           aria-disabled:opacity-60"
                    aria-disabled=move || busy.get().to_string()
                    on:click=move |_| submit()>
                    <span class="material-symbols-outlined" style="font-size:16px;" aria-hidden="true">"add"</span>
                    "Add"
                </button>
            </div>
        </div>
    }
}

// ── MonthGrid (inner component) ──────────────────────────────────────────────

#[component]
fn MonthGrid(
    year: i32,
    month: u32,
    tasks: Vec<MyDayTask>,
    /// The whole view's events and birthdays: a day takes its own.
    events: StoredValue<Vec<ListedEvent>>,
    birthdays: StoredValue<Vec<BirthdayOn>>,
    today: Date,
    /// The day whose composer is open (shared by both month grids so only
    /// one is open at a time).
    composing: RwSignal<Option<Date>>,
    refresh: RwSignal<u32>,
) -> impl IntoView {
    let navigate = StoredValue::new(use_navigate());
    let days = days_in_month(year, month);
    let offset = first_weekday(year, month);
    let in_this_month = move |d: Date| d.year() == year && u32::from(u8::from(d.month())) == month;
    // Only a change of day: setting the day it already has would build the
    // composer again and drop what was typed in it.
    let open_composer = move |date: Date| {
        if composing.get_untracked() != Some(date) {
            composing.set(Some(date));
        }
    };

    view! {
        <div>
            <div class="text-sm font-semibold text-stone-600 dark:text-stone-300 mb-2 text-center">
                {format!("{} {}", month_name(month), year)}
            </div>

            // The composer of the chosen day, across the month's width: a
            // day's own cell is a seventh of a phone screen.
            {move || composing.get().filter(|d| in_this_month(*d)).map(|date| view! {
                <DayComposer date=date composing=composing refresh=refresh />
            })}

            // Day-of-week headers
            <div class="grid grid-cols-7 mb-1">
                {["Mon","Tue","Wed","Thu","Fri","Sat","Sun"].into_iter().map(|d| view! {
                    <div class="text-center text-xs font-semibold text-stone-400 \
                        dark:text-stone-500 py-1">
                        {d}
                    </div>
                }).collect_view()}
            </div>

            // Day cells
            <div class="grid grid-cols-7 gap-1">
                // Leading blank cells
                {(0..offset).map(|_| view! {
                    <div class="min-h-[80px] rounded-lg bg-stone-50 \
                        dark:bg-stone-900/30 opacity-30"/>
                }).collect_view()}

                {(1..=days).map(|day| {
                    let date = common::when::ymd(year, month, day)
                        .unwrap_or(today);
                    let is_today = date == today;
                    // Birthdays, then events by time, then tasks due
                    // (`common::calendar::on_day`).
                    let items = birthdays.with_value(|b| {
                        events.with_value(|e| on_day(date, b, e, &tasks))
                    });

                    let cell_class = move || {
                        let base = "min-w-0 min-h-[80px] rounded-lg p-1.5 flex flex-col gap-0.5 cursor-pointer";
                        if composing.get() == Some(date) {
                            format!("{base} bg-amber-50 dark:bg-amber-900/20 ring-2 ring-amber-500")
                        } else if is_today {
                            format!("{base} bg-amber-50 dark:bg-amber-900/20 ring-1 ring-amber-400")
                        } else {
                            format!("{base} bg-stone-50 dark:bg-stone-900/30 \
                                hover:bg-stone-100 dark:hover:bg-stone-800/50")
                        }
                    };

                    let day_label_class = if is_today {
                        "text-xs font-bold text-amber-600 dark:text-amber-400"
                    } else {
                        "text-xs font-medium text-stone-500 dark:text-stone-400"
                    };

                    view! {
                        <div
                            class=cell_class
                            data-date=date.to_string()
                            title="Add a task, an event or a capture for this day"
                            // Reachable by keyboard (#281): the day was click-only.
                            // Only keys on the cell itself count, so a chip
                            // inside is left alone.
                            tabindex="0"
                            role="button"
                            aria-label=format!("Add a task, an event or a capture for {}", date.strf("%A, %B %-d"))
                            on:keydown=move |ev: web_sys::KeyboardEvent| {
                                let on_cell = ev.target() == ev.current_target();
                                if on_cell && (ev.key() == "Enter" || ev.key() == " ") {
                                    ev.prevent_default();
                                    open_composer(date);
                                }
                            }
                            on:click=move |ev: web_sys::MouseEvent| {
                                // A chip is a link or a button of its own.
                                if !on_a_control(&ev) {
                                    open_composer(date);
                                }
                            }
                        >
                            <span class=day_label_class>{day.to_string()}</span>

                            {items.into_iter().map(|item| match item {
                                // Text, never HTML: a name and a title are
                                // what someone typed.
                                DayItem::Birthday(b) => {
                                    let words = b.words();
                                    view! {
                                        <a href=format!("/people/{}", b.person_id)
                                            class=format!("{CHIP} bg-rose-100/70 dark:bg-rose-900/20 \
                                                text-stone-700 dark:text-stone-300")
                                            data-testid="calendar-birthday"
                                            title=format!("Birthday: {words}")
                                            aria-label=format!("Birthday: {words}")>
                                            <span class="material-symbols-outlined shrink-0" style="font-size:13px;" aria-hidden="true">"cake"</span>
                                            <span class="truncate">{words.clone()}</span>
                                        </a>
                                    }.into_any()
                                }
                                DayItem::Event(e) => {
                                    let words = event_words(&e.event);
                                    let kind = common::calendar::event_kind(&e.event);
                                    let milestone = common::plan::is_milestone(e.event.label.as_deref());
                                    let icon = if milestone {
                                        crate::components::events::MILESTONE_ICON
                                    } else {
                                        crate::components::events::EVENTS_ICON
                                    };
                                    view! {
                                        <a href=event_opens(&e.event)
                                            class=format!("{CHIP} bg-sky-100/70 dark:bg-sky-900/20 \
                                                text-stone-700 dark:text-stone-300")
                                            data-testid="calendar-event"
                                            data-milestone=milestone.then_some("true")
                                            title=format!("{kind}: {words}")
                                            aria-label=format!("{kind}: {words}")>
                                            <span class="material-symbols-outlined shrink-0" style="font-size:13px;" aria-hidden="true">{icon}</span>
                                            <span class="truncate">{words.clone()}</span>
                                        </a>
                                    }.into_any()
                                }
                                DayItem::Task(mt) => {
                                    let task = mt.task;
                                    let done = status_done(&task.status);
                                    let color = priority_color_hex(&task.priority);
                                    // Names as text (#426): a link has no
                                    // place inside the chip's button.
                                    let title = crate::mention::title_words(&task.title, &mt.mentions);
                                    let node_id = task.node_id;
                                    view! {
                                        <button
                                            class="w-full text-left text-xs rounded px-1.5 py-0.5 \
                                                truncate transition-colors hover:opacity-80 cursor-pointer"
                                            data-testid="calendar-task"
                                            style=move || format!(
                                                "background: {}22; color: {}; {}",
                                                color,
                                                color,
                                                if done {
                                                    "text-decoration: line-through; opacity: 0.5;"
                                                } else {
                                                    ""
                                                }
                                            )
                                            title=title.clone()
                                            on:click=move |_| {
                                                navigate.get_value()(
                                                    &format!("/nodes/{node_id}"),
                                                    Default::default(),
                                                );
                                            }
                                        >{title.clone()}</button>
                                    }.into_any()
                                }
                            }).collect_view()}
                        </div>
                    }
                }).collect_view()}
            </div>
        </div>
    }
}

// ── CalendarView ─────────────────────────────────────────────────────────────

#[component]
pub fn CalendarView() -> impl IntoView {
    let task_refresh = expect_context::<TaskRefresh>().0;

    let today = crate::components::format_helpers::local_today();
    let year_sig = RwSignal::new(today.year());
    let month_sig = RwSignal::new(u32::from(u8::from(today.month())));
    // The day whose composer is open, shared by both month grids.
    let composing: RwSignal<Option<Date>> = RwSignal::new(None);

    // Derived signals for the second month
    let year2 = Memo::new(move |_| {
        let (y, _) = next_month(year_sig.get(), month_sig.get());
        y
    });
    let month2 = Memo::new(move |_| {
        let (_, m) = next_month(year_sig.get(), month_sig.get());
        m
    });

    // Three reads, each from the route that holds its own rule of sight
    // (S11b): the caller's tasks, the events that follow their node, the
    // owner's own People. Merged by day in the page, never by a route.
    let tasks_resource = LocalResource::new(move || {
        let _ = task_refresh.get();
        let year = year_sig.get();
        let month = month_sig.get();
        async move { crate::api::fetch_calendar_tasks(year, month).await }
    });

    let tasks_resource_2 = LocalResource::new(move || {
        let _ = task_refresh.get();
        let y2 = year2.get();
        let m2 = month2.get();
        async move { crate::api::fetch_calendar_tasks(y2, m2).await }
    });

    let window = Memo::new(move |_| two_months(year_sig.get(), month_sig.get()));
    let events_resource = LocalResource::new(move || {
        let _ = task_refresh.get();
        let window = window.get();
        async move {
            match window {
                Some((from, to)) => crate::api::fetch_events(from, to).await.map(Some),
                None => Ok(None),
            }
        }
    });
    let birthdays_resource = LocalResource::new(move || {
        let _ = task_refresh.get();
        let window = window.get();
        async move {
            match window {
                Some((from, to)) => crate::api::fetch_birthdays(from, to).await,
                None => Ok(Vec::new()),
            }
        }
    });

    view! {
        <div class="flex flex-col h-full">
            // Header
            <PageHeader
                icon="calendar_month"
                title="Calendar"
                subtitle="Events, tasks due and birthdays".into_any()
            >
                // Month navigation
                <div class="flex items-center gap-2">
                    <button
                        class="p-1.5 rounded-lg text-stone-400 hover:text-stone-600 dark:hover:text-stone-300 \
                            hover:bg-stone-100 dark:hover:bg-stone-800 transition-colors cursor-pointer"
                        title="Previous month"
                        on:click=move |_| {
                            let (y, m) = prev_month(year_sig.get_untracked(), month_sig.get_untracked());
                            year_sig.set(y);
                            month_sig.set(m);
                        }
                    >
                        <span aria-hidden="true" class="material-symbols-outlined">"chevron_left"</span>
                    </button>
                    <span class="text-sm font-semibold text-stone-700 dark:text-stone-300 min-w-[200px] text-center">
                        {move || two_month_label(year_sig.get(), month_sig.get(), year2.get(), month2.get())}
                    </span>
                    <button
                        class="p-1.5 rounded-lg text-stone-400 hover:text-stone-600 dark:hover:text-stone-300 \
                            hover:bg-stone-100 dark:hover:bg-stone-800 transition-colors cursor-pointer"
                        title="Next month"
                        on:click=move |_| {
                            let (y, m) = next_month(year_sig.get_untracked(), month_sig.get_untracked());
                            year_sig.set(y);
                            month_sig.set(m);
                        }
                    >
                        <span aria-hidden="true" class="material-symbols-outlined">"chevron_right"</span>
                    </button>
                    <button
                    aria-label="Jump to today"
                        class=crate::components::icon_button::icon_button_class(
                        crate::components::icon_button::IconButtonVariant::Neutral,
                    )
                        title="Jump to today"
                        on:click=move |_| {
                            year_sig.set(today.year());
                            month_sig.set(u32::from(u8::from(today.month())));
                        }
                    >
                        <span class="material-symbols-outlined" style="font-size: 18px;" aria-hidden="true">"today"</span>                    </button>
                </div>
            </PageHeader>

            // Two-month calendar grid
            <div class="flex-1 overflow-auto p-4">
                <Transition fallback=move || view! {
                    <div class="flex items-center justify-center h-32 text-stone-400 text-sm">
                        "Loading\u{2026}"
                    </div>
                }>
                {move || {
                    let tasks_1: Vec<MyDayTask> = tasks_resource.get()
                        .and_then(|r| r.ok())
                        .unwrap_or_default();
                    let tasks_2: Vec<MyDayTask> = tasks_resource_2.get()
                        .and_then(|r| r.ok())
                        .unwrap_or_default();
                    let y1 = year_sig.get();
                    let m1 = month_sig.get();
                    let y2 = year2.get();
                    let m2 = month2.get();
                    // A read that failed is not a month with nothing in it
                    // (#281, 1.7): each kind says so on its own, and the
                    // other two stay on screen.
                    let tasks_failed = matches!(tasks_resource.get(), Some(Err(_)))
                        || matches!(tasks_resource_2.get(), Some(Err(_)));
                    let events_read = events_resource.get();
                    let events_failed = matches!(events_read, Some(Err(_)));
                    let listed = events_read.and_then(Result::ok).flatten();
                    let more = listed.as_ref().is_some_and(|l| l.more);
                    let events = StoredValue::new(listed.map(|l| l.events).unwrap_or_default());
                    let birthdays_read = birthdays_resource.get();
                    let birthdays_failed = matches!(birthdays_read, Some(Err(_)));
                    let birthdays =
                        StoredValue::new(birthdays_read.and_then(Result::ok).unwrap_or_default());
                    let retry = Callback::new(move |()| task_refresh.update(|n| *n += 1));

                    view! {
                        {tasks_failed.then(|| view! {
                            <crate::components::load_error::LoadError
                                what="this calendar\u{2019}s tasks" on_retry=retry />
                        })}
                        {events_failed.then(|| view! {
                            <crate::components::load_error::LoadError
                                what="this calendar\u{2019}s events" on_retry=retry />
                        })}
                        {birthdays_failed.then(|| view! {
                            <crate::components::load_error::LoadError
                                what="the birthdays" on_retry=retry />
                        })}
                        {more.then(|| view! {
                            <p class="mb-2 text-xs text-stone-500 dark:text-stone-400" role="status"
                                data-testid="calendar-more-events">
                                "These two months hold more events than are shown here. \
                                 The Events page lists them."
                            </p>
                        })}
                        <div class="grid grid-cols-1 gap-8">
                            <MonthGrid year=y1 month=m1 tasks=tasks_1 events=events
                                birthdays=birthdays today=today
                                composing=composing refresh=task_refresh />
                            <MonthGrid year=y2 month=m2 tasks=tasks_2 events=events
                                birthdays=birthdays today=today
                                composing=composing refresh=task_refresh />
                        </div>
                    }
                }}
                </Transition>
            </div>
        </div>
    }
}
