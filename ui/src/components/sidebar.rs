use leptos::prelude::*;
use leptos_router::hooks::use_navigate;

use crate::{
    auth::{AuthState, AuthStatus},
    components::{
        change_password_modal::ChangePasswordModal, favorites_section::FavoritesSection,
        layout::SidebarCollapsed, search_bar::SearchBar,
    },
};

// Icons of the global entries whose labels a node page reuses for its own
// sections. `NodeSection::icon` must differ from these, so the two don't read
// as the same control (#173; tested in `node_section`).
pub const TASKS_ICON: &str = "task_alt";
pub const NOTES_ICON: &str = "sticky_note_2";
pub const PEOPLE_ICON: &str = "group";
/// Companies (S10a): a briefcase, already in the font subset.
pub const COMPANIES_ICON: &str = "work";

#[component]
pub fn Sidebar(
    auth_state: AuthState,
    collapsed: SidebarCollapsed,
    on_nav: Callback<()>,
) -> impl IntoView {
    let navigate = StoredValue::new(use_navigate());
    let show_change_pw = RwSignal::new(false);

    let on_logout = move |_| {
        // Editor drafts (edit and create) hold node content; don't leave
        // them on the device after logout (#161). Logging out with a save
        // still pending loses that edit: confidentiality over convenience.
        crate::draft::clear_all_drafts();
        // Recent node titles and search queries go too.
        crate::draft::clear_device_history();
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(url) = crate::api::fetch_logout_url().await
                && let Some(window) = web_sys::window()
            {
                let _ = window.location().set_href(&url);
            }
        });
    };

    let node_type_filter = expect_context::<RwSignal<Option<String>>>();

    // Macro to reduce cloning boilerplate for each nav closure.
    // Each SidebarLink on_click needs its own clone of navigate + on_nav.
    macro_rules! nav {
        ($path:expr) => {{
            let n = navigate.get_value();
            move || {
                n($path, Default::default());
                on_nav.run(());
            }
        }};
    }

    view! {
        <nav class="flex-1 overflow-y-auto px-2 py-4 space-y-1">
            // Search — top of sidebar
            {move || {
                if collapsed.get() {
                    let n = navigate.get_value();
                    view! {
                        <SidebarLink
                            icon="search" label="Search"
                            on_click=move || n("/search", Default::default())
                            collapsed=collapsed
                        />
                    }.into_any()
                } else {
                    view! {
                        <div class="px-1 mb-1">
                            <SearchBar />
                        </div>
                    }.into_any()
                }
            }}
            <div class="border-t border-stone-200 dark:border-stone-700 my-3" />
            // ── Section 1: Daily workflow ──────────────────────────────────────
            // My Day (tabs Today / Captures / Calendar; it was "Tasks" until
            // 2026-12-27, owner decision) is one sidebar entry; the
            // view itself exposes the three via a tab bar for clearer IA.
            // (The morning-ritual /plan entry was removed in v2.6.1 — the
            // Kanban surface made it redundant.)
            // The caption marks these entries as app-wide: a node page has
            // its own Tasks / People sections (#173).
            {move || (!collapsed.get()).then(|| view! {
                <p class="px-3 mb-1 text-[10px] font-semibold uppercase tracking-widest
                           text-stone-400 dark:text-stone-500 select-none"
                    data-testid="sidebar-caption-workspace">
                    "Workspace"
                </p>
            })}
            <SidebarLink icon=TASKS_ICON       label="My Day"    on_click=nav!("/tasks/my-day") collapsed=collapsed />
            <SidebarLink icon=crate::components::review::REVIEW_ICON label="Review" on_click=nav!("/review") collapsed=collapsed />
            <SidebarLink icon=NOTES_ICON       label="Notes"     on_click=nav!("/notes")     collapsed=collapsed />
            <SidebarLink icon=PEOPLE_ICON      label="People"    on_click=nav!("/people")    collapsed=collapsed />
            <SidebarLink icon=COMPANIES_ICON   label="Companies" on_click=nav!("/companies") collapsed=collapsed />
            <SidebarLink icon=crate::components::events::EVENTS_ICON label="Events" on_click=nav!("/events") collapsed=collapsed />
            <SidebarLink icon="dashboard"      label="Dashboard" on_click=nav!("/dashboard") collapsed=collapsed />
            <SidebarLink icon="share"          label="Graph"     on_click=nav!("/graph")     collapsed=collapsed />
            <div class="border-t border-stone-200 dark:border-stone-700 my-3" />
            // ── Section 2: Knowledge base ──────────────────────────────────────
            <SidebarLink
                icon="segment" label="All Nodes"
                on_click={
                    let n = navigate.get_value();
                    move || { node_type_filter.set(None); n("/nodes", Default::default()); on_nav.run(()); }
                }
                collapsed=collapsed
            />
            // Type-specific sub-links (hidden when sidebar is collapsed)
            {move || {
                if collapsed.get() { return None; }
                Some(view! {
                    <div class="ml-3 border-l border-stone-200 dark:border-stone-700 pl-2 space-y-0.5">
                        <TypeFilterLink icon="description"  label="Articles"   value="article"   node_type_filter=node_type_filter on_nav=on_nav />
                        <TypeFilterLink icon="rocket_launch" label="Projects"  value="project"   node_type_filter=node_type_filter on_nav=on_nav />
                        <TypeFilterLink icon="category"     label="Areas"      value="area"      node_type_filter=node_type_filter on_nav=on_nav />
                        <TypeFilterLink icon="menu_book"    label="References" value="reference" node_type_filter=node_type_filter on_nav=on_nav />
                    </div>
                }.into_any())
            }}
            // Favorites — pinned nodes and external URLs
            <FavoritesSection collapsed=collapsed on_nav=on_nav />
            // Recent nodes — re-reads localStorage on every location change
            <RecentSection collapsed=collapsed on_nav=on_nav />
            <div class="border-t border-stone-200 dark:border-stone-700 my-3" />
            // ── Section 3: Content tools ───────────────────────────────────────
            <SidebarLink icon="label"        label="Tags"      on_click=nav!("/tags")      collapsed=collapsed />
            <SidebarLink icon="content_copy" label="Templates" on_click=nav!("/templates") collapsed=collapsed />
            <SidebarLink icon="webhook"      label="Webhooks"  on_click=nav!("/webhooks")  collapsed=collapsed />
            <SidebarLink icon=crate::components::vaults_view::VAULTS_ICON label="Vaults" on_click=nav!("/vaults") collapsed=collapsed />
            <SidebarLink icon="checklist"    label="Data health" on_click=nav!("/data-health") collapsed=collapsed />
            // ── Section 4: Admin (only visible to admins) ─────────────────────
            {move || {
                if let AuthStatus::Authenticated(ref u) = auth_state.get()
                    && u.is_admin()
                {
                    Some(view! {
                        <div>
                            <div class="border-t border-stone-200 dark:border-stone-700 my-3" />
                            <SidebarLink icon="group"          label="Users"       on_click=nav!("/admin/users")       collapsed=collapsed />
                            <SidebarLink icon="manage_accounts" label="Permissions" on_click=nav!("/admin/permissions") collapsed=collapsed />
                            <SidebarLink icon="backup"         label="Backup"      on_click=nav!("/admin/backup")      collapsed=collapsed />
                            <SidebarLink icon="speed"          label="Performance" on_click=nav!("/admin/performance") collapsed=collapsed />
                            <SidebarLink icon=crate::components::usage_view::USAGE_ICON label="Usage" on_click=nav!("/admin/usage") collapsed=collapsed />
                            <SidebarLink
                                icon="download"
                                label="Export ZIP"
                                on_click=move || crate::api::start_download("/api/export".to_string())
                                collapsed=collapsed
                            />
                        </div>
                    }.into_any())
                } else {
                    None
                }
            }}
        </nav>
        // User / logout section
        <div class="px-2 py-3 border-t border-stone-200 dark:border-stone-800">
            {move || {
                let is_collapsed = collapsed.get();
                if let AuthStatus::Authenticated(ref user) = auth_state.get() {
                    let name = user.name.clone()
                        .or_else(|| user.email.clone())
                        .unwrap_or_else(|| user.sub.clone());
                    if is_collapsed {
                        Some(view! {
                            <div class="flex flex-col gap-1">
                                <div class="flex justify-center text-stone-500 dark:text-stone-400">
                                    <crate::components::dark_mode_toggle::DarkModeToggle />
                                </div>
                                <button
                                    class="flex items-center justify-center w-full p-2 rounded-lg
                                        text-stone-500 hover:bg-stone-100 dark:hover:bg-stone-800
                                        dark:text-stone-400 cursor-pointer"
                                    title=format!("{name} — Change password")
                                    on:click=move |_| show_change_pw.set(true)
                                >
                                    <span aria-hidden="true" class="material-symbols-outlined">"lock_reset"</span>
                                </button>
                                <a href="/tokens"
                                    class="flex items-center justify-center w-full p-2 rounded-lg
                                        text-stone-500 hover:bg-stone-100 dark:hover:bg-stone-800
                                        dark:text-stone-400 cursor-pointer"
                                    title="API tokens"
                                    aria-label="API tokens"
                                >
                                    <span aria-hidden="true" class="material-symbols-outlined">"key"</span>
                                </a>
                                <button
                                    on:click=on_logout
                                    class="flex items-center justify-center w-full p-2 rounded-lg
                                        text-stone-500 hover:bg-stone-100 dark:hover:bg-stone-800
                                        dark:text-stone-400 cursor-pointer"
                                    title=format!("{name} — Logout")
                                >
                                    <span aria-hidden="true" class="material-symbols-outlined">"logout"</span>
                                </button>
                            </div>
                        }.into_any())
                    } else {
                        Some(view! {
                            <div class="space-y-1 px-1">
                                // The theme switch sits here, not in the
                                // header, which holds the bell (#437).
                                <div class="flex items-center justify-between gap-2">
                                    <span class="block text-xs text-stone-500 dark:text-stone-400 truncate">
                                        {name}
                                    </span>
                                    <span class="flex-shrink-0 text-stone-400 dark:text-stone-500">
                                        <crate::components::dark_mode_toggle::DarkModeToggle />
                                    </span>
                                </div>
                                <a href="/tokens"
                                    class="text-xs text-stone-400 hover:text-amber-500
                                           dark:hover:text-amber-400 flex items-center gap-1 transition-colors"
                                >
                                    <span class="material-symbols-outlined" style="font-size: 13px;" aria-hidden="true">
                                        "key"
                                    </span>
                                    "API tokens"
                                </a>
                                <div class="flex items-center justify-between">
                                    <button
                                        class="text-xs text-stone-400 hover:text-amber-500
                                               dark:hover:text-amber-400 cursor-pointer
                                               flex items-center gap-1 transition-colors"
                                        on:click=move |_| show_change_pw.set(true)
                                    >
                                        <span class="material-symbols-outlined" style="font-size: 13px;">
                                            "lock_reset"
                                        </span>
                                        "Change password"
                                    </button>
                                    <button
                                        class="inline-flex items-center justify-center gap-1 text-xs text-stone-400 hover:text-stone-600
                                               dark:hover:text-stone-300 cursor-pointer"
                                        on:click=on_logout
                                    >
                                        <span class="material-symbols-outlined" style="font-size: 13px;" aria-hidden="true">"logout"</span>
                                        "Logout"
                                    </button>
                                </div>
                            </div>
                        }.into_any())
                    }
                } else {
                    None
                }
            }}
        </div>

        // Change-password modal
        <ChangePasswordModal
            show=show_change_pw
            on_close=Callback::new(move |_| show_change_pw.set(false))
        />
    }
}

// ── Recent nodes ─────────────────────────────────────────────────────────────

#[component]
fn RecentSection(collapsed: SidebarCollapsed, on_nav: Callback<()>) -> impl IntoView {
    // The account's list (#422), kept by the page and updated by each visit.
    let recent = expect_context::<crate::recent::RecentList>().0;
    let navigate = StoredValue::new(use_navigate());

    move || {
        let entries = recent.get();

        if entries.is_empty() {
            return None;
        }

        let is_collapsed = collapsed.get();

        Some(
            view! {
                <div data-testid="recent-section">
                    {(!is_collapsed).then(|| view! {
                        <p class="px-3 mb-1 text-[10px] font-semibold uppercase tracking-widest
                                   text-stone-400 dark:text-stone-500 select-none">
                            "Recent"
                        </p>
                    })}
                    {entries.into_iter().map(|entry| {
                        let id = entry.id;
                        let title = entry.title.clone();
                        let icon = entry.icon.clone();
                        let label = entry.title.clone();
                        let n = navigate.get_value();
                        view! {
                            <button
                                class=move || {
                                    let base = "flex items-center w-full rounded-lg text-sm \
                                        text-stone-600 dark:text-stone-400 \
                                        hover:bg-stone-100 dark:hover:bg-stone-800 \
                                        hover:text-stone-800 dark:hover:text-stone-200 \
                                        transition-colors cursor-pointer py-1.5";
                                    if collapsed.get() {
                                        format!("{base} justify-center px-0")
                                    } else {
                                        format!("{base} px-3 gap-2")
                                    }
                                }
                                title=title.clone()
                                on:click=move |_| {
                                    n(&format!("/nodes/{id}"), Default::default());
                                    on_nav.run(());
                                }
                            >
                                <span class="material-symbols-outlined shrink-0
                                             text-stone-400 dark:text-stone-500"
                                      style="font-size: 16px;">
                                    {icon.clone()}
                                </span>
                                <span class="truncate text-xs"
                                      class:hidden=move || collapsed.get()>
                                    {label.clone()}
                                </span>
                            </button>
                        }
                    }).collect_view()}
                </div>
            }
            .into_any(),
        )
    }
}

// ── TypeFilterLink ────────────────────────────────────────────────────────────

#[component]
fn TypeFilterLink(
    icon: &'static str,
    label: &'static str,
    value: &'static str,
    node_type_filter: RwSignal<Option<String>>,
    on_nav: Callback<()>,
) -> impl IntoView {
    let navigate = StoredValue::new(use_navigate());
    // One click to a new node of this type (#111): the editor applies the
    // type's default template and focuses the title. Always visible but muted
    // (Tailwind `group-hover` is unreliable here — leptos.md).
    let new_label = format!("New {}", crate::components::node_meta::type_label(value));
    view! {
        <div class="flex items-center gap-0.5">
            <button
                class=move || {
                    let active = node_type_filter.get().as_deref() == Some(value);
                    let base = "flex-1 min-w-0 flex items-center gap-2 px-2 py-1.5 rounded-lg text-xs \
                                font-medium transition-colors cursor-pointer";
                    if active {
                        format!("{base} bg-amber-50 dark:bg-amber-900/20 \
                                 text-amber-700 dark:text-amber-400")
                    } else {
                        format!("{base} text-stone-600 dark:text-stone-400 \
                                 hover:bg-stone-100 dark:hover:bg-stone-800 \
                                 hover:text-stone-800 dark:hover:text-stone-200")
                    }
                }
                on:click=move |_| {
                    node_type_filter.set(Some(value.to_string()));
                    navigate.get_value()("/nodes", Default::default());
                    on_nav.run(());
                }
                title=label
            >
                <span class="material-symbols-outlined" style="font-size: 14px;">{icon}</span>
                {label}
            </button>
            <button
                type="button"
                class="flex-shrink-0 p-1 rounded-md text-stone-300 dark:text-stone-600 \
                       hover:text-amber-600 dark:hover:text-amber-400 \
                       hover:bg-stone-100 dark:hover:bg-stone-800 transition-colors cursor-pointer"
                title=new_label.clone()
                aria-label=new_label
                data-testid=format!("new-{value}")
                on:click=move |_| {
                    navigate.get_value()(&format!("/nodes/new?type={value}"), Default::default());
                    on_nav.run(());
                }
            >
                <span class="material-symbols-outlined" style="font-size: 14px;">"add"</span>
            </button>
        </div>
    }
}

// ── SidebarLink ───────────────────────────────────────────────────────────────

#[component]
fn SidebarLink(
    icon: &'static str,
    label: &'static str,
    #[prop(into)] on_click: Callback<()>,
    collapsed: SidebarCollapsed,
) -> impl IntoView {
    view! {
        <button
            class=move || {
                let base = "flex items-center w-full rounded-lg text-sm font-medium \
                    text-stone-700 dark:text-stone-300 hover:bg-stone-100 dark:hover:bg-stone-800 \
                    transition-colors cursor-pointer py-2";
                if collapsed.get() {
                    format!("{base} justify-center px-0")
                } else {
                    format!("{base} px-3 gap-3")
                }
            }
            title=label
            on:click=move |_| on_click.run(())
        >
            <span class="material-symbols-outlined text-stone-500 dark:text-stone-400">{icon}</span>
            <span
                class="truncate"
                class:hidden=move || collapsed.get()
            >
                {label}
            </span>
        </button>
    }
}
