#[allow(unused_imports)]
use common::when::Strf;
use std::collections::HashSet;

use common::{
    id::{NodeId, TagId},
    node::{Node, NodeSort},
    project_state::ProjectState,
    tag::Tag,
};
use leptos::prelude::*;

use crate::api::NodeListQuery;
use uuid::Uuid;

use crate::components::empty_state::EmptyState;
use crate::components::modals::delete_confirm::{DeleteConfirmModal, node_delete_details};
use crate::components::node_meta::{
    status_color, status_icon, status_label, type_icon, type_label,
};
use crate::components::page_header::PageHeader;
use crate::components::toast::{ToastLevel, push_toast};
use leptos_router::hooks::use_navigate;

// ── Sorting ────────────────────────────────────────────────────────────────────

/// The icon beside a sort order's label (the labels are `NodeSort::label`).
fn sort_icon(sort: NodeSort) -> &'static str {
    match sort {
        NodeSort::TitleAsc | NodeSort::TitleDesc => "sort_by_alpha",
        NodeSort::ModifiedDesc | NodeSort::ModifiedAsc => "schedule",
    }
}

/// "Load more" presses that count for `query` (none after a filter change).
fn presses_untracked(more: RwSignal<(NodeListQuery, u32)>, query: &NodeListQuery) -> u32 {
    more.with_untracked(|(for_query, n)| if for_query == query { *n } else { 0 })
}

// ── NodeList ───────────────────────────────────────────────────────────────────

#[component]
pub fn NodeList() -> impl IntoView {
    let navigate = use_navigate();
    let refresh = expect_context::<RwSignal<u32>>();
    let tag_filter = use_context::<RwSignal<Option<Tag>>>().unwrap_or_else(|| RwSignal::new(None));

    let node_type_filter =
        use_context::<RwSignal<Option<String>>>().unwrap_or_else(|| RwSignal::new(None));

    let status_filter: RwSignal<Option<String>> = RwSignal::new(None);
    // Project status (#143): only on the Projects page.
    let project_status_filter: RwSignal<Option<String>> = RwSignal::new(None);
    // The declared state (S6a): also only on the Projects page.
    let project_state_filter: RwSignal<Option<ProjectState>> = RwSignal::new(None);
    let on_projects = move || node_type_filter.get().as_deref() == Some("project");
    let show_archived = RwSignal::new(false);
    let sort_key = RwSignal::new(NodeSort::ModifiedDesc);
    // How many times "Load more" was pressed, and for which filters: a
    // change of filter, kind or order starts from the first page again
    // without a second fetch (#257).
    let more: RwSignal<(NodeListQuery, u32)> = RwSignal::new((NodeListQuery::default(), 0));
    let show_sort_menu = RwSignal::new(false);

    // Bulk selection state — shared between NodeList (action bar) and NodeCards (checkboxes).
    let selected_ids: RwSignal<HashSet<Uuid>> = RwSignal::new(HashSet::new());
    let show_apply_menu = RwSignal::new(false);
    let show_remove_menu = RwSignal::new(false);
    let confirm_bulk_delete = RwSignal::new(false);

    // Every filter and the order go to the server, which applies them
    // before paging (#257).
    let query = Memo::new(move |_| NodeListQuery {
        status: status_filter.get(),
        project_status: project_status_filter.get().filter(|_| on_projects()),
        project_state: project_state_filter.get().filter(|_| on_projects()),
        tag_id: tag_filter.get().map(|t| t.id.0),
        include_archived: show_archived.get(),
        node_type: node_type_filter.get(),
        sort: sort_key.get(),
    });
    let presses = move || {
        let q = query.get();
        more.with(|(for_query, n)| if *for_query == q { *n } else { 0 })
    };
    let nodes = LocalResource::new(move || {
        let _ = refresh.get();
        let q = query.get();
        let limit = common::node::node_list_limit(presses());
        async move { crate::api::fetch_node_list(&q, limit).await }
    });

    // All available tags — used by the per-card tag picker.
    let all_tags = LocalResource::new(crate::api::fetch_tags);

    view! {
        <div class="flex flex-col h-full">
            <PageHeader title=Signal::derive(move || match node_type_filter.get().as_deref() {
                Some("project") => "Projects",
                Some("area") => "Areas",
                Some("reference") => "References",
                Some("article") | Some(_) => "Articles",
                None => "All Nodes",
            })>
                <div class="flex items-center gap-2">
                    // Active tag-filter badge
                    {move || tag_filter.get().map(|tag| {
                        let name = tag.name.clone();
                        let color = tag.color.clone();
                        view! {
                            <button
                                class="flex items-center gap-1 px-2 py-0.5 text-xs rounded-full text-white
                                    transition-colors hover:opacity-80"
                                style=format!("background-color: {color}")
                                on:click=move |_| tag_filter.set(None)
                                title="Clear tag filter"
                            >
                                <span class="material-symbols-outlined" style="font-size:11px;">"label"</span>
                                {name}
                                " \u{00d7}"
                            </button>
                        }
                    })}

                    // Sort picker — shows current label so it's discoverable
                    <div class="relative">
                        <button
                            class="flex items-center gap-1 px-2 py-1 rounded-lg text-xs
                                text-stone-500 dark:text-stone-400
                                hover:text-stone-700 dark:hover:text-stone-200
                                hover:bg-stone-100 dark:hover:bg-stone-800
                                border border-stone-200 dark:border-stone-700
                                transition-colors"
                            on:click=move |_| show_sort_menu.update(|v| *v = !*v)
                        >
                            <span class="material-symbols-outlined" style="font-size: 14px;">
                                {move || sort_icon(sort_key.get())}
                            </span>
                            {move || sort_key.get().label()}
                            <span class="material-symbols-outlined" style="font-size: 14px;">"expand_more"</span>
                        </button>
                        {move || show_sort_menu.get().then(|| view! {
                            <div
                                class="fixed inset-0 z-10"
                                on:click=move |_| show_sort_menu.set(false)
                            />
                            <div class="absolute right-0 top-full mt-1 z-20 w-44
                                bg-white dark:bg-stone-900 rounded-xl shadow-xl
                                border border-stone-200 dark:border-stone-700 overflow-hidden">
                                {NodeSort::ALL.iter().map(|&opt| {
                                    view! {
                                        <button
                                            class=move || {
                                                let active = sort_key.get() == opt;
                                                let base = "w-full text-left px-3 py-2 text-xs flex items-center gap-2 transition-colors";
                                                if active {
                                                    format!("{base} bg-amber-50 dark:bg-amber-900/20 text-amber-700 dark:text-amber-400 font-medium")
                                                } else {
                                                    format!("{base} text-stone-700 dark:text-stone-300 hover:bg-stone-50 dark:hover:bg-stone-800")
                                                }
                                            }
                                            on:click=move |_| {
                                                sort_key.set(opt);
                                                show_sort_menu.set(false);
                                            }
                                        >
                                            <span class="material-symbols-outlined" style="font-size: 14px;">
                                                {sort_icon(opt)}
                                            </span>
                                            {opt.label()}
                                        </button>
                                    }
                                }).collect::<Vec<_>>()}
                            </div>
                        })}
                    </div>

                    <button
                        class="p-1.5 rounded-lg text-stone-400 hover:text-stone-600 dark:hover:text-stone-300
                            hover:bg-stone-100 dark:hover:bg-stone-800 transition-colors"
                        on:click=move |_| navigate("/nodes/new", Default::default())
                        title="New node"
                    >
                        <span aria-hidden="true" class="material-symbols-outlined">"add"</span>
                    </button>
                </div>
            </PageHeader>

            // Status filter pills + archived toggle
            <div class="flex items-center gap-1 px-6 py-2 border-b border-stone-100 dark:border-stone-800">
                // Primary status pills (active statuses only)
                {[
                    ("All", None),
                    ("Draft", Some("draft")),
                    ("Published", Some("published")),
                ].iter().map(|&(label, value)| {
                    let value_owned: Option<String> = value.map(|s| s.to_string());
                    let value_cmp = value_owned.clone();
                    view! {
                        <button
                            class=move || {
                                // When showing archived, "All" pill is not the active view.
                                let archived_on = show_archived.get();
                                let active = !archived_on && status_filter.get() == value_cmp;
                                let base = "px-2.5 py-0.5 text-xs rounded-full font-medium transition-colors";
                                if active {
                                    format!("{base} bg-ember text-white")
                                } else {
                                    format!("{base} bg-stone-100 dark:bg-stone-800 text-stone-600 dark:text-stone-400 hover:bg-stone-200 dark:hover:bg-stone-700")
                                }
                            }
                            on:click={
                                let value_set = value_owned.clone();
                                move |_| {
                                    status_filter.set(value_set.clone());
                                    show_archived.set(false);
                                }
                            }
                        >
                            {label}
                        </button>
                    }
                }).collect::<Vec<_>>()}

                // Project status filter (#143), Projects page only.
                {move || on_projects().then(|| view! {
                    <ProjectStatusFilter selected=project_status_filter />
                    <ProjectStateFilter selected=project_state_filter />
                })}

                // Spacer pushes the archived toggle to the right
                <span class="flex-1" />

                // Archived toggle — visually separate from the primary pills
                <button
                    class=move || {
                        let active = show_archived.get();
                        let base = "flex items-center gap-1 px-2 py-0.5 text-xs rounded-full font-medium transition-colors border";
                        if active {
                            format!("{base} bg-stone-600 text-white border-stone-600 dark:bg-stone-500 dark:border-stone-500")
                        } else {
                            format!("{base} border-stone-300 dark:border-stone-600 text-stone-400 dark:text-stone-500 hover:text-stone-600 dark:hover:text-stone-300 hover:border-stone-400 dark:hover:border-stone-500")
                        }
                    }
                    on:click=move |_| {
                        show_archived.update(|v| *v = !*v);
                        // Clear status pill when toggling archived view
                        if show_archived.get() {
                            status_filter.set(None);
                        }
                    }
                    title="Toggle visibility of archived nodes"
                >
                    <span aria-hidden="true" class="material-symbols-outlined" style="font-size:11px;">"inventory_2"</span>
                    {move || if show_archived.get() { "Hide archived" } else { "Show archived" }}
                </button>
            </div>

            // Bulk action bar — shown when ≥1 nodes are selected
            {move || {
                let sel = selected_ids.get();
                if sel.is_empty() { return None; }
                let count = sel.len();
                let all_tags_snap = all_tags.get().and_then(|r| r.ok()).unwrap_or_default();
                let all_tags_apply  = StoredValue::new(all_tags_snap.clone());
                let all_tags_remove = StoredValue::new(all_tags_snap);
                Some(view! {
                    <div class="flex items-center gap-2 px-6 py-2 bg-amber-50 dark:bg-amber-900/20
                                border-b border-amber-200 dark:border-amber-800">
                        <span class="text-xs font-semibold text-amber-700 dark:text-amber-400">
                            {format!("{count} selected")}
                        </span>
                        // Apply tag dropdown
                        <div class="relative">
                            <button
                                class="flex items-center gap-1 px-2 py-1 text-xs rounded-lg
                                    bg-amber-100 dark:bg-amber-900/40
                                    text-amber-700 dark:text-amber-400
                                    hover:bg-amber-200 dark:hover:bg-amber-900/60
                                    border border-amber-300 dark:border-amber-700
                                    transition-colors"
                                on:click=move |_| {
                                    show_apply_menu.update(|v| *v = !*v);
                                    show_remove_menu.set(false);
                                }
                            >
                                <span class="material-symbols-outlined" style="font-size:13px;">"add"</span>
                                "Apply tag"
                            </button>
                            {move || show_apply_menu.get().then(|| {
                                let tags = all_tags_apply.get_value();
                                let sel_snap = selected_ids.get();
                                view! {
                                    <div class="fixed inset-0 z-10" on:click=move |_| show_apply_menu.set(false) />
                                    <div class="absolute left-0 top-full mt-1 z-20 w-48
                                        bg-white dark:bg-stone-900 rounded-xl shadow-xl
                                        border border-stone-200 dark:border-stone-700 overflow-hidden">
                                        {if tags.is_empty() {
                                            view! {
                                                <div class="px-3 py-2 text-xs text-stone-400">"No tags defined"</div>
                                            }.into_any()
                                        } else {
                                            view! {
                                                <div>
                                                {tags.into_iter().map(|tag| {
                                                    let tag_id = tag.id;
                                                    let color  = tag.color.clone();
                                                    let name   = tag.name.clone();
                                                    let ids: Vec<NodeId> = sel_snap.iter().map(|&u| NodeId(u)).collect();
                                                    view! {
                                                        <button
                                                            class="w-full text-left px-3 py-1.5 text-xs flex items-center gap-2
                                                                hover:bg-stone-50 dark:hover:bg-stone-800 transition-colors"
                                                            on:click=move |_| {
                                                                show_apply_menu.set(false);
                                                                let ids = ids.clone();
                                                                wasm_bindgen_futures::spawn_local(async move {
                                                                    let mut ok = 0usize;
                                                                    for nid in &ids {
                                                                        if crate::api::attach_tag(*nid, tag_id).await.is_ok() {
                                                                            ok += 1;
                                                                        }
                                                                    }
                                                                    push_toast(ToastLevel::Success,
                                                                        format!("Applied tag to {ok} node(s)."));
                                                                    selected_ids.set(HashSet::new());
                                                                    refresh.update(|n| *n += 1);
                                                                });
                                                            }
                                                        >
                                                            <span class="w-2 h-2 rounded-full shrink-0"
                                                                  style=format!("background-color:{color}") />
                                                            <span class="text-stone-700 dark:text-stone-300">{name}</span>
                                                        </button>
                                                    }
                                                }).collect::<Vec<_>>()}
                                                </div>
                                            }.into_any()
                                        }}
                                    </div>
                                }
                            })}
                        </div>
                        // Remove tag dropdown
                        <div class="relative">
                            <button
                                class="flex items-center gap-1 px-2 py-1 text-xs rounded-lg
                                    bg-stone-100 dark:bg-stone-800
                                    text-stone-600 dark:text-stone-400
                                    hover:bg-stone-200 dark:hover:bg-stone-700
                                    border border-stone-300 dark:border-stone-600
                                    transition-colors"
                                on:click=move |_| {
                                    show_remove_menu.update(|v| *v = !*v);
                                    show_apply_menu.set(false);
                                }
                            >
                                <span class="material-symbols-outlined" style="font-size:13px;">"remove"</span>
                                "Remove tag"
                            </button>
                            {move || show_remove_menu.get().then(|| {
                                let tags = all_tags_remove.get_value();
                                let sel_snap = selected_ids.get();
                                view! {
                                    <div class="fixed inset-0 z-10" on:click=move |_| show_remove_menu.set(false) />
                                    <div class="absolute left-0 top-full mt-1 z-20 w-48
                                        bg-white dark:bg-stone-900 rounded-xl shadow-xl
                                        border border-stone-200 dark:border-stone-700 overflow-hidden">
                                        {if tags.is_empty() {
                                            view! {
                                                <div class="px-3 py-2 text-xs text-stone-400">"No tags defined"</div>
                                            }.into_any()
                                        } else {
                                            view! {
                                                <div>
                                                {tags.into_iter().map(|tag| {
                                                    let tag_id = tag.id;
                                                    let color  = tag.color.clone();
                                                    let name   = tag.name.clone();
                                                    let ids: Vec<NodeId> = sel_snap.iter().map(|&u| NodeId(u)).collect();
                                                    view! {
                                                        <button
                                                            class="w-full text-left px-3 py-1.5 text-xs flex items-center gap-2
                                                                hover:bg-stone-50 dark:hover:bg-stone-800 transition-colors"
                                                            on:click=move |_| {
                                                                show_remove_menu.set(false);
                                                                let ids = ids.clone();
                                                                wasm_bindgen_futures::spawn_local(async move {
                                                                    let mut ok = 0usize;
                                                                    for nid in &ids {
                                                                        if crate::api::detach_tag(*nid, tag_id).await.is_ok() {
                                                                            ok += 1;
                                                                        }
                                                                    }
                                                                    push_toast(ToastLevel::Success,
                                                                        format!("Removed tag from {ok} node(s)."));
                                                                    selected_ids.set(HashSet::new());
                                                                    refresh.update(|n| *n += 1);
                                                                });
                                                            }
                                                        >
                                                            <span class="w-2 h-2 rounded-full shrink-0"
                                                                  style=format!("background-color:{color}") />
                                                            <span class="text-stone-700 dark:text-stone-300">{name}</span>
                                                        </button>
                                                    }
                                                }).collect::<Vec<_>>()}
                                                </div>
                                            }.into_any()
                                        }}
                                    </div>
                                }
                            })}
                        </div>
                        // Bulk delete
                        <button
                            class="flex items-center gap-1 px-2 py-1 text-xs rounded-lg
                                bg-red-50 dark:bg-red-900/20
                                text-red-600 dark:text-red-400
                                hover:bg-red-100 dark:hover:bg-red-900/40
                                border border-red-200 dark:border-red-800
                                transition-colors"
                            on:click=move |_| confirm_bulk_delete.set(true)
                        >
                            <span class="material-symbols-outlined" style="font-size:13px;">"delete"</span>
                            "Delete"
                        </button>
                        // Bulk export (uses existing full-export endpoint)
                        <a
                            href="/api/export"
                            download=true
                            // Renew the session first (#190).
                            on:click=move |ev| {
                                ev.prevent_default();
                                crate::api::start_download("/api/export".to_string());
                            }
                            class="flex items-center gap-1 px-2 py-1 text-xs rounded-lg
                                bg-stone-100 dark:bg-stone-800
                                text-stone-600 dark:text-stone-400
                                hover:bg-stone-200 dark:hover:bg-stone-700
                                border border-stone-300 dark:border-stone-600
                                transition-colors no-underline"
                        >
                            <span class="material-symbols-outlined" style="font-size:13px;">"download"</span>
                            "Export ZIP"
                        </a>
                        <span class="flex-1"/>
                        // Clear selection
                        <button
                            class="flex items-center gap-1 px-2 py-1 text-xs rounded-lg
                                text-stone-500 dark:text-stone-400
                                hover:text-stone-700 dark:hover:text-stone-200
                                hover:bg-stone-100 dark:hover:bg-stone-800 transition-colors"
                            on:click=move |_| selected_ids.set(HashSet::new())
                        >
                            <span class="material-symbols-outlined" style="font-size:13px;">"close"</span>
                            "Clear"
                        </button>
                    </div>
                }.into_any())
            }}

            <div class="flex-1 overflow-auto">
                <Transition fallback=move || view! {
                    <ul class="divide-y divide-stone-100 dark:divide-stone-800">
                        {(0..6).map(|_| view! {
                            <li class="px-6 py-4">
                                <div class="flex items-start justify-between gap-3">
                                    <div class="min-w-0 flex-1 space-y-2">
                                        <div class="flex items-center gap-2">
                                            <div class="w-4 h-4 rounded bg-stone-200 dark:bg-stone-700 animate-pulse flex-shrink-0" />
                                            <div class="h-3.5 rounded bg-stone-200 dark:bg-stone-700 animate-pulse w-40" />
                                            <div class="w-4 h-4 rounded bg-stone-100 dark:bg-stone-800 animate-pulse flex-shrink-0" />
                                        </div>
                                        <div class="h-2.5 rounded bg-stone-100 dark:bg-stone-800 animate-pulse w-64" />
                                    </div>
                                    <div class="h-2.5 rounded bg-stone-100 dark:bg-stone-800 animate-pulse w-20 shrink-0 mt-1" />
                                </div>
                            </li>
                        }).collect::<Vec<_>>()}
                    </ul>
                }>
                    {move || {
                        nodes.get().map(|result| {
                            match result {
                                Ok((list, _)) if list.is_empty() => view! {
                                    <div class="h-full flex flex-col justify-center">
                                        <EmptyState icon="description" message="No nodes found." />
                                    </div>
                                }.into_any(),
                                // The server filtered by kind and sorted
                                // (pinned first), so the rows are shown as
                                // they came (#257).
                                Ok((list, total)) => {
                                    let shown = list.len() as u64;
                                    // Snapshot available tags (empty vec if resource hasn't resolved yet).
                                    let available_tags = all_tags
                                        .get()
                                        .and_then(|r| r.ok())
                                        .unwrap_or_default();
                                    view! {
                                        <NodeCards
                                            nodes=list
                                            available_tags=available_tags
                                            selected_ids=selected_ids
                                        />
                                        {(shown < total).then(|| view! {
                                            <div class="flex items-center justify-center gap-3 px-4 py-4
                                                        text-xs text-stone-500 dark:text-stone-400"
                                                 data-testid="node-list-more">
                                                <span>{format!("Showing {shown} of {total}")}</span>
                                                <button
                                                    class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg
                                                           border border-stone-300 dark:border-stone-700
                                                           text-stone-700 dark:text-stone-300 font-medium
                                                           hover:bg-stone-100 dark:hover:bg-stone-800 transition-colors"
                                                    on:click=move |_| {
                                                        let q = query.get_untracked();
                                                        let n = presses_untracked(more, &q);
                                                        more.set((q, n + 1));
                                                    }
                                                >
                                                    <span class="material-symbols-outlined" style="font-size:14px;"
                                                          aria-hidden="true">"expand_more"</span>
                                                    "Load more"
                                                </button>
                                            </div>
                                        })}
                                    }.into_any()
                                }
                                Err(e) => view! {
                                    <div class="p-6 text-red-500 text-sm">{format!("Error: {e}")}</div>
                                }.into_any(),
                            }
                        })
                    }}
                </Transition>
            </div>

            // Bulk delete confirmation modal
            <DeleteConfirmModal
                show=Signal::derive(move || confirm_bulk_delete.get())
                item_name=Signal::derive(move || {
                    let n = selected_ids.get().len();
                    format!("{n} selected node{}", if n == 1 { "" } else { "s" })
                })
                on_confirm=Callback::new(move |()| {
                    confirm_bulk_delete.set(false);
                    let ids: Vec<NodeId> = selected_ids
                        .get_untracked()
                        .iter()
                        .map(|&u| NodeId(u))
                        .collect();
                    leptos::task::spawn_local(async move {
                        let mut ok = 0usize;
                        for nid in &ids {
                            if crate::api::delete_node(*nid).await.is_ok() {
                                ok += 1;
                            }
                        }
                        let (all, message) = crate::components::load_error::bulk_delete_outcome(
                            ok,
                            ids.len(),
                            "node",
                        );
                        push_toast(
                            if all { ToastLevel::Success } else { ToastLevel::Error },
                            message,
                        );
                        selected_ids.set(HashSet::new());
                        refresh.update(|n| *n += 1);
                    });
                })
                on_cancel=Callback::new(move |()| confirm_bulk_delete.set(false))
                details=node_delete_details(
                    confirm_bulk_delete.into(),
                    Signal::derive(move || {
                        selected_ids.get().iter().map(|&u| NodeId(u)).collect()
                    }),
                )
            />
        </div>
    }
}

// ── NodeCards ──────────────────────────────────────────────────────────────────

#[component]
fn NodeCards(
    nodes: Vec<Node>,
    available_tags: Vec<Tag>,
    selected_ids: RwSignal<HashSet<Uuid>>,
) -> impl IntoView {
    let navigate = use_navigate();
    let tag_filter = use_context::<RwSignal<Option<Tag>>>().unwrap_or_else(|| RwSignal::new(None));
    let refresh = expect_context::<RwSignal<u32>>();

    // Wrap in StoredValue so it is Copy and can be captured across per-card closures.
    let available_tags = StoredValue::new(available_tags);

    view! {
        <ul class="divide-y divide-stone-100 dark:divide-stone-800">
            {nodes.into_iter().map(|node| {
                let id      = node.id;
                let nt      = node.node_type.as_str().to_string();
                let st      = node.status.as_str().to_string();
                let updated = node.updated_at.strf("%b %d, %Y").to_string();
                let tags    = node.tags.clone();
                // Snapshot of currently-applied tags for this card (used in picker state).
                let node_tags_stored = StoredValue::new(node.tags.clone());
                let pinned  = node.pinned;
                let project_status = node.project_status.clone()
                    .filter(|_| common::ontology::allows(&node.node_type, common::ontology::Capability::ProjectStatus));
                // Parked, complete or cancelled says so; active says nothing.
                let project_state = node.project_state;

                // Per-card picker visibility signal.
                let show_picker = RwSignal::new(false);

                let t_icon  = type_icon(&nt);
                let t_label = type_label(&nt);
                let s_icon  = status_icon(&st);
                let s_label = status_label(&st);
                let s_color = status_color(&st);

                let node_uuid = id.0;
                let nav = navigate.clone();
                view! {
                    <li
                        class="px-4 py-3.5 hover:bg-stone-50 dark:hover:bg-stone-900/60
                               cursor-pointer transition-colors"
                        on:click=move |_| {
                            // Only navigate if nothing is selected (bulk mode off)
                            // — prevents accidental navigation while selecting.
                            if selected_ids.get_untracked().is_empty() {
                                nav(&format!("/nodes/{id}"), Default::default());
                            }
                        }
                    >
                        <div class="flex items-start gap-3">
                            // Checkbox — always visible; click toggles selection
                            <input
                                type="checkbox"
                                class="mt-1 w-4 h-4 shrink-0 cursor-pointer"
                                prop:checked=move || selected_ids.get().contains(&node_uuid)
                                on:click=move |ev| {
                                    use leptos::ev::MouseEvent;
                                    let ev: MouseEvent = ev;
                                    ev.stop_propagation();
                                    selected_ids.update(|s| {
                                        if s.contains(&node_uuid) {
                                            s.remove(&node_uuid);
                                        } else {
                                            s.insert(node_uuid);
                                        }
                                    });
                                }
                            />
                        <div class="flex items-start justify-between gap-4 flex-1 min-w-0">
                            <div class="min-w-0 flex-1">

                                // ── Row 1: type icon · title · status icon ──────────
                                <div class="flex items-center gap-2">
                                    // Type icon — subtle, with tooltip
                                    <span
                                        class="material-symbols-outlined text-stone-400
                                               dark:text-stone-500 flex-shrink-0"
                                        style="font-size: 16px;"
                                        title=t_label
                                    >
                                        {t_icon}
                                    </span>

                                    // Title
                                    // A real button: the row was click-only, so the
                                    // keyboard couldn't open a node (#281). Its click
                                    // bubbles to the row's handler above.
                                    <button type="button"
                                        class="text-sm font-medium text-stone-900 text-left
                                               dark:text-stone-100 truncate cursor-pointer
                                               focus-visible:outline-2 focus-visible:outline-amber-500 rounded">
                                        {node.title.clone()}
                                    </button>

                                    // Status icon — semantic colour, with tooltip
                                    <span
                                        class="material-symbols-outlined flex-shrink-0"
                                        style=format!("font-size: 15px; {s_color}")
                                        title=s_label
                                    >
                                        {s_icon}
                                    </span>

                                    // Project status (#143)
                                    {project_status.map(|s| view! {
                                        <crate::components::project_status::ProjectStatusBadge status=s />
                                    })}
                                    // The declared state (S6a)
                                    {project_state.map(|s| view! {
                                        <crate::components::project_state::ProjectStateBadge state=s at=None />
                                    })}

                                    // Pin indicator
                                    {pinned.then(|| view! {
                                        <span
                                            class="material-symbols-outlined text-amber-500 dark:text-amber-400 flex-shrink-0"
                                            style="font-size: 13px;"
                                            title="Pinned"
                                        >
                                            "push_pin"
                                        </span>
                                    })}
                                </div>

                                // ── Row 2: tag pills + inline tag picker ─────────────
                                <div class="flex flex-wrap gap-1 mt-1.5 items-center">
                                    // Existing tag pills (clicking sets list-level tag filter).
                                    {tags.into_iter().map(|tag| {
                                        let tf    = tag.clone();
                                        let color = tag.color.clone();
                                        let name  = tag.name.clone();
                                        let tip   = format!("Filter: {name}");
                                        view! {
                                            <button
                                                class="px-2 py-0.5 text-xs rounded-full
                                                       text-white hover:opacity-80
                                                       transition-opacity whitespace-nowrap"
                                                style=format!("background-color: {color}")
                                                title=tip
                                                on:click=move |ev| {
                                                    ev.stop_propagation();
                                                    tag_filter.set(Some(tf.clone()));
                                                }
                                            >
                                                {name}
                                            </button>
                                        }
                                    }).collect::<Vec<_>>()}

                                    // ── Tag picker button + dropdown ─────────────────
                                    <div class="relative">
                                        <button
                                            class="flex items-center justify-center w-5 h-5 rounded-full
                                                   text-stone-300 dark:text-stone-600
                                                   hover:text-amber-500 dark:hover:text-amber-400
                                                   hover:bg-stone-100 dark:hover:bg-stone-800
                                                   transition-colors"
                                            title="Add or remove tags"
                                            on:click=move |ev| {
                                                ev.stop_propagation();
                                                show_picker.update(|v| *v = !*v);
                                            }
                                        >
                                            <span aria-hidden="true" class="material-symbols-outlined" style="font-size: 14px;">
                                                "label"
                                            </span>
                                        </button>

                                        {move || show_picker.get().then(|| {
                                            let all = available_tags.get_value();
                                            let current_ids: Vec<TagId> = node_tags_stored
                                                .get_value()
                                                .iter()
                                                .map(|t| t.id)
                                                .collect();
                                            view! {
                                                // Click-outside overlay — closes picker without navigating.
                                                <div
                                                    class="fixed inset-0 z-10"
                                                    on:click=move |ev: web_sys::MouseEvent| {
                                                        ev.stop_propagation();
                                                        show_picker.set(false);
                                                    }
                                                />
                                                // Dropdown panel
                                                <div class="absolute left-0 top-full mt-1 z-20 w-52
                                                    bg-white dark:bg-stone-900 rounded-xl shadow-xl
                                                    border border-stone-200 dark:border-stone-700
                                                    overflow-hidden">
                                                    {if all.is_empty() {
                                                        view! {
                                                            <div class="px-3 py-2 text-xs
                                                                text-stone-400 dark:text-stone-500">
                                                                "No tags defined"
                                                            </div>
                                                        }.into_any()
                                                    } else {
                                                        view! {
                                                            <div>
                                                                {all.into_iter().map(|tag| {
                                                                    let tag_id  = tag.id;
                                                                    let color   = tag.color.clone();
                                                                    let name    = tag.name.clone();
                                                                    let applied = current_ids.contains(&tag_id);
                                                                    let node_id = id;
                                                                    view! {
                                                                        <button
                                                                            class="w-full text-left px-3 py-1.5 text-xs
                                                                                flex items-center gap-2 transition-colors
                                                                                hover:bg-stone-50 dark:hover:bg-stone-800"
                                                                            on:click=move |ev| {
                                                                                ev.stop_propagation();
                                                                                show_picker.set(false);
                                                                                let r = refresh;
                                                                                wasm_bindgen_futures::spawn_local(async move {
                                                                                    let res = if applied {
                                                                                        crate::api::detach_tag(node_id, tag_id).await
                                                                                    } else {
                                                                                        crate::api::attach_tag(node_id, tag_id).await
                                                                                    };
                                                                                    if res.is_ok() {
                                                                                        r.update(|n| *n += 1);
                                                                                    }
                                                                                });
                                                                            }
                                                                        >
                                                                            // Colour swatch
                                                                            <span
                                                                                class="w-2 h-2 rounded-full flex-shrink-0"
                                                                                style=format!("background-color: {color}")
                                                                            />
                                                                            // Tag name
                                                                            <span class="flex-1 text-stone-700 dark:text-stone-300">
                                                                                {name}
                                                                            </span>
                                                                            // Checkmark if currently applied
                                                                            {applied.then(|| view! {
                                                                                <span
                                                                                    class="material-symbols-outlined
                                                                                        text-amber-500 dark:text-amber-400"
                                                                                    style="font-size: 14px;"
                                                                                >
                                                                                    "check"
                                                                                </span>
                                                                            })}
                                                                        </button>
                                                                    }
                                                                }).collect::<Vec<_>>()}
                                                            </div>
                                                        }.into_any()
                                                    }}
                                                </div>
                                            }
                                        })}
                                    </div>
                                </div>

                                // ── Row 3: body preview ──────────────────────────────
                                // Rendered, card-safe excerpt (#175): sanitised HTML
                                // with no links or images, so the row stays the
                                // only click target.
                                {node.body.as_deref().and_then(crate::markdown::render_excerpt).map(|html| view! {
                                    <div class="node-excerpt text-xs text-stone-500 dark:text-stone-400 mt-1 line-clamp-5"
                                         inner_html=html />
                                })}
                            </div>

                            // Right column: date + edge count badge
                            <div class="flex flex-col items-end gap-1 shrink-0 mt-0.5">
                                <span class="text-xs text-stone-400 dark:text-stone-500 whitespace-nowrap">
                                    {updated}
                                </span>
                                // Edge count badge — only shown when node has edges.
                                {(node.edge_count > 0).then(|| {
                                    let count = node.edge_count;
                                    view! {
                                        <span class="inline-flex items-center gap-0.5
                                                     text-xs text-stone-400 dark:text-stone-500"
                                              title=format!("{count} edge(s)")>
                                            <span class="material-symbols-outlined"
                                                  style="font-size: 12px;">
                                                "link"
                                            </span>
                                            {count}
                                        </span>
                                    }
                                })}
                            </div>
                        </div>
                        </div>
                    </li>
                }
            }).collect::<Vec<_>>()}
        </ul>
    }
}

// ── Project state filter (S6a) ──────────────────────────────────────────────────

/// "State: Any ▾" menu on the Projects page: the four declared states.
/// The server applies it, before paging (#257).
#[component]
fn ProjectStateFilter(selected: RwSignal<Option<ProjectState>>) -> impl IntoView {
    let open = RwSignal::new(false);
    let item_class = |active: bool| {
        let base = "w-full text-left px-3 py-2 text-xs flex items-center gap-2 transition-colors";
        if active {
            format!(
                "{base} bg-amber-50 dark:bg-amber-900/20 text-amber-700 dark:text-amber-400 font-medium"
            )
        } else {
            format!(
                "{base} text-stone-700 dark:text-stone-300 hover:bg-stone-50 dark:hover:bg-stone-800"
            )
        }
    };
    view! {
        <div class="relative ml-2" data-testid="project-state-filter">
            <button
                type="button"
                class=move || {
                    let base = "flex items-center gap-1 px-2.5 py-0.5 text-xs rounded-full font-medium transition-colors";
                    if selected.get().is_some() {
                        format!("{base} bg-ember text-white")
                    } else {
                        format!("{base} bg-stone-100 dark:bg-stone-800 text-stone-600 dark:text-stone-400 hover:bg-stone-200 dark:hover:bg-stone-700")
                    }
                }
                aria-haspopup="menu"
                aria-expanded=move || if open.get() { "true" } else { "false" }
                on:click=move |_| open.update(|v| *v = !*v)
            >
                {move || format!("State: {}", selected.get().map_or("Any", |s| s.label()))}
                <span class="material-symbols-outlined" style="font-size: 14px;" aria-hidden="true">"expand_more"</span>
            </button>
            {move || open.get().then(|| view! {
                <div class="fixed inset-0 z-10" on:click=move |_| open.set(false) />
                <div
                    class="absolute left-0 top-full mt-1 z-20 w-44
                        bg-white dark:bg-stone-900 rounded-xl shadow-xl
                        border border-stone-200 dark:border-stone-700 overflow-hidden"
                    role="menu"
                    aria-label="Project state"
                >
                    <button
                        type="button"
                        role="menuitem"
                        class=move || item_class(selected.get().is_none())
                        on:click=move |_| { selected.set(None); open.set(false); }
                    >
                        "Any"
                    </button>
                    {ProjectState::ALL.iter().copied().map(|state| view! {
                        <button
                            type="button"
                            role="menuitem"
                            class=move || item_class(selected.get() == Some(state))
                            on:click=move |_| { selected.set(Some(state)); open.set(false); }
                        >
                            <span class="material-symbols-outlined text-stone-400" style="font-size: 14px;" aria-hidden="true">
                                {crate::components::project_state::project_state_icon(state)}
                            </span>
                            {state.label()}
                        </button>
                    }).collect_view()}
                </div>
            })}
        </div>
    }
}

// ── Project status filter (#143) ───────────────────────────────────────────────

/// "Status: Any ▾" menu on the Projects page: the statuses the caller uses,
/// most used first, with their counts.
#[component]
fn ProjectStatusFilter(selected: RwSignal<Option<String>>) -> impl IntoView {
    let open = RwSignal::new(false);
    let statuses = LocalResource::new(crate::api::fetch_project_statuses);
    let item_class = |active: bool| {
        let base = "w-full text-left px-3 py-2 text-xs flex items-center gap-2 transition-colors";
        if active {
            format!(
                "{base} bg-amber-50 dark:bg-amber-900/20 text-amber-700 dark:text-amber-400 font-medium"
            )
        } else {
            format!(
                "{base} text-stone-700 dark:text-stone-300 hover:bg-stone-50 dark:hover:bg-stone-800"
            )
        }
    };
    view! {
        <div class="relative ml-2" data-testid="project-status-filter">
            <button
                type="button"
                class=move || {
                    let base = "flex items-center gap-1 px-2.5 py-0.5 text-xs rounded-full font-medium transition-colors";
                    if selected.get().is_some() {
                        format!("{base} bg-ember text-white")
                    } else {
                        format!("{base} bg-stone-100 dark:bg-stone-800 text-stone-600 dark:text-stone-400 hover:bg-stone-200 dark:hover:bg-stone-700")
                    }
                }
                aria-haspopup="menu"
                aria-expanded=move || if open.get() { "true" } else { "false" }
                on:click=move |_| open.update(|v| *v = !*v)
            >
                {move || format!("Project status: {}", selected.get().unwrap_or_else(|| "Any".into()))}
                <span class="material-symbols-outlined" style="font-size: 14px;" aria-hidden="true">"expand_more"</span>
            </button>
            {move || open.get().then(|| view! {
                <div class="fixed inset-0 z-10" on:click=move |_| open.set(false) />
                <div
                    class="absolute left-0 top-full mt-1 z-20 w-52 max-h-72 overflow-y-auto
                        bg-white dark:bg-stone-900 rounded-xl shadow-xl
                        border border-stone-200 dark:border-stone-700"
                    role="menu"
                    aria-label="Project status"
                >
                    <button
                        type="button"
                        role="menuitem"
                        class=move || item_class(selected.get().is_none())
                        on:click=move |_| { selected.set(None); open.set(false); }
                    >
                        "Any"
                    </button>
                    {move || statuses.get().and_then(Result::ok).unwrap_or_default().into_iter().map(|c| {
                        let value = c.status.clone();
                        let key = common::project_status::key(&c.status);
                        view! {
                            <button
                                type="button"
                                role="menuitem"
                                class=move || item_class(
                                    selected.get().is_some_and(|s| common::project_status::key(&s) == key)
                                )
                                on:click=move |_| { selected.set(Some(value.clone())); open.set(false); }
                            >
                                <span class="truncate flex-1">{c.status}</span>
                                <span class="text-stone-400">{c.count}</span>
                            </button>
                        }
                    }).collect_view()}
                </div>
            })}
        </div>
    }
}
