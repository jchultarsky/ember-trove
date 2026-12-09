//! Events (S11a, #379; ONTOLOGY §10, §11): something that happens, known
//! about and not completable.
//!
//! - `EventsView`: the Events page, a person's own calendar as a list.
//! - `NodeEventsSection`: what is still to come on a Project or an Area.
//!   Its past events are in the node's History, drawn with the same row.
//! - `EventForm` and `EventRow`: the one form and the one row, shared by
//!   all three.
//!
//! Rules kept here:
//! - **Nothing about rights is decided in the browser.** A row's controls
//!   follow its `may_edit`, and "add" a list's `may_add`: the API's own
//!   answers.
//! - **A day and a time are as written.** No zone is applied to show
//!   them. Whether an event has occurred is the reader's own today
//!   against its day (`common::event::occurred`).
//! - **A write applies at once** and is no part of any draft. The form
//!   sends what `common::event::normalize` lets through, so a refusal is
//!   the API's own sentence without the round trip.
//! - An event's title, label and text are text. Never `inner_html`.
//! - **The People on a row are the reader's own** (`EventPeople`): the
//!   API answers each account its own and nobody else's, so the row
//!   shows what it was given and says they are private. Naming a person
//!   needs only sight of the event, not `may_edit`.

use common::when::{Date, TimeOfDay, Timestamp};
use std::sync::atomic::{AtomicUsize, Ordering};

use common::event::{
    EventInput, EventList, EventPerson, ListedEvent, MAX_BODY, MAX_LABEL, MAX_PEOPLE_PER_EVENT,
    MAX_TITLE, by_day, normalize, occurred, page_window, parse_time_field, time_field, when_words,
};
use common::history::OccurredEvent;
use common::id::{EventId, NodeId, PersonId};
use common::node::NodeType;
use common::plan::{MILESTONE, form_label, is_milestone};
use leptos::prelude::*;

use crate::components::data_health_view::InlineConfirm;
use crate::components::empty_state::EmptyState;
use crate::components::format_helpers::local_today;
use crate::components::icon_button::{IconButton, IconButtonVariant};
use crate::components::load_error::LoadError;
use crate::components::node_picker::NodePicker;
use crate::components::node_section::{NodeSection, SectionShell};
use crate::components::page_header::PageHeader;
use crate::components::people_view::{INPUT_CLASS, LABEL_CLASS};
use crate::components::toast::{ToastLevel, push_toast};

/// The sidebar's and the page's icon. Already in the font subset: a
/// task's due date uses it.
pub const EVENTS_ICON: &str = "event";

/// A milestone's mark (S12), wherever an event is shown. Already in the
/// font subset: a status change in History uses it.
pub const MILESTONE_ICON: &str = "flag";

/// A form's commit button: icon and word.
const COMMIT_CLASS: &str = "inline-flex items-center gap-1 px-3 py-1.5 text-sm rounded-lg \
     bg-amber-600 text-white hover:bg-amber-700 cursor-pointer aria-disabled:opacity-60";
const QUIET_CLASS: &str = "px-3 py-1.5 text-sm rounded-lg text-stone-600 dark:text-stone-400 \
     hover:bg-stone-100 dark:hover:bg-stone-800 cursor-pointer";
const LIST_CLASS: &str = "divide-y divide-stone-100 dark:divide-stone-800 rounded-lg border \
     border-stone-200 dark:border-stone-800";
const GROUP_HEADING: &str =
    "text-xs font-semibold uppercase tracking-wide text-stone-500 dark:text-stone-400 mb-2";

/// The kinds of node an event may be about (`common::event::kind_holds_events`).
const EVENT_NODES: &[NodeType] = &[NodeType::Project, NodeType::Area];

/// Numbers each form on the page, so its labels find their own fields.
static NEXT_FORM: AtomicUsize = AtomicUsize::new(0);

/// A rule's words ("the title is required") as a sentence.
fn sentence(rule: &str) -> String {
    let mut chars = rule.chars();
    match chars.next() {
        Some(first) => format!("{}{}.", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

/// What the form holds, as the API takes it, or the sentence that says
/// why not. The API's own rules (`normalize`), without the round trip.
fn typed_event(
    title: &str,
    day: &str,
    time: &str,
    label: &str,
    body: &str,
    node: Option<NodeId>,
) -> Result<EventInput, String> {
    let on_day = common::when::parse_date(day.trim()).ok_or_else(|| "Choose a day.".to_string())?;
    let at_time = parse_time_field(time).map_err(|e| sentence(&e.to_string()))?;
    normalize(EventInput {
        title: title.to_string(),
        on_day,
        at_time,
        label: Some(label.to_string()),
        body: Some(body.to_string()),
        node_id: node,
    })
    .map_err(|e| sentence(&e.to_string()))
}

/// Where an event falls in its reader's own time: its day and time as
/// the reader's clock has them (the start of the day when it has no
/// time). Only History needs it, to put an event among notes.
fn place_in_time(on_day: Date, at_time: Option<TimeOfDay>) -> Timestamp {
    let t = at_time.unwrap_or(TimeOfDay::MIDNIGHT);
    let local = js_sys::Date::new_with_year_month_day_hr_min_sec(
        on_day.year().unsigned_abs(),
        i32::from(u8::from(on_day.month())) - 1,
        i32::from(on_day.day()),
        i32::from(t.hour()),
        i32::from(t.minute()),
        0,
    );
    Timestamp::from_unix_millis(local.get_time() as i64)
        .unwrap_or_else(|| Timestamp::from_utc(on_day, t.inner()))
}

/// One node's events, read once for its page and shared by the Events
/// section and History.
#[derive(Clone, Copy)]
pub struct NodeEvents {
    /// `None`: not read yet. `Err`: the read failed.
    pub(crate) list: RwSignal<Option<Result<EventList, ()>>>,
    version: RwSignal<u32>,
}

impl NodeEvents {
    /// Reads the node's events now and after each [`Self::reread`].
    pub fn new(node: NodeId) -> Self {
        let list = RwSignal::new(None);
        let version = RwSignal::new(0u32);
        // Only the latest answer is kept: one sent before a change must
        // not land over the one sent after.
        let asked = StoredValue::new(0u32);
        Effect::new(move |_| {
            version.track();
            asked.update_value(|n| *n += 1);
            let this = asked.get_value();
            wasm_bindgen_futures::spawn_local(async move {
                let read = crate::api::fetch_node_events(node).await.map_err(|_| ());
                // The page may be gone by now.
                if asked.try_get_value() == Some(this) {
                    list.try_set(Some(read));
                }
            });
        });
        Self { list, version }
    }

    pub fn reread(&self) {
        self.version.try_update(|v| *v += 1);
    }

    /// The events whose day has passed for this reader, each at its
    /// place in their time. Empty until the read lands, and when it
    /// failed (History says so by [`Self::failed`]).
    pub fn occurred(&self) -> Vec<OccurredEvent> {
        let today = local_today();
        self.list
            .get()
            .and_then(Result::ok)
            .map(|read| {
                read.events
                    .into_iter()
                    .filter(|e| occurred(e.event.on_day, today))
                    .map(|event| OccurredEvent {
                        at: place_in_time(event.event.on_day, event.event.at_time),
                        event,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn failed(&self) -> bool {
        matches!(self.list.get(), Some(Err(())))
    }

    /// Whether the read has answered, well or not.
    pub fn answered(&self) -> bool {
        self.list.with(Option::is_some)
    }
}

/// The form that adds an event or changes one.
#[component]
pub fn EventForm(
    /// The event being changed; `None` adds one.
    #[prop(optional)]
    editing: Option<ListedEvent>,
    /// On a node's page: the node a new event goes on. The form then
    /// offers no other, and a changed event stays where it is.
    #[prop(optional_no_strip)]
    fixed_node: Option<NodeId>,
    /// One write at a time in the list this form belongs to.
    busy: RwSignal<bool>,
    on_done: Callback<()>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    let n = NEXT_FORM.fetch_add(1, Ordering::Relaxed);
    let id = move |field: &str| format!("event-{field}-{n}");
    let (was, based_on) = match &editing {
        Some(listed) => (Some(listed.event.clone()), Some(listed.event.updated_at)),
        None => (None, None),
    };
    let event_id = was.as_ref().map(|e| e.id);
    let title = RwSignal::new(was.as_ref().map(|e| e.title.clone()).unwrap_or_default());
    let day = RwSignal::new(
        was.as_ref()
            .map_or_else(local_today, |e| e.on_day)
            .to_string(),
    );
    let time = RwSignal::new(time_field(was.as_ref().and_then(|e| e.at_time)));
    // A milestone is the label `milestone` (S12): the switch stands for
    // the word, and the Kind box then holds nothing of its own.
    let milestone = RwSignal::new(
        was.as_ref()
            .is_some_and(|e| is_milestone(e.label.as_deref())),
    );
    let label = RwSignal::new(
        was.as_ref()
            .and_then(|e| e.label.clone())
            .filter(|l| !is_milestone(Some(l)))
            .unwrap_or_default(),
    );
    let body = RwSignal::new(
        was.as_ref()
            .and_then(|e| e.body.clone())
            .unwrap_or_default(),
    );
    // The node as the picker holds it: the event's own, with its title.
    let node: RwSignal<Option<(NodeId, String)>> = RwSignal::new(match &editing {
        Some(listed) => listed.event.node_id.map(|node| {
            (
                node,
                listed.node_title.clone().unwrap_or_else(|| "A node".into()),
            )
        }),
        None => None,
    });
    // On a node's page a changed event keeps its node, and a new one
    // takes the page's.
    let stays_on = was.as_ref().map(|e| e.node_id);
    let refused = RwSignal::new(None::<String>);

    let submit = move || {
        if busy.get_untracked() {
            return;
        }
        let node_id = if fixed_node.is_some() {
            stays_on.unwrap_or(fixed_node)
        } else {
            node.get_untracked().map(|(id, _)| id)
        };
        let input = match typed_event(
            &title.get_untracked(),
            &day.get_untracked(),
            &time.get_untracked(),
            &form_label(milestone.get_untracked(), &label.get_untracked()),
            &body.get_untracked(),
            node_id,
        ) {
            Ok(input) => input,
            Err(said) => {
                refused.set(Some(said));
                return;
            }
        };
        busy.set(true);
        refused.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            let answer = match (event_id, based_on) {
                (Some(id), Some(version)) => crate::api::update_event(id, &input, version).await,
                _ => crate::api::create_event(&input).await,
            };
            busy.try_set(false);
            match answer {
                Ok(_) => {
                    on_done.try_run(());
                }
                Err(e) => {
                    refused.try_set(Some(format!("Not saved: {e}")));
                }
            }
        });
    };

    let adding = editing.is_none();
    let (title_id, day_id, time_id, label_id, body_id) =
        (id("title"), id("day"), id("time"), id("label"), id("text"));
    let milestone_id = id("milestone");
    let title_ref: NodeRef<leptos::html::Input> = NodeRef::new();
    // Tracked in an effect, not a frame callback (`.claude/rules/leptos.md`).
    Effect::new(move |_| {
        if let Some(el) = title_ref.get() {
            let _ = el.focus();
        }
    });

    view! {
        <div class="p-3 rounded-lg border border-stone-200 dark:border-stone-800 space-y-3"
            data-testid="event-form"
            on:keydown=move |ev| {
                if ev.key() == "Escape" {
                    // The form's own: it must not reach the page.
                    ev.stop_propagation();
                    on_cancel.run(());
                } else if ev.key() == "Enter" && (ev.ctrl_key() || ev.meta_key()) {
                    ev.prevent_default();
                    submit();
                }
            }>
            <div>
                <label class=LABEL_CLASS for=title_id.clone()>"Title"</label>
                <input id=title_id type="text" class=INPUT_CLASS node_ref=title_ref
                    maxlength=MAX_TITLE.to_string() autocomplete="off"
                    prop:value=move || title.get()
                    on:input=move |ev| title.set(event_target_value(&ev)) />
            </div>
            <div class="grid gap-3 sm:grid-cols-3">
                <div>
                    <label class=LABEL_CLASS for=day_id.clone()>"Day"</label>
                    <input id=day_id type="date" class=INPUT_CLASS data-testid="event-day"
                        prop:value=move || day.get()
                        on:input=move |ev| day.set(event_target_value(&ev)) />
                </div>
                <div>
                    <label class=LABEL_CLASS for=time_id.clone()>"Time (optional)"</label>
                    <input id=time_id type="time" class=INPUT_CLASS data-testid="event-time"
                        prop:value=move || time.get()
                        on:input=move |ev| time.set(event_target_value(&ev)) />
                </div>
                <div>
                    <label class=LABEL_CLASS for=label_id.clone()>"Kind (optional)"</label>
                    // An event has one label: a milestone carries no other.
                    <input id=label_id type="text"
                        class=format!("{INPUT_CLASS} disabled:opacity-60")
                        maxlength=MAX_LABEL.to_string() autocomplete="off"
                        placeholder=move || if milestone.get() { MILESTONE } else { "appointment, deadline\u{2026}" }
                        disabled=move || milestone.get()
                        prop:value=move || if milestone.get() { String::new() } else { label.get() }
                        on:input=move |ev| label.set(event_target_value(&ev)) />
                </div>
            </div>
            <div class="flex items-center gap-2">
                <input id=milestone_id.clone() type="checkbox" data-testid="event-milestone"
                    class="h-4 w-4 accent-amber-600 cursor-pointer"
                    prop:checked=move || milestone.get()
                    on:change=move |ev| milestone.set(event_target_checked(&ev)) />
                <label for=milestone_id class="text-sm text-stone-700 dark:text-stone-300 cursor-pointer">
                    "Milestone"
                </label>
                <span class="text-xs text-stone-500 dark:text-stone-400">
                    "A point the plan is measured against."
                </span>
            </div>
            <div>
                <label class=LABEL_CLASS for=body_id.clone()>"Notes (optional)"</label>
                <textarea id=body_id class=format!("{INPUT_CLASS} min-h-[4rem]")
                    maxlength=MAX_BODY.to_string()
                    prop:value=move || body.get()
                    on:input=move |ev| body.set(event_target_value(&ev))></textarea>
            </div>
            {fixed_node.is_none().then(|| view! {
                <div>
                    <span class=LABEL_CLASS>"About (optional)"</span>
                    <NodePicker selected=node only_types=EVENT_NODES
                        placeholder="A Project or an Area\u{2026}" />
                    <p class="mt-1 text-xs text-stone-500 dark:text-stone-400">
                        "On a Project or an Area, everyone who can see it sees this event. \
                         On none, only you do."
                    </p>
                </div>
            })}
            {move || refused.get().map(|said| view! {
                <p class="text-sm text-red-600 dark:text-red-400" role="alert">{said}</p>
            })}
            <div class="flex justify-end gap-2">
                <button type="button" class=QUIET_CLASS on:click=move |_| on_cancel.run(())>"Cancel"</button>
                <button type="button" class=COMMIT_CLASS
                    aria-disabled=move || busy.get().to_string()
                    on:click=move |_| submit()>
                    <span class="material-symbols-outlined" style="font-size:16px;" aria-hidden="true">
                        {if adding { "add" } else { "check" }}
                    </span>
                    {if adding { "Add event" } else { "Save" }}
                </button>
            </div>
        </div>
    }
}

/// One event: when, what, and the controls its reader may use.
#[component]
pub fn EventRow(
    event: ListedEvent,
    /// Name the node it is about (the Events page; not on that node's
    /// own page).
    show_node: bool,
    /// Set on a node's page: see `EventForm`.
    #[prop(optional_no_strip)]
    fixed_node: Option<NodeId>,
    busy: RwSignal<bool>,
    /// After it was changed or deleted: the list reads again.
    on_changed: Callback<()>,
) -> impl IntoView {
    let id = event.event.id;
    let may_edit = event.may_edit;
    let editing = RwSignal::new(false);
    let confirming = RwSignal::new(false);
    let when = when_words(event.event.on_day, event.event.at_time);
    let title = event.event.title.clone();
    let label = event.event.label.clone();
    let milestone = is_milestone(label.as_deref());
    let body = event.event.body.clone();
    let node = event.event.node_id.filter(|_| show_node).map(|node| {
        (
            node,
            event.node_title.clone().unwrap_or_else(|| "A node".into()),
        )
    });
    let private = show_node && event.event.node_id.is_none();
    // The reader's own people on it, as the API answered them; then as
    // each change here answers.
    let people = RwSignal::new(event.people.clone());
    let (edit_label, delete_label) = (format!("Edit {title}"), format!("Delete {title}"));
    let question = format!("Delete \u{201c}{title}\u{201d}? It can\u{2019}t be brought back.");
    // A call on a Project that has taken place is offered its debrief
    // (#457).
    let debrief = crate::components::debrief::offered_now(&event)
        .then(|| event.event.node_id.map(|n| (n, event.clone())))
        .flatten();
    let stored = StoredValue::new(event);

    // Made here, not where the form is rendered: a callback made inside
    // the closure that shows the form is disposed with it (ERRORS.md,
    // 2026-11-29).
    let saved = Callback::new(move |()| {
        editing.try_set(false);
        on_changed.try_run(());
    });
    let stop_editing = Callback::new(move |()| {
        editing.try_set(false);
    });
    let remove = Callback::new(move |()| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let answer = crate::api::delete_event(id).await;
            busy.try_set(false);
            match answer {
                Ok(()) => {
                    on_changed.try_run(());
                }
                Err(e) => {
                    confirming.try_set(false);
                    push_toast(ToastLevel::Error, format!("Couldn\u{2019}t delete: {e}"));
                }
            }
        });
    });

    view! {
        <div class="px-4 py-2 space-y-2" data-testid="event-row" data-event-id=id.to_string()
            data-milestone=milestone.then_some("true")>
            {move || (!editing.get()).then(|| {
                let (edit_label, delete_label) = (edit_label.clone(), delete_label.clone());
                view! {
                    <div class="flex flex-wrap items-start justify-between gap-2">
                        <div class="min-w-[10rem] flex-1">
                            <span class="block text-xs text-stone-500 dark:text-stone-400"
                                data-testid="event-when">{when.clone()}</span>
                            <span class="block text-sm font-medium text-stone-800 dark:text-stone-200 break-words"
                                data-testid="event-title">{title.clone()}</span>
                            <span class="flex flex-wrap items-center gap-x-2 gap-y-1 mt-0.5">
                                {label.clone().map(|l| view! {
                                    <span class="inline-flex items-center gap-0.5 text-[11px] px-1.5 py-0.5 \
                                                 rounded-full bg-stone-100 \
                                                 dark:bg-stone-800 text-stone-600 dark:text-stone-300"
                                        data-testid="event-label">
                                        // Told apart by the mark, not by a colour.
                                        {milestone.then(|| view! {
                                            <span class="material-symbols-outlined" style="font-size:12px;"
                                                aria-hidden="true">{MILESTONE_ICON}</span>
                                        })}
                                        {l}
                                    </span>
                                })}
                                {node.clone().map(|(node, name)| view! {
                                    <a href=format!("/nodes/{node}")
                                        class="text-xs text-amber-700 dark:text-amber-400 hover:underline break-words"
                                        data-testid="event-node">{name}</a>
                                })}
                                {private.then(|| view! {
                                    <span class="text-xs text-stone-400" data-testid="event-private">
                                        "Only you see this"
                                    </span>
                                })}
                            </span>
                            {body.clone().map(|text| view! {
                                <p class="mt-1 text-sm text-stone-600 dark:text-stone-300 whitespace-pre-wrap break-words"
                                    data-testid="event-text">{text}</p>
                            })}
                            <EventPeople event=id title=title.clone() people=people busy=busy />
                        </div>
                        {(may_edit && !confirming.get()).then(|| view! {
                            <div class="flex items-center gap-1">
                                {debrief.clone().map(|(node, e)| view! {
                                    <crate::components::debrief::DebriefButton node_id=node event=Some(e)
                                        label="Debrief" />
                                })}
                                <IconButton icon="edit" label=edit_label
                                    on_click=Callback::new(move |()| editing.set(true)) />
                                <IconButton icon="delete" label=delete_label
                                    variant=IconButtonVariant::Danger
                                    on_click=Callback::new(move |()| confirming.set(true)) />
                            </div>
                        })}
                    </div>
                }
            })}
            {move || confirming.get().then(|| view! {
                <InlineConfirm question=question.clone() commit="Delete"
                    on_confirm=remove
                    on_cancel=Callback::new(move |()| confirming.set(false)) />
            })}
            {move || editing.get().then(|| view! {
                <EventForm editing=stored.get_value() fixed_node=fixed_node busy=busy
                    on_done=saved on_cancel=stop_editing />
            })}
        </div>
    }
}

/// The reader's own People on an event: who is named, a way to name
/// another, and a way to take one off. Each change applies at once.
///
/// SECURITY: nothing here is anyone else's. The API answers an account
/// only the people it named itself, and the chooser lists the reader's
/// own registry. The line says so, because on a shared node the rest of
/// the row is not private.
#[component]
fn EventPeople(
    event: EventId,
    /// The event's title, for the controls' names.
    title: String,
    people: RwSignal<Vec<EventPerson>>,
    busy: RwSignal<bool>,
) -> impl IntoView {
    let choosing = RwSignal::new(false);
    // The reader's registry, read when the chooser first opens. `Err`:
    // the read failed, and the chooser says so.
    let registry = RwSignal::new(None::<Result<Vec<(PersonId, String)>, ()>>);
    let open_chooser = move || {
        choosing.set(true);
        if registry.with_untracked(|r| matches!(r, Some(Ok(_)))) {
            return;
        }
        registry.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            let read = crate::api::fetch_people(None)
                .await
                .map(|all| {
                    all.into_iter()
                        .map(|p| (p.id, p.display_name))
                        .collect::<Vec<_>>()
                })
                .map_err(|_| ());
            registry.try_set(Some(read));
        });
    };
    let name = move |person: PersonId| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let answer = crate::api::name_person_on_event(event, person).await;
            busy.try_set(false);
            match answer {
                Ok(now) => {
                    people.try_set(now);
                    choosing.try_set(false);
                }
                Err(e) => push_toast(ToastLevel::Error, format!("Couldn\u{2019}t add them: {e}")),
            }
        });
    };
    let take_off = move |person: PersonId| {
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let answer = crate::api::take_person_off_event(event, person).await;
            busy.try_set(false);
            match answer {
                Ok(now) => {
                    people.try_set(now);
                }
                Err(e) => push_toast(
                    ToastLevel::Error,
                    format!("Couldn\u{2019}t remove them: {e}"),
                ),
            }
        });
    };
    let full = move || people.with(|p| p.len() >= MAX_PEOPLE_PER_EVENT);
    let add_label = format!("Add a person to {title}");
    let select_id = format!("event-person-{event}");
    let title = StoredValue::new(title);

    view! {
        <div class="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1" data-testid="event-people">
            <For
                each=move || people.get()
                key=|p| (p.person_id, p.display_name.clone())
                children=move |p| {
                    let id = p.person_id;
                    let remove_label = title.with_value(|t| {
                        format!("Take {} off {t}", p.display_name)
                    });
                    view! {
                        <span class="inline-flex items-center gap-0.5 text-xs rounded-full pl-2 pr-0.5 \
                                     bg-stone-100 dark:bg-stone-800" data-testid="event-person">
                            <a href=format!("/people/{id}")
                                class="text-stone-700 dark:text-stone-200 hover:underline break-words">
                                {p.display_name.clone()}
                            </a>
                            <IconButton icon="close" label=remove_label
                                on_click=Callback::new(move |()| take_off(id)) />
                        </span>
                    }
                }
            />
            {move || (!choosing.get() && !full()).then(|| view! {
                <IconButton icon="person_add" label=add_label.clone()
                    on_click=Callback::new(move |()| open_chooser()) />
            })}
            {move || (!people.with(Vec::is_empty)).then(|| view! {
                <span class="text-[11px] text-stone-400" data-testid="event-people-private">
                    "People: only you see these"
                </span>
            })}
            {move || choosing.get().then(|| {
                let select_id = select_id.clone();
                match registry.get() {
                    None => view! { <span class="text-xs text-stone-400">"Loading\u{2026}"</span> }.into_any(),
                    Some(Err(())) => view! {
                        <span class="text-xs text-red-600 dark:text-red-400" role="alert">
                            "Couldn\u{2019}t load your People. "
                            <button type="button" class="underline cursor-pointer"
                                on:click=move |_| open_chooser()>"Try again"</button>
                        </span>
                    }.into_any(),
                    Some(Ok(all)) => {
                        let named: Vec<PersonId> =
                            people.with(|p| p.iter().map(|p| p.person_id).collect());
                        let open: Vec<(PersonId, String)> =
                            all.into_iter().filter(|(id, _)| !named.contains(id)).collect();
                        if open.is_empty() {
                            view! {
                                <span class="text-xs text-stone-500" data-testid="no-people-to-add">
                                    "Nobody else in your People to add. "
                                    <button type="button" class="underline cursor-pointer"
                                        on:click=move |_| choosing.set(false)>"Close"</button>
                                </span>
                            }.into_any()
                        } else {
                            view! {
                                <span class="inline-flex items-center gap-1"
                                    on:keydown=move |ev| {
                                        if ev.key() == "Escape" {
                                            // The chooser's own: not the page's.
                                            ev.stop_propagation();
                                            choosing.set(false);
                                        }
                                    }>
                                    <label class="sr-only" for=select_id.clone()>"Person"</label>
                                    <select id=select_id class="text-xs rounded-lg px-2 py-1 bg-stone-100 \
                                                 dark:bg-stone-800 text-stone-800 dark:text-stone-200"
                                        data-testid="event-person-choice"
                                        on:change=move |ev| {
                                            if let Ok(id) = event_target_value(&ev).parse::<uuid::Uuid>() {
                                                name(PersonId(id));
                                            }
                                        }>
                                        <option value="">"Choose a person\u{2026}"</option>
                                        {open.into_iter().map(|(id, name)| view! {
                                            <option value=id.to_string()>{name}</option>
                                        }).collect_view()}
                                    </select>
                                    <IconButton icon="close" label="Close"
                                        on_click=Callback::new(move |()| choosing.set(false)) />
                                </span>
                            }.into_any()
                        }
                    }
                }
            })}
        </div>
    }
}

/// A list of rows, keyed so that a read which brings the same events
/// again redraws none of them (an open form stays).
#[component]
pub fn EventRows(
    #[prop(into)] events: Signal<Vec<ListedEvent>>,
    show_node: bool,
    #[prop(optional_no_strip)] fixed_node: Option<NodeId>,
    busy: RwSignal<bool>,
    on_changed: Callback<()>,
) -> impl IntoView {
    view! {
        <div class=LIST_CLASS>
            <For
                each=move || events.get()
                key=|e| (e.event.id, e.event.updated_at, e.may_edit, e.node_title.clone())
                children=move |event| view! {
                    <EventRow event=event show_node=show_node fixed_node=fixed_node
                        busy=busy on_changed=on_changed />
                }
            />
        </div>
    }
}

/// The Events page: the reader's own calendar as a list. Their events on
/// no node, and the events on every Project and Area they can see.
#[component]
pub fn EventsView() -> impl IntoView {
    let list = RwSignal::new(None::<Result<EventList, ()>>);
    let version = RwSignal::new(0u32);
    let asked = StoredValue::new(0u32);
    Effect::new(move |_| {
        version.track();
        asked.update_value(|n| *n += 1);
        let this = asked.get_value();
        let (from, to) = page_window(local_today());
        wasm_bindgen_futures::spawn_local(async move {
            let read = crate::api::fetch_events(from, to).await.map_err(|_| ());
            if asked.try_get_value() == Some(this) {
                list.try_set(Some(read));
            }
        });
    });
    let adding = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let reread = Callback::new(move |()| {
        version.try_update(|v| *v += 1);
    });
    let added = Callback::new(move |()| {
        adding.try_set(false);
        reread.run(());
    });
    let cancel_adding = Callback::new(move |()| {
        adding.try_set(false);
    });
    // Whether the list is loading, failed or here: memoised, so a read
    // that brings events again does not redraw the frame, only the rows
    // that changed.
    let phase = Memo::new(move |_| list.with(|l| l.as_ref().map(Result::is_ok)));
    let split = Memo::new(move |_| {
        list.get()
            .and_then(Result::ok)
            .map(|read| by_day(read.events, local_today()))
            .unwrap_or_default()
    });
    let upcoming = Signal::derive(move || split.get().upcoming);
    let earlier = Signal::derive(move || split.get().earlier);
    let more = move || list.with(|l| matches!(l, Some(Ok(read)) if read.more));

    view! {
        <div class="flex flex-col h-full overflow-hidden" data-testid="events-page">
            <PageHeader icon=EVENTS_ICON title="Events">
                <IconButton icon="add" label="Add an event"
                    on_click=Callback::new(move |()| adding.set(true)) />
            </PageHeader>
            <div class="flex-1 overflow-y-auto px-4 md:px-6 py-4 space-y-6">
                {move || adding.get().then(|| view! {
                    <EventForm busy=busy on_done=added on_cancel=cancel_adding />
                })}
                {move || match phase.get() {
                    None => view! { <p class="text-sm text-stone-400">"Loading\u{2026}"</p> }.into_any(),
                    // Not "no events" (#281, 1.7).
                    Some(false) => view! {
                        <LoadError what="your events"
                            on_retry=Callback::new(move |()| version.update(|n| *n += 1)) />
                    }.into_any(),
                    Some(true) => view! {
                        {move || (upcoming.get().is_empty() && earlier.get().is_empty()).then(|| view! {
                            <div data-testid="no-events">
                                <EmptyState icon=EVENTS_ICON message="No events yet"
                                    hint="An event is something that happens: an appointment, a deadline, a milestone." />
                            </div>
                        })}
                        {move || (!upcoming.get().is_empty()).then(|| view! {
                            <section aria-labelledby="events-upcoming-heading" data-testid="events-upcoming">
                                <h2 id="events-upcoming-heading" class=GROUP_HEADING>"Upcoming"</h2>
                                <EventRows events=upcoming show_node=true busy=busy on_changed=reread />
                            </section>
                        })}
                        {move || (!earlier.get().is_empty()).then(|| view! {
                            <section aria-labelledby="events-earlier-heading" data-testid="events-earlier">
                                <h2 id="events-earlier-heading" class=GROUP_HEADING>"Earlier"</h2>
                                <EventRows events=earlier show_node=true busy=busy on_changed=reread />
                            </section>
                        })}
                        {move || more().then(|| view! {
                            <p class="text-xs text-stone-500 dark:text-stone-400" data-testid="events-more">
                                "There are more events in this period than are shown here."
                            </p>
                        })}
                        <p class="text-xs text-stone-400 dark:text-stone-500">
                            "Shown: the past year and the year ahead."
                        </p>
                    }.into_any(),
                }}
            </div>
        </div>
    }
}

/// A person's page (2026-12-05): the events their owner named them on and
/// can still see, in calendar order. The rows are the shared `EventRow`,
/// so an event is changed or deleted here as anywhere. Who is named is
/// the reader's own (`EventPeople`), so this list is theirs alone.
#[component]
pub fn PersonEvents(id: PersonId) -> impl IntoView {
    // `None`: not read yet. `Err`: the read failed.
    let list = RwSignal::new(None::<Result<EventList, ()>>);
    let version = RwSignal::new(0u32);
    let asked = StoredValue::new(0u32);
    Effect::new(move |_| {
        version.track();
        asked.update_value(|n| *n += 1);
        let this = asked.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            let read = crate::api::fetch_person_events(id).await.map_err(|_| ());
            // The page may be gone by now; only the latest read lands.
            if asked.try_get_value() == Some(this) {
                list.try_set(Some(read));
            }
        });
    });
    let busy = RwSignal::new(false);
    let reread = Callback::new(move |()| {
        version.try_update(|v| *v += 1);
    });
    // Memoised, as on the Events page: a read that brings the same events
    // redraws no row, so an open form stays.
    let phase = Memo::new(move |_| list.with(|l| l.as_ref().map(Result::is_ok)));
    let events = Signal::derive(move || {
        list.with(|l| match l {
            Some(Ok(read)) => read.events.clone(),
            _ => Vec::new(),
        })
    });
    let more = move || list.with(|l| matches!(l, Some(Ok(read)) if read.more));

    view! {
        <section aria-labelledby="person-events-heading" data-testid="person-events">
            <h2 id="person-events-heading"
                class="text-sm font-semibold text-stone-700 dark:text-stone-300 mb-2">"Events"</h2>
            {move || match phase.get() {
                None => view! { <p class="text-sm text-stone-400">"Loading\u{2026}"</p> }.into_any(),
                // Not "not on any event" (#281, 1.7).
                Some(false) => view! {
                    <LoadError what="the events they are on" on_retry=reread />
                }.into_any(),
                Some(true) => view! {
                    {move || events.with(Vec::is_empty).then(|| view! {
                        <p class="text-sm text-stone-400" data-testid="no-person-events">
                            "Not on any event yet. Add them to one from the event's row."
                        </p>
                    })}
                    {move || (!events.with(Vec::is_empty)).then(|| view! {
                        <EventRows events=events show_node=true busy=busy on_changed=reread />
                    })}
                    {move || more().then(|| view! {
                        <p class="mt-2 text-xs text-stone-500 dark:text-stone-400" data-testid="person-events-more">
                            "Only the latest events are shown."
                        </p>
                    })}
                }.into_any(),
            }}
        </section>
    }
}

/// The Events section of a Project's or an Area's page: what is still to
/// come. What has occurred is in History, below.
#[component]
pub fn NodeEventsSection(node_id: NodeId, events: NodeEvents) -> impl IntoView {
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
    let phase = Memo::new(move |_| events.list.with(|l| l.as_ref().map(Result::is_ok)));
    let split = Memo::new(move |_| {
        events
            .list
            .get()
            .and_then(Result::ok)
            .map(|read| by_day(read.events, local_today()))
            .unwrap_or_default()
    });
    let upcoming = Signal::derive(move || split.get().upcoming);
    let earlier_count = Signal::derive(move || split.get().earlier.len());
    let may_add = Signal::derive(move || {
        events
            .list
            .with(|l| matches!(l, Some(Ok(read)) if read.may_add))
    });
    let count = Signal::derive(move || phase.get().map(|_| upcoming.get().len()));
    let add_button: ChildrenFn = std::sync::Arc::new(move || {
        view! {
            {move || may_add.get().then(|| view! {
                <IconButton icon="add" label="Add an event"
                    on_click=Callback::new(move |()| {
                        open.set(true);
                        adding.set(true);
                    }) />
            })}
        }
        .into_any()
    });

    view! {
        <SectionShell section=NodeSection::Events open=open count=count actions=add_button>
            {move || (adding.get() && may_add.get()).then(|| view! {
                <div class="mb-3">
                    <EventForm fixed_node=Some(node_id) busy=busy on_done=added on_cancel=cancel_adding />
                </div>
            })}
            {move || match phase.get() {
                None => view! { <p class="text-xs text-stone-400">"Loading\u{2026}"</p> }.into_any(),
                Some(false) => view! {
                    <LoadError what="this node\u{2019}s events" on_retry=reread />
                }.into_any(),
                Some(true) => view! {
                    {move || upcoming.get().is_empty().then(|| view! {
                        <p class="text-xs text-stone-400 dark:text-stone-600 italic py-2"
                            data-testid="no-upcoming-events">"Nothing coming up."</p>
                    })}
                    {move || (!upcoming.get().is_empty()).then(|| view! {
                        <EventRows events=upcoming show_node=false fixed_node=Some(node_id)
                            busy=busy on_changed=reread />
                    })}
                    {move || {
                        let n = earlier_count.get();
                        (n > 0).then(|| view! {
                            <p class="mt-2 text-xs text-stone-500 dark:text-stone-400"
                                data-testid="earlier-events-note">
                                {format!("{} earlier: in History, below.", common::event::how_many(n))}
                            </p>
                        })
                    }}
                }.into_any(),
            }}
        </SectionShell>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_sends_what_the_api_would_store_or_says_why_not() {
        let sent = typed_event(
            " Dentist ",
            "2026-12-01",
            "14:30",
            " ",
            "  bring forms ",
            None,
        )
        .expect("a good event");
        assert_eq!(sent.title, "Dentist");
        assert_eq!(sent.on_day.to_string(), "2026-12-01");
        assert_eq!(time_field(sent.at_time), "14:30");
        assert_eq!(sent.label, None);
        assert_eq!(sent.body.as_deref(), Some("bring forms"));

        assert_eq!(
            typed_event("x", "", "", "", "", None).unwrap_err(),
            "Choose a day."
        );
        assert_eq!(
            typed_event("x", "2026-12-01", "noon", "", "", None).unwrap_err(),
            "The time is not a time of day."
        );
        assert_eq!(
            typed_event("  ", "2026-12-01", "", "", "", None).unwrap_err(),
            "The title is required."
        );
    }

    #[test]
    fn a_rule_reads_as_a_sentence() {
        assert_eq!(sentence("the title is required"), "The title is required.");
        assert_eq!(sentence(""), "");
    }
}
