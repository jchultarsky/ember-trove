//! The add-task form of a Project's `TaskPanel`: icon submit,
//! priority/due controls and an inline error.
//!
//! It always creates the task on its node. The Inbox's variant with an
//! optional Project picker went with the Inbox (S4c, #240): a task needs its
//! Project (ONTOLOGY §9.3), and loose input is a capture.
//!
//! The ☀ toggle commits the new task to My Day in the same request
//! (`focus_date` = the viewer's local today), instead of a create-then-toggle
//! second step. Editing a task deliberately has no such field: each row's own
//! ☀ action already applies immediately, and a second, Save-gated control for
//! the same state would drift from it.
//!
//! On a Project with events (#467) the form offers a due date: the next
//! milestone, else the next event (`common::plan::suggested_due`), as a
//! chip while the due field is empty. A tap fills the field; left alone,
//! the task stays undated. Nothing while the events are loading or failed.

use common::{id::NodeId, task::CreateTaskRequest};
use leptos::prelude::*;

use crate::components::due_date_field::DueDateField;
use crate::components::format_helpers::local_today;
use crate::components::mention_picker::{Dock, MentionPicker};
use crate::components::task_common::parse_priority;
use crate::components::task_row_scaffold::PriorityPicker;

/// Reusable "new task" form.
///
/// * `node_id` — the Project the task is created on.
/// * `refresh` — bumped after a successful create so the surrounding list reloads.
/// * `on_added` — optional callback invoked after a successful create (the node
///   panel uses it to collapse the form again).
#[component]
pub fn NewTaskForm(
    node_id: NodeId,
    refresh: RwSignal<u32>,
    #[prop(default = None)] events: Option<crate::components::events::NodeEvents>,
    #[prop(optional)] on_added: Option<Callback<()>>,
) -> impl IntoView {
    let today = local_today();
    let suggestion = Signal::derive(move || {
        let list = events?.list.get()?.ok()?;
        common::plan::suggested_due(&list.events, node_id, today)
    });
    // Core form state
    let new_title = RwSignal::new(String::new());
    let new_priority = RwSignal::new("medium".to_string());
    let new_due = RwSignal::new(String::new());
    let new_my_day = RwSignal::new(false);
    let adding = RwSignal::new(false);
    let add_error = RwSignal::new(Option::<String>::None);
    // The `@` picker on the title (#426).
    let title_ref = NodeRef::<leptos::html::Input>::new();
    let picker = MentionPicker::for_line(new_title, title_ref);

    let do_add = move || {
        // Enter bypassed the button's `disabled`: a fast double Enter created
        // the task twice.
        if adding.get_untracked() {
            return;
        }
        let title = new_title.get_untracked().trim().to_string();
        if title.is_empty() {
            add_error.set(Some("Title is required.".to_string()));
            return;
        }
        let priority = parse_priority(&new_priority.get_untracked());
        let due_date = common::when::parse_date(new_due.get_untracked().trim());
        let focus_date = new_my_day.get_untracked().then(local_today);
        adding.set(true);
        add_error.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            let req = CreateTaskRequest {
                title,
                node_id: Some(node_id),
                status: None,
                priority: Some(priority),
                focus_date,
                due_date,
            };
            match crate::api::create_task(node_id, &req).await {
                Ok(_) => {
                    new_title.set(String::new());
                    new_priority.set("medium".to_string());
                    new_due.set(String::new());
                    new_my_day.set(false);
                    refresh.update(|n| *n += 1);
                    if let Some(cb) = on_added {
                        cb.run(());
                    }
                }
                Err(e) => add_error.set(Some(format!("{e}"))),
            }
            adding.set(false);
        });
    };

    view! {
        <div
            class="p-3 rounded-lg bg-stone-50 dark:bg-stone-800/50
                border border-stone-200 dark:border-stone-700 space-y-2"
            data-testid="new-task-form"
        >
            // Relative: the `@` list docks under the box.
            <div class="relative">
                {picker.view(Dock::Below)}
                <input
                    type="text"
                    node_ref=title_ref
                    placeholder="Task title…"
                    aria-label="Task title"
                    autocomplete="off"
                    class="w-full bg-transparent text-sm text-stone-900 dark:text-stone-100
                        focus:outline-none placeholder-stone-400"
                    aria-autocomplete="list"
                    aria-controls=move || picker.controls()
                    aria-activedescendant=move || picker.active_descendant()
                    prop:value=move || new_title.get()
                    on:input=move |ev| {
                        new_title.set(event_target_value(&ev));
                        picker.after_input(&ev);
                    }
                    on:click=move |_| picker.after_click()
                    on:keyup=move |ev: leptos::ev::KeyboardEvent| picker.on_keyup(&ev)
                    on:blur=move |_| picker.close()
                    on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                        // The list takes its keys first: Enter on a
                        // highlighted person picks them, not the form.
                        if picker.on_keydown(&ev) { return; }
                        if ev.key() == "Enter" { do_add(); }
                    }
                />
            </div>
            <div class="flex items-center gap-2 flex-wrap">
                <PriorityPicker value=new_priority />
                <DueDateField value=new_due />
                {move || suggestion.get().filter(|_| new_due.get().trim().is_empty()).map(|s| {
                    let words = s.words(today);
                    let icon = if s.milestone {
                        crate::components::events::MILESTONE_ICON
                    } else {
                        crate::components::events::EVENTS_ICON
                    };
                    let day = common::when::Strf::strf(&s.day, "%Y-%m-%d").to_string();
                    view! {
                        <button type="button" data-testid="due-suggestion"
                            class="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-xs
                                border border-dashed border-stone-300 dark:border-stone-600
                                text-stone-600 dark:text-stone-300 hover:bg-stone-100
                                dark:hover:bg-stone-700 transition-colors cursor-pointer"
                            title="Use this due date"
                            aria-label=format!("Use the due date: {words}")
                            on:click=move |_| new_due.set(day.clone())
                        >
                            <span aria-hidden="true" class="material-symbols-outlined"
                                style="font-size:14px;">{icon}</span>
                            {words.clone()}
                        </button>
                    }
                })}
                // My Day — same glyph as the row action; filled when on.
                <button
                    type="button"
                    class=move || if new_my_day.get() {
                        "p-1 rounded-lg text-amber-500 bg-amber-50 dark:text-amber-400 \
                         dark:bg-amber-900/30 transition-colors cursor-pointer"
                    } else {
                        "p-1 rounded-lg text-stone-400 dark:text-stone-500 \
                         hover:text-amber-500 dark:hover:text-amber-400 \
                         hover:bg-stone-100 dark:hover:bg-stone-700 transition-colors cursor-pointer"
                    }
                    title=move || if new_my_day.get() { "Will be added to My Day" } else { "Add to My Day" }
                    aria-label="Add to My Day"
                    aria-pressed=move || if new_my_day.get() { "true" } else { "false" }
                    on:click=move |_| new_my_day.update(|v| *v = !*v)
                >
                    <span
                        class="material-symbols-outlined"
                        style=move || if new_my_day.get() {
                            "font-size:18px; font-variation-settings: 'FILL' 1;"
                        } else {
                            "font-size:18px;"
                        }
                    >"wb_sunny"</span>
                </button>
                <span class="flex-1"/>
                <button
                    class="p-1.5 rounded-lg text-stone-400 hover:text-green-600 dark:hover:text-green-400
                        hover:bg-green-50 dark:hover:bg-green-900/30 transition-colors cursor-pointer
                        disabled:opacity-50 disabled:cursor-not-allowed"
                    title=move || if adding.get() { "Adding…" } else { "Add task" }
                    on:click=move |_| do_add()
                    disabled=move || adding.get()
                >
                    <span aria-hidden="true" class="material-symbols-outlined">
                        {move || if adding.get() { "hourglass_empty" } else { "add" }}
                    </span>
                </button>
            </div>

            {move || add_error.get().map(|msg| view! {
                <p role="alert" class="text-xs text-red-500">{msg}</p>
            })}
        </div>
    }
}
