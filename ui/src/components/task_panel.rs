use common::{
    id::{NodeId, TaskId},
    task::{ListedTask, TaskStatus, UpdateTaskRequest},
};
use leptos::prelude::*;

use crate::app::TaskRefresh;
use crate::components::new_task_form::NewTaskForm;
use crate::components::node_section::{NodeSection, NotOnThisKind, SectionShell, section_shown};
use crate::components::task_actions::{
    PatchOpts, RowSignals, TaskCtx, delete_with_undo, patch_task, toggle_done, toggle_my_day,
};
use crate::components::task_common::{is_in_my_day, sort_tasks_by_order, status_done};
use crate::components::task_row::{EditSession, EditingTaskId, TaskEditorHeights};
use crate::components::task_row_scaffold::{
    CopyTaskButton, MyDayButton, TITLE_CLASS, TaskCheckbox, TaskEditor, TaskRowBody,
    action_btn_class, blocked_badge_view, completed_badge_view, decision_badge_view,
    due_badge_view, priority_dot_view, state_badge_view, waiting_badge_view,
};
use crate::components::toast::{ToastLevel, ToastState, push_toast};
use common::ontology::Capability;

// ── TaskPanel ─────────────────────────────────────────────────────────────────

#[component]
pub fn TaskPanel(
    node_id: NodeId,
    /// The node's kind may carry tasks (§3.2, #216). When it may not, the
    /// section shows only while it holds older tasks, with no add form.
    /// Required, so a new caller can't leave the add form on by omission.
    allowed: bool,
    /// The reader owns the node, so its older tasks are on their Data
    /// health page to fix.
    can_fix: bool,
    /// The declared state of this node when it is a Project (S6a), from the
    /// page: a parked or closed project keeps its tasks out of My Day's
    /// carry-over, and each row's "in My Day" mark must say the same.
    #[prop(into)]
    project_state: Signal<Option<common::project_state::ProjectState>>,
    /// The node's tasks, read by the page on `TaskRefresh`: the Plan
    /// (S12) reads the same answer.
    tasks: crate::components::node_plan::NodeTasks,
    /// The node's events, when its kind holds them: the add form offers
    /// the next milestone as a due date (#467).
    #[prop(default = None)]
    events: Option<crate::components::events::NodeEvents>,
) -> impl IntoView {
    let task_refresh = expect_context::<TaskRefresh>().0;
    // The rows read the state when they are built. A change on the page
    // (the state chip) builds them again from fresh tasks; the open
    // editor's draft lives above the rows and survives it (#250).
    Effect::new(move |seen: Option<()>| {
        project_state.track();
        if seen.is_some() {
            task_refresh.update(|n| *n += 1);
        }
    });
    // Captured at setup for the undo closures, which outlive the deleted rows.
    let toast_state = use_context::<ToastState>();

    let tasks_resource = tasks;

    // Saved inline-editor heights for the rows.
    TaskEditorHeights::provide();
    // Which row is editing, and its draft, live here, not in the row: a
    // refetch re-renders every row, which closed an open editor and dropped
    // its text (#250).
    let editing_id = RwSignal::new(None);
    provide_context(EditingTaskId(editing_id));
    EditSession::provide(editing_id);

    // Filter: hide done/cancelled tasks by default; toggled by the user.
    let show_completed = RwSignal::new(false);

    // Drag-to-reorder state — open tasks are kept in a local signal so
    // optimistic reorders survive the next resource refetch.
    let open_tasks: RwSignal<Vec<ListedTask>> = RwSignal::new(Vec::new());
    let done_tasks: RwSignal<Vec<ListedTask>> = RwSignal::new(Vec::new());
    let drag_src: RwSignal<Option<usize>> = RwSignal::new(None);
    let drag_over: RwSignal<Option<usize>> = RwSignal::new(None);

    // Sync open/done buckets whenever the resource (re-)loads.
    Effect::new(move |_| {
        let all = tasks_resource
            .get()
            .and_then(|r| r.ok())
            .unwrap_or_default();
        let (mut open, done): (Vec<_>, Vec<_>) =
            all.into_iter().partition(|t| !status_done(&t.status));
        sort_tasks_by_order(&mut open);
        open_tasks.set(open);
        done_tasks.set(done);
    });

    // Add-task form: collapsed behind the header toggle below.
    let show_form = RwSignal::new(false);

    // One section primitive for the node page (#131): open by default.
    let open = RwSignal::new(true);
    let count = Signal::derive(move || Some(open_tasks.with(Vec::len)));
    // Every task, done ones too: a done task on an Article still needs
    // moving, so it keeps the section up.
    // A failed load counts as "has items": the section then shows, error
    // and all, instead of vanishing on a node whose kind takes no tasks.
    let total = Signal::derive(move || {
        tasks_resource.with(|r| r.as_ref().map(|r| r.as_ref().map_or(1, Vec::len)))
    });
    let shown = Memo::new(move |_| section_shown(allowed, total.get()));
    let add_button: ChildrenFn = std::sync::Arc::new(move || {
        if !allowed {
            return ().into_any();
        }
        view! {
            <button
                class="p-1.5 rounded-lg text-stone-400 hover:text-stone-600 dark:hover:text-stone-300
                    hover:bg-stone-100 dark:hover:bg-stone-800 transition-colors cursor-pointer"
                title=move || if show_form.get() { "Cancel" } else { "Add task" }
                on:click=move |_| {
                    open.set(true);
                    show_form.update(|v| *v = !*v);
                }
            >
                <span class="material-symbols-outlined" style="font-size: 18px;" aria-hidden="true">
                    {move || if show_form.get() { "close" } else { "add" }}
                </span>
            </button>
        }
        .into_any()
    });

    view! {
        {move || shown.get().then(|| view! {
        <SectionShell section=NodeSection::Tasks open=open count=count actions=add_button.clone()>
            {(!allowed).then(|| view! { <NotOnThisKind capability=Capability::Tasks can_fix=can_fix /> })}
            // Add-task form.
            {move || show_form.get().then(|| view! {
                <div class="mb-4">
                    <NewTaskForm
                        node_id=node_id
                        refresh=task_refresh
                        events=events
                        on_added=Callback::new(move |()| show_form.set(false))
                    />
                </div>
            })}

            // Task list ──────────────────────────────────────────────────────
            // Empty state
            {move || {
                // A failed load is not "No tasks yet" (#281, 1.7).
                if matches!(tasks_resource.get(), Some(Err(_))) {
                    return view! {
                        <crate::components::load_error::LoadError
                            what="this node\u{2019}s tasks"
                            on_retry=Callback::new(move |()| task_refresh.update(|n| *n += 1))
                        />
                    }.into_any();
                }
                (open_tasks.get().is_empty() && done_tasks.get().is_empty()).then(|| view! {
                    <p class="text-sm text-stone-400 dark:text-stone-500 italic">
                        "No tasks yet."
                    </p>
                }).into_any()
            }}

            // Open tasks — draggable for reordering
            {move || open_tasks.get().into_iter().enumerate().map(|(idx, task)| view! {
                <div
                    draggable="true"
                    style=move || if drag_over.get() == Some(idx) {
                        "border-top: 2px solid #f59e0b; margin-top: -2px;"
                    } else { "" }
                    on:dragstart=move |_| drag_src.set(Some(idx))
                    on:dragover=move |ev| {
                        ev.prevent_default();
                        drag_over.set(Some(idx));
                    }
                    on:dragleave=move |_| {
                        if drag_over.get_untracked() == Some(idx) {
                            drag_over.set(None);
                        }
                    }
                    on:drop=move |ev| {
                        ev.prevent_default();
                        if let Some(src) = drag_src.get_untracked()
                            && src != idx
                        {
                            open_tasks.update(|list| {
                                let moved = list.remove(src);
                                let dst = if src < idx { idx - 1 } else { idx };
                                list.insert(dst.min(list.len()), moved);
                            });
                            let updates: Vec<(TaskId, i32)> = open_tasks
                                .get_untracked()
                                .iter()
                                .enumerate()
                                .map(|(i, t)| (t.id, (i as i32) * 10))
                                .collect();
                            wasm_bindgen_futures::spawn_local(async move {
                                if let Err(e) = crate::api::reorder_tasks(&updates).await {
                                    push_toast(
                                        ToastLevel::Error,
                                        format!("Reorder failed: {e}"),
                                    );
                                    // Refetch restores the server's order.
                                    task_refresh.update(|n| *n += 1);
                                }
                            });
                        }
                        drag_src.set(None);
                        drag_over.set(None);
                    }
                >
                    <TaskRow task=task task_refresh=task_refresh
                            project_state=project_state.get_untracked() />
                </div>
            }).collect_view()}

            // Completed tasks (revealed on demand) + disclosure / clear row
            {move || {
                let done = done_tasks.get();
                let done_count = done.len();
                if done_count == 0 { return ().into_any(); }

                let showing = show_completed.get();
                let done_ids: Vec<TaskId> = done.iter().map(|t| t.id).collect();
                let label = if showing {
                    "Hide completed".to_string()
                } else {
                    format!("{done_count} completed · show")
                };
                let icon = if showing { "expand_less" } else { "expand_more" };
                let ids_for_clear = done_ids.clone();

                view! {
                    // Completed rows
                    {showing.then(|| done.into_iter().map(|task| view! {
                        <TaskRow task=task task_refresh=task_refresh
                            project_state=project_state.get_untracked() />
                    }).collect_view())}

                    // Disclosure + clear-all bar
                    <div class="mt-2 flex items-center gap-3">
                        <button
                            class="flex items-center gap-1 text-xs
                                   text-stone-400 dark:text-stone-500
                                   hover:text-stone-600 dark:hover:text-stone-300
                                   transition-colors cursor-pointer"
                            on:click=move |_| show_completed.update(|v| *v = !*v)
                        >
                            <span class="material-symbols-outlined"
                                  style="font-size: 14px;">{icon}</span>
                            {label}
                        </button>
                        <button
                    aria-label="Delete all completed tasks"
                            class=crate::components::icon_button::icon_button_class(
                        crate::components::icon_button::IconButtonVariant::Danger,
                    )
                            title="Delete all completed tasks"
                            on:click=move |_| {
                                crate::components::task_actions::delete_tasks_with_undo(
                                    ids_for_clear.clone(),
                                    "completed",
                                    task_refresh,
                                    toast_state,
                                );
                            }
                        >
                            <span class="material-symbols-outlined" style="font-size: 18px;" aria-hidden="true">"delete_sweep"</span>
                        </button>
                    </div>
                }.into_any()
            }}
        </SectionShell>
        })}
    }
}

// ── TaskRow ───────────────────────────────────────────────────────────────────

#[component]
fn TaskRow(
    /// The task, with how many tasks it still waits for (S5d).
    task: ListedTask,
    task_refresh: RwSignal<u32>,
    /// The project's declared state as it was when the row was built.
    project_state: Option<common::project_state::ProjectState>,
) -> impl IntoView {
    // The row's own count, kept current by the editor's dependencies
    // section; the list's next load brings the server's.
    let blocked_by = RwSignal::new(task.blocked_by);
    // Who the title names, for this reader (#426).
    let names = RwSignal::new(task.mentions);
    // Who it waits on and since when, for this reader (#455).
    let waiting = StoredValue::new(task.waiting);
    let task = task.task;
    let task_id = task.id;
    let node_id = task.node_id;
    // Captured at setup for the undo closure, which outlives this row.
    let toast_state = use_context::<ToastState>();
    let prio = task.priority.clone();
    let due = task.due_date;
    // Asks its person for a decision since then (#467).
    let decision = task.decision_since;

    let today = crate::components::format_helpers::local_today();
    let in_my_day = RwSignal::new(is_in_my_day(&task, today, project_state));

    let status_sig = RwSignal::new(task.status.clone());
    let busy = RwSignal::new(false);
    let focus_date = task.focus_date;

    // Inline editing — title, priority, due date, state. The open
    // editor and its draft survive a refetch (#250).
    let editing_id = expect_context::<EditingTaskId>().0;
    let editing = move || editing_id.get() == Some(task_id);
    let session = expect_context::<EditSession>();
    let saved_task = StoredValue::new(task.clone());

    // Save all editable fields at once (the panel refetches; no optimistic
    // display to roll back).
    let on_save = move |req: UpdateTaskRequest| {
        patch_task(
            task_id,
            req,
            PatchOpts {
                err_prefix: "Save failed",
                refresh: Some(task_refresh),
                ..Default::default()
            },
            |_| {},
        );
    };

    let ctx = TaskCtx {
        today,
        refresh: task_refresh,
        toast_state,
    };

    // Toggle done ↔ open on checkbox click
    let on_toggle = move |ev: web_sys::MouseEvent| {
        toggle_done(
            task_id,
            status_sig.get_untracked(),
            focus_date,
            project_state,
            Some(RowSignals {
                status: status_sig,
                busy,
            }),
            ctx,
            Some(&ev),
        );
    };

    let on_delete = move |_| delete_with_undo(task_id, Some(busy), ctx, || {});

    let title_display = task.title.clone();
    let completed_at = task.completed_at;

    view! {
        <div
            class="group flex items-start gap-2 py-2 border-b border-stone-100 dark:border-stone-800 last:border-0"
            data-task-id=task_id.0.to_string()
        >
            // Checkbox — shared (task_row_scaffold)
            <TaskCheckbox
                done=Signal::derive(move || status_done(&status_sig.get()))
                on_toggle=on_toggle
            />

            // Title + meta
            <div class="flex-1 min-w-0">
                // Title — display or inline edit form (title + priority + due + state)
                {move || if editing() {
                    let draft = saved_task.with_value(|t| session.draft(t));
                    view! {
                        <div class="pb-1">
                            <TaskEditor
                                draft=draft
                                task_id=task_id
                                node_id=node_id
                                blocked_by=blocked_by
                                due=due
                                on_save=on_save
                                close=Callback::new(move |()| {
                                    if editing_id.get_untracked() == Some(task_id) {
                                        editing_id.set(None);
                                    }
                                })
                                reopen=std::sync::Arc::new(move || {
                                    editing_id.try_set(Some(task_id));
                                })
                                names=names
                            />
                        </div>
                    }.into_any()
                } else {
                    // ── Display: shared scaffold (title, then meta) ──
                    let td = title_display.clone();
                    let prio_disp = prio.clone();
                    let title_line = view! {
                        {priority_dot_view(&prio_disp)}
                        <span class=TITLE_CLASS
                              style=move || if status_done(&status_sig.get()) {
                                  "text-decoration: line-through;"
                              } else { "" }
                        >{move || crate::mention::title_view(&td, &names.get())}</span>
                    }
                    .into_any();
                    let meta_line = view! {
                        // Reads the live status (#281, 3.5): computed once
                        // at setup, the badge stayed red after a tick.
                        {due.map(|d| move || due_badge_view(
                            d,
                            common::task::is_overdue(&status_sig.get(), Some(d), today),
                        ))}
                        // Waiting or Cancelled, said in words. Reads the
                        // live status: it was read once at setup (S5a).
                        {move || state_badge_view(&status_sig.get())}
                        // Who it waits on, while it still waits (#455).
                        {move || (status_sig.get() == common::task::TaskStatus::Waiting)
                            .then(|| waiting.with_value(|w| w.as_ref().map(|w| waiting_badge_view(w, today))))
                            .flatten()}
                        // Asks for a decision (#467), while it is Open.
                        {move || (status_sig.get() == common::task::TaskStatus::Open)
                            .then(|| decision.map(|d| decision_badge_view(d, today)))
                            .flatten()}
                        // Still waits for another task (S5d). Not on a
                        // finished one.
                        {move || {
                            common::task_dependency::is_blocked(&status_sig.get(), blocked_by.get())
                                .then(|| blocked_badge_view(blocked_by.get()))
                        }}
                        // When it was completed. Only while it is still
                        // ticked: an untick is shown before the refetch.
                        {completed_at.map(|at| move || {
                            matches!(status_sig.get(), TaskStatus::Done)
                                .then(|| completed_badge_view(at))
                        })}
                    }
                    .into_any();
                    view! { <TaskRowBody title_line=title_line meta_line=meta_line/> }
                        .into_any()
                }}
            </div>

            // Actions — right cluster; unified order (context, edit, delete).
            // Hidden at phone width while the row is edited, as in My Day's
            // row: the editor needs the width, and has its own Save and
            // Cancel.
            <div class=move || if editing() {
                "hidden sm:flex items-center gap-0.5 flex-shrink-0"
            } else {
                "flex items-center gap-0.5 flex-shrink-0"
            }>
                <MyDayButton
                    active=in_my_day
                    on_toggle=Callback::new(move |()| toggle_my_day(task_id, in_my_day, ctx))
                />
                <CopyTaskButton
                    title=Signal::derive(move || saved_task.with_value(|t| t.title.clone()))
                />
                <button
                    class=action_btn_class("hover:text-stone-600 dark:hover:text-stone-300")
                    title="Edit task"
                    // Opens on the saved values.
                    on:click=move |_| saved_task.with_value(|t| session.open(t))
                >
                    <span aria-hidden="true" class="material-symbols-outlined" style="font-size:16px;">{"edit"}</span>
                </button>
                <button
                    class=action_btn_class("hover:text-red-500 dark:hover:text-red-400")
                    title="Delete task"
                    on:click=on_delete
                >
                    <span aria-hidden="true" class="material-symbols-outlined" style="font-size:16px;">{"delete"}</span>
                </button>
            </div>
        </div>
    }
}
