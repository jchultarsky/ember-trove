use leptos::{ev, prelude::*};
use leptos_router::components::{Redirect, Route, Routes};
use leptos_router::hooks::{use_location, use_navigate, use_params_map};
use leptos_router::path;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

use crate::{
    app::{AppVersion, ShowCapture},
    auth::{AuthState, AuthStatus},
    components::{
        admin_view::AdminView,
        backup_view::BackupView,
        bulk_permissions_view::BulkPermissionsView,
        data_health_view::DataHealthView,
        graph_view::GraphView,
        modals::{
            command_palette::CommandPalette, create_node::CreateNodeModal,
            fast_capture::FastCaptureModal, help::HelpModal,
        },
        node_editor::NodeEditor,
        node_list::NodeList,
        node_view::NodeView,
        notes_view::NotesView,
        performance_view::PerformanceView,
        project_dashboard::ProjectDashboard,
        search_view::SearchView,
        sidebar::Sidebar,
        tag_manager::TagManager,
        tasks_view::{TasksTab, TasksView},
        templates_view::TemplatesView,
        toast::ToastOverlay,
        webhooks_view::WebhooksView,
    },
};
use common::id::NodeId;

/// Newtype around the `show_shortcuts` signal so the sidebar header
/// (and any future surface) can open the help modal via context, not
/// prop threading.  Keeps the legacy "shortcuts" name for the signal
/// itself since the keyboard reference is still tab #1.
#[derive(Clone, Copy)]
pub struct ShowHelp(pub RwSignal<bool>);

// ── Route param wrappers ─────────────────────────────────────────────────────

#[component]
fn NodeViewRoute() -> impl IntoView {
    let params = use_params_map();
    move || {
        let id = params.with(|p| p.get("id").and_then(|s| s.parse::<NodeId>().ok()));
        match id {
            Some(id) => view! { <NodeView id=id /> }.into_any(),
            None => view! { <p class="p-6 text-red-500">"Invalid node ID"</p> }.into_any(),
        }
    }
}

#[component]
fn PrepSheetRoute() -> impl IntoView {
    let params = use_params_map();
    move || {
        let id = params.with(|p| p.get("id").and_then(|s| s.parse::<NodeId>().ok()));
        match id {
            Some(id) => view! { <crate::components::prep_sheet::PrepSheet id=id /> }.into_any(),
            None => view! { <p class="p-6 text-red-500">"Invalid node ID"</p> }.into_any(),
        }
    }
}

#[component]
fn NodeEditRoute() -> impl IntoView {
    let params = use_params_map();
    move || {
        let id = params.with(|p| p.get("id").and_then(|s| s.parse::<NodeId>().ok()));
        match id {
            Some(id) => view! { <NodeEditor node=Some(id) /> }.into_any(),
            None => view! { <p class="p-6 text-red-500">"Invalid node ID"</p> }.into_any(),
        }
    }
}

/// Whether the sidebar should render in icon-only mode.
///
/// Read-only `Signal` so children cannot toggle it directly. The Layout owns
/// the underlying `RwSignal<bool>` (the user's desktop preference) and derives
/// this signal so it returns `false` at mobile breakpoints — the slide-in
/// drawer should always be fully expanded since it auto-hides on selection.
pub type SidebarCollapsed = Signal<bool>;

#[component]
pub fn Layout(auth_state: AuthState) -> impl IntoView {
    // #422: read the Recent list (seeding it once from this browser's old
    // list) when the person is known: `note_signed_in_subject` has run by
    // then, so the old list is theirs.
    {
        let recent = expect_context::<crate::recent::RecentList>();
        let notifications = expect_context::<crate::components::notifications::Notifications>();
        let loaded = StoredValue::new(false);
        Effect::new(move |_| {
            if matches!(auth_state.get(), AuthStatus::Authenticated(_)) && !loaded.get_value() {
                loaded.set_value(true);
                crate::recent::load(recent);
                // #417, part B: the reader's own vaults, for chips.
                crate::vault::load();
                // #433: the bell's list, then again every few minutes.
                notifications.load();
            }
        });
        let every = gloo_timers::callback::Interval::new(
            crate::components::notifications::REREAD_EVERY_MS,
            move || {
                if loaded.try_get_value().unwrap_or(false) {
                    notifications.load();
                }
            },
        );
        let every = StoredValue::new_local(Some(every));
        on_cleanup(move || {
            if let Some(i) = every.try_update_value(Option::take).flatten() {
                i.cancel();
            }
        });
    }
    // User-controlled collapse preference (only mutated by the desktop toggle).
    let collapsed_state: RwSignal<bool> = RwSignal::new(false);
    // Tracks whether the viewport is at the mobile breakpoint (`< md`, 768px).
    let is_mobile: RwSignal<bool> = RwSignal::new(false);

    if let Some(window) = web_sys::window()
        && let Ok(Some(mql)) = window.match_media("(max-width: 767px)")
    {
        is_mobile.set(mql.matches());
        let cb = Closure::wrap(Box::new(move |e: web_sys::MediaQueryListEvent| {
            is_mobile.set(e.matches());
        }) as Box<dyn FnMut(_)>);
        let _ = mql.add_event_listener_with_callback("change", cb.as_ref().unchecked_ref());
        // Leak the closure for the lifetime of the page; Layout lives the full session.
        cb.forget();
    }

    // Effective collapsed state passed to children: forced `false` on mobile.
    let collapsed: SidebarCollapsed =
        Signal::derive(move || !is_mobile.get() && collapsed_state.get());

    let mobile_open: RwSignal<bool> = RwSignal::new(false);
    let show_capture = expect_context::<ShowCapture>().0;

    let refresh = expect_context::<RwSignal<u32>>();

    let close_mobile = move || mobile_open.set(false);

    // ── Global keyboard shortcuts ──────────────────────────────────────────
    // Must live here (inside the Router) so use_navigate() is available.
    let navigate = use_navigate();
    let location = use_location();
    // A toast's Open (a converted capture, #234) asks for a page this way.
    {
        let navigate = navigate.clone();
        let nav = expect_context::<crate::app::NavRequest>().0;
        Effect::new(move |_| {
            if let Some(path) = nav.get() {
                nav.set(None);
                navigate(&path, Default::default());
            }
        });
    }
    // What another app shared, waiting for the capture box to open with it.
    let shared_prefill = RwSignal::new(None::<String>);
    // The home-screen "Quick capture" shortcut (manifest.json) opens
    // `/?capture=1`: open the capture box. A share arrives the same way with
    // its text in the fragment (`#shared=…`, sw.js): the box opens holding
    // it, and nothing is saved until Capture is pressed. A share that failed comes back as
    // `/?capture=failed&reason=…` (sw.js): say so. Either way drop the
    // marker, so a reload doesn't repeat it. Nothing read these before #234,
    // so the shortcut did nothing and a failed share was silent.
    {
        let navigate = navigate.clone();
        Effect::new(move |done: Option<()>| {
            if done.is_some() {
                return;
            }
            let (capture, reason) = location
                .query
                .with_untracked(|q| (q.get("capture"), q.get("reason")));
            let Some(capture) = capture else {
                return;
            };
            match capture.as_str() {
                "1" => {
                    // A share (`sw.js`) carries its text in the fragment.
                    shared_prefill.set(shared_text_from_fragment());
                    show_capture.set(true);
                }
                "failed" => crate::components::toast::push_toast(
                    crate::components::toast::ToastLevel::Error,
                    crate::components::format_helpers::share_failure(reason.as_deref()),
                ),
                _ => return,
            }
            navigate(
                &location.pathname.get_untracked(),
                leptos_router::NavigateOptions {
                    replace: true,
                    ..Default::default()
                },
            );
        });
    }
    let show_shortcuts = RwSignal::new(false);
    // v2.10.0 — surface the help-modal toggle as a context so the sidebar
    // header (and any other corner of the UI) can open it without
    // threading the signal through props.
    provide_context(ShowHelp(show_shortcuts));

    // v2.8.0 — Cmd-K command palette. Opened via Cmd+K / Ctrl+K (any
    // view) or `/` (repurposed from full-page navigation to /search).
    // The palette's "Create node titled '<query>'" action stamps the
    // pending title so the structured CreateNodeModal can pre-fill it.
    let show_palette: RwSignal<bool> = RwSignal::new(false);
    let palette_create_title: RwSignal<String> = RwSignal::new(String::new());
    let show_structured_from_palette: RwSignal<bool> = RwSignal::new(false);

    // Single global keydown dispatcher (Phase 1 of the keyboard-model work).
    // The six genuinely-global shortcuts are resolved by the shared registry
    // `common::keyboard::match_global` — the same `GLOBAL` table the help modal
    // renders, so docs and dispatch can't drift. The contextual `d` (duplicate,
    // node pages only) stays inline here; it joins the registry with the Phase
    // 2 `KeyboardScope` model. One owned listener with one `on_cleanup` (the
    // previous two both risked the disposed-signal leak; see leptos.md).
    let cascade_confirm =
        expect_context::<crate::components::modals::cascade_confirm::CascadeConfirm>();
    let merge_people = expect_context::<crate::components::modals::merge_people::MergePeople>();
    let handle = {
        let navigate = navigate.clone();
        window_event_listener(ev::keydown, move |ev: web_sys::KeyboardEvent| {
            use common::keyboard::GlobalAction::*;
            let key = ev.key();
            // An open cascade confirmation owns the keyboard, wherever
            // the focus is: Escape goes back from it (the panel handles
            // and stops its own; this is for a focus that fell outside),
            // and no shortcut acts on the page behind it.
            if cascade_confirm.is_open() {
                if key == "Escape" {
                    ev.prevent_default();
                    cascade_confirm.go_back();
                }
                return;
            }
            // The same for the merge dialog (S8c): it deletes a person.
            if merge_people.is_open() {
                if key == "Escape" {
                    ev.prevent_default();
                    merge_people.go_back();
                }
                return;
            }
            let cmd = ev.ctrl_key() || ev.meta_key();
            let editable = crate::keyboard::active_element_is_editable();
            // An exclusive overlay (palette or help) owns the keyboard: the
            // navigating shortcuts must not act *through* it. Other modals trap
            // focus, so the editable-guard already covers them; help doesn't
            // move focus into itself, which is the leak this closes.
            let overlay = show_palette.get_untracked() || show_shortcuts.get_untracked();

            if let Some(action) = common::keyboard::match_global(
                &key,
                cmd,
                ev.shift_key(),
                ev.alt_key(),
                editable,
                overlay,
            ) {
                crate::usage::did(common::usage::Action::Shortcut);
                match action {
                    TogglePalette => {
                        ev.prevent_default();
                        show_palette.update(|v| *v = !*v);
                    }
                    OpenPalette => {
                        // `/` opens the palette over the current view instead of
                        // navigating to the full-page `/search` (still reachable
                        // by URL / legacy redirect).
                        ev.prevent_default();
                        show_palette.set(true);
                    }
                    // A consumed shortcut must not also type: an overlay that
                    // focuses its input before the key's default action runs
                    // would receive the character (quick capture opened by
                    // `n` used to start with "n").
                    ToggleHelp => {
                        ev.prevent_default();
                        show_shortcuts.update(|v| *v = !*v);
                    }
                    QuickCapture => {
                        ev.prevent_default();
                        show_capture.set(true);
                    }
                    GoGraph => {
                        ev.prevent_default();
                        navigate("/graph", Default::default());
                    }
                    Escape => {
                        use common::keyboard::EscapeTarget;
                        match common::keyboard::escape_target(
                            show_palette.get_untracked(),
                            show_shortcuts.get_untracked(),
                            location.pathname.get_untracked().starts_with("/nodes"),
                        ) {
                            Some(EscapeTarget::ClosePalette) => {
                                ev.prevent_default();
                                show_palette.set(false);
                            }
                            Some(EscapeTarget::CloseHelp) => show_shortcuts.set(false),
                            Some(EscapeTarget::BackToNodes) => {
                                navigate("/nodes", Default::default())
                            }
                            None => {}
                        }
                    }
                }
                return;
            }

            // Contextual: `d` duplicates the open node (only on /nodes/<uuid>).
            // Same "plain key, not editing, no overlay" conditions as the
            // registry keys.
            if !cmd && !ev.alt_key() && !editable && !overlay && key == "d" {
                let path = location.pathname.get_untracked();
                let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
                if segs.len() == 2
                    && segs[0] == "nodes"
                    && let Ok(node_id) = segs[1].parse::<NodeId>()
                {
                    let nav = navigate.clone();
                    wasm_bindgen_futures::spawn_local(async move {
                        match crate::api::duplicate_node(node_id).await {
                            Ok(dup) => {
                                crate::components::toast::push_toast(
                                    crate::components::toast::ToastLevel::Success,
                                    "Node duplicated.",
                                );
                                refresh.update(|n| *n += 1);
                                nav(&format!("/nodes/{}", dup.id), Default::default());
                            }
                            Err(e) => crate::components::toast::push_toast(
                                crate::components::toast::ToastLevel::Error,
                                format!("Duplicate failed: {e}"),
                            ),
                        }
                    });
                }
            }
        })
    };
    on_cleanup(move || handle.remove());

    // ── Vault references (#417) ───────────────────────────────────────────
    // One listener for every chip on every page: a click, or Enter or Space
    // on a chip with the focus, copies the secret's name and opens its
    // vault (`crate::vault::activate`, which acts only on a chip a render
    // wrote).
    {
        let click = window_event_listener(ev::click, |ev: web_sys::MouseEvent| {
            if ev.button() == 0 {
                crate::vault::activate(&ev);
            }
        });
        let key = window_event_listener(ev::keydown, |ev: web_sys::KeyboardEvent| {
            crate::vault::activate_by_key(&ev);
        });
        on_cleanup(move || {
            click.remove();
            key.remove();
        });
    }

    // ── Anonymous usage counters (common::usage) ──────────────────────────
    // A page is counted by its route, never its path; counts go out once a
    // minute and when the page is hidden or left.
    {
        let location = use_location();
        Effect::new(move |_| crate::usage::visit(&location.pathname.get()));
        let every =
            gloo_timers::callback::Interval::new(crate::usage::SEND_EVERY_MS, crate::usage::send);
        let hidden = window_event_listener(leptos::ev::visibilitychange, |_| {
            let hidden = web_sys::window()
                .and_then(|w| w.document())
                .is_some_and(|d| d.hidden());
            if hidden {
                crate::usage::send_on_leave();
            }
        });
        let leaving =
            window_event_listener(leptos::ev::pagehide, |_| crate::usage::send_on_leave());
        let every = StoredValue::new_local(Some(every));
        on_cleanup(move || {
            hidden.remove();
            leaving.remove();
            if let Some(i) = every.try_update_value(Option::take).flatten() {
                i.cancel();
            }
        });
    }

    // ── SPA route-change a11y ──────────────────────────────────────────────
    // On navigation, update `document.title` and move focus to the <main>
    // region so screen readers announce the new view (standard SPA WCAG
    // guidance). The initial load is skipped so startup focus (e.g. the
    // capture box opened via a PWA shortcut) isn't disturbed.
    {
        let location = use_location();
        Effect::new(move |prev: Option<String>| {
            let path = location.pathname.get();
            if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
                doc.set_title(&format!("{} — Ember Trove", section_title(&path)));
                if prev.is_some()
                    && prev.as_deref() != Some(path.as_str())
                    && let Some(main) = doc.get_element_by_id("main-content")
                    && let Ok(el) = main.dyn_into::<web_sys::HtmlElement>()
                {
                    let _ = el.focus();
                }
            }
            path
        });
    }

    view! {
        <AuthGate auth_state=auth_state>
            <crate::components::update_banner::UpdateBanner />
            <div id="app-frame" class="flex flex-col md:flex-row h-screen overflow-hidden bg-stone-50 dark:bg-stone-950">

                // ── Mobile top bar ──────────────────────────────────────────────────────
                <header class="app-chrome md:hidden flex-shrink-0 flex items-center justify-between
                               px-4 py-3 border-b border-stone-200 dark:border-stone-800
                               bg-stone-50 dark:bg-stone-950 z-10">
                    <div class="flex items-center gap-2">
                        <div class="w-7 h-7 flex-shrink-0">
                            <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" class="w-full h-full">
                                <defs>
                                    <linearGradient id="flame-m" x1="0" y1="1" x2="0" y2="0">
                                        <stop offset="0%" stop-color="#f59e0b"/>
                                        <stop offset="50%" stop-color="#ef4444"/>
                                        <stop offset="100%" stop-color="#f97316"/>
                                    </linearGradient>
                                </defs>
                                <path d="M32 4 C24 16, 12 24, 12 38 C12 50, 20 60, 32 60 C44 60, 52 50, 52 38 C52 24, 40 16, 32 4Z"
                                    fill="url(#flame-m)" opacity="0.9"/>
                                <path d="M32 22 C28 30, 22 34, 22 42 C22 50, 26 54, 32 54 C38 54, 42 50, 42 42 C42 34, 36 30, 32 22Z"
                                    fill="#fbbf24" opacity="0.85"/>
                                <circle cx="32" cy="38" r="3" fill="#ffffff" opacity="0.9"/>
                            </svg>
                        </div>
                        <span class="font-display font-semibold text-stone-900 dark:text-stone-100 text-sm">
                            "Ember Trove"
                        </span>
                    </div>
                    <div class="flex items-center gap-1">
                    <crate::components::notifications::NotificationBell align_right=true test_id="notification-bell-mobile" />
                    <button
                        on:click=move |_| mobile_open.update(|o| *o = !*o)
                        class="p-2 rounded-lg text-stone-500 hover:bg-stone-100
                               dark:hover:bg-stone-800 dark:text-stone-400 cursor-pointer"
                        title="Toggle menu"
                    >
                        <span aria-hidden="true" class="material-symbols-outlined" style="font-size: 22px;">
                            {move || if mobile_open.get() { "close" } else { "menu" }}
                        </span>
                    </button>
                    </div>
                </header>

                // ── Mobile backdrop ────────────────────────────────────────────────────
                {move || mobile_open.get().then(|| view! {
                    <div
                        class="fixed inset-0 z-30 bg-black/40 md:hidden"
                        on:click=move |_| mobile_open.set(false)
                    />
                })}

                // ── Sidebar ────────────────────────────────────────────────────────────
                <aside
                    class=move || {
                        let base = "app-chrome flex flex-col border-r border-stone-200 dark:border-stone-800 \
                                    bg-stone-50 dark:bg-stone-950 transition-all duration-200";
                        let mobile = if mobile_open.get() {
                            "fixed inset-y-0 left-0 z-40 w-72 translate-x-0"
                        } else {
                            "fixed inset-y-0 left-0 z-40 w-72 -translate-x-full md:translate-x-0"
                        };
                        let desktop = if collapsed_state.get() {
                            "md:relative md:inset-auto md:w-16 md:flex-shrink-0 md:transform-none"
                        } else {
                            "md:relative md:inset-auto md:w-64 md:flex-shrink-0 md:transform-none"
                        };
                        format!("{base} {mobile} {desktop}")
                    }
                >
                    <SidebarHeader collapsed=collapsed />
                    <Sidebar auth_state=auth_state collapsed=collapsed on_nav=Callback::new(move |_| close_mobile()) />

                    <button
                        on:click=move |_| collapsed_state.update(|c| *c = !*c)
                        class="hidden md:flex absolute right-0 top-1/2 -translate-y-1/2 translate-x-1/2 z-20
                            w-5 h-5 rounded-full
                            bg-white dark:bg-stone-900
                            border border-stone-200 dark:border-stone-700
                            shadow-sm items-center justify-center
                            text-stone-400 hover:text-stone-600 dark:hover:text-stone-300
                            hover:border-stone-400 dark:hover:border-stone-500
                            hover:shadow-md transition-all cursor-pointer"
                        title=move || if collapsed_state.get() { "Expand sidebar" } else { "Collapse sidebar" }
                    >
                        <span aria-hidden="true"
                            class="material-symbols-outlined"
                            style="font-size: 14px; line-height: 1;"
                        >
                            {move || if collapsed_state.get() { "chevron_right" } else { "chevron_left" }}
                        </span>
                    </button>
                </aside>

                <main
                    id="main-content"
                    tabindex="-1"
                    class="flex-1 overflow-auto flex flex-col min-w-0 focus:outline-none"
                >
                    <Routes fallback=|| view! { <GoTo path="/tasks/my-day" /> }>
                        <Route path=path!("/")                 view=|| view! { <Redirect path="/tasks/my-day" /> } />
                        <Route path=path!("/tasks")            view=|| view! { <Redirect path="/tasks/my-day" /> } />
                        <Route path=path!("/tasks/my-day")     view=|| view! { <TasksView active=TasksTab::MyDay    /> } />
                        <Route path=path!("/tasks/captures")   view=|| view! { <TasksView active=TasksTab::Captures /> } />
                        <Route path=path!("/tasks/calendar")   view=|| view! { <TasksView active=TasksTab::Calendar /> } />
                        // Legacy URL redirects — preserve bookmarks, PWA shortcuts, and any
                        // external links dating back before the Tasks consolidation.
                        // The Inbox became Captures (S4c, #240). Installed service
                        // workers still send a share to `/tasks/inbox?captured=1`,
                        // so these two keep the query.
                        <Route path=path!("/tasks/inbox") view=|| view! { <GoTo path="/tasks/captures" keep_query=true /> } />
                        <Route path=path!("/inbox")     view=|| view! { <GoTo path="/tasks/captures" keep_query=true /> } />
                        <Route path=path!("/my-day")    view=|| view! { <Redirect path="/tasks/my-day"    /> } />
                        <Route path=path!("/calendar")  view=|| view! { <Redirect path="/tasks/calendar"  /> } />
                        <Route path=path!("/dashboard") view=ProjectDashboard />
                        <Route path=path!("/graph")     view=GraphView />
                        <Route path=path!("/search")    view=SearchView />
                        <Route path=path!("/nodes")     view=NodeList />
                        <Route path=path!("/nodes/new") view=|| view! { <NodeEditor node=None /> } />
                        <Route path=path!("/nodes/:id")      view=NodeViewRoute />
                        <Route path=path!("/nodes/:id/edit") view=NodeEditRoute />
                        <Route path=path!("/nodes/:id/prep") view=PrepSheetRoute />
                        <Route path=path!("/tags")           view=TagManager />
                        <Route path=path!("/notes")          view=NotesView />
                        <Route path=path!("/notes/trash")    view=crate::components::note_trash::NoteTrashView />
                        <Route path=path!("/people")         view=crate::components::people_view::PeopleView />
                        <Route path=path!("/people/:id")     view=crate::components::people_view::PersonRoute />
                        <Route path=path!("/companies")      view=crate::components::companies_view::CompaniesView />
                        <Route path=path!("/companies/:id")  view=crate::components::companies_view::CompanyRoute />
                        <Route path=path!("/events")         view=crate::components::events::EventsView />
                        <Route path=path!("/review")         view=crate::components::review::ReviewView />
                        <Route path=path!("/templates")      view=TemplatesView />
                        <Route path=path!("/data-health")    view=DataHealthView />
                        <Route path=path!("/vaults")         view=crate::components::vaults_view::VaultsView />
                                <Route path=path!("/webhooks")       view=WebhooksView />
                        // No admin index page: `/admin` opens Users (#246).
                        <Route path=path!("/admin")             view=|| view! { <GoTo path="/admin/users" /> } />
                        <Route path=path!("/admin/users")       view=AdminView />
                        <Route path=path!("/admin/permissions") view=BulkPermissionsView />
                        <Route path=path!("/admin/backup")      view=BackupView />
                        <Route path=path!("/admin/performance") view=PerformanceView />
                        <Route path=path!("/tokens")            view=crate::components::api_tokens_view::ApiTokensView />
                        <Route path=path!("/admin/usage")       view=crate::components::usage_view::UsageView />
                    </Routes>
                </main>
            </div>

            // Fast-capture modal — primary `n`-shortcut surface.  One
            // textarea, lands a capture on the Captures wall.  "More fields…" hands off
            // to the structured CreateNodeModal below, pre-filled with the
            // user's draft so nothing is lost.
            {
                let show_structured = RwSignal::new(false);
                let structured_prefill = RwSignal::new(String::new());
                view! {
                    <FastCaptureModal
                        show=show_capture.read_only()
                        prefill=shared_prefill
                        on_close=Callback::new(move |_| show_capture.set(false))
                        on_more_fields=Callback::new(move |draft: String| {
                            structured_prefill.set(draft);
                            show_capture.set(false);
                            show_structured.set(true);
                        })
                    />
                    <CreateNodeModal
                        show=show_structured.read_only()
                        on_close=Callback::new(move |_| show_structured.set(false))
                        initial_body=structured_prefill.read_only()
                    />
                }
            }

            // The confirmation before a cascade (S6b): one for the app.
            <crate::components::modals::cascade_confirm::CascadeConfirmModal />
            <crate::components::modals::merge_people::MergePeopleModal />
            <crate::components::modals::park_handover::ParkHandoverModal />

            // v2.10.0 — Help modal: Shortcuts / Concepts / Workflow tabs.
            // Triggered by `?` (kept the legacy `show_shortcuts` signal name
            // since it still gates the same modal — just a richer one now)
            // or by the (?) icon in SidebarHeader.
            <HelpModal
                show=show_shortcuts.read_only()
                on_close=Callback::new(move |_| show_shortcuts.set(false))
            />

            // v2.8.0 — Cmd-K command palette.  Repurposes `/` and adds
            // ⌘K / Ctrl-K.  "Create node" picks open the structured
            // modal pre-filled with the typed title.
            <CommandPalette
                show=show_palette.read_only()
                on_close=Callback::new(move |_| show_palette.set(false))
                on_create=Callback::new(move |title: String| {
                    palette_create_title.set(title);
                    show_structured_from_palette.set(true);
                })
            />
            <CreateNodeModal
                show=show_structured_from_palette.read_only()
                on_close=Callback::new(move |_| show_structured_from_palette.set(false))
                initial_title=palette_create_title.read_only()
            />

            // Toast notification overlay
            <ToastOverlay />
        </AuthGate>
    }
}

/// Sidebar header: banner icon + title + (?) help + the notifications bell.
///
/// The bell lives here in both sidebar states (#437): beside the search box
/// it took width from search. The theme switch moved to the sidebar's
/// footer to make room, so the title keeps its line.
#[component]
fn SidebarHeader(collapsed: SidebarCollapsed) -> impl IntoView {
    let app_version = expect_context::<AppVersion>();
    // v2.10.0 — discoverability for the `?` shortcut.  Optional via
    // use_context: any layout that doesn't provide ShowHelp just
    // doesn't render the button (no crash).
    let help_toggle: Option<ShowHelp> = use_context();
    view! {
        <div class="flex flex-wrap items-center border-b border-stone-200 dark:border-stone-800 px-3 py-4 gap-2">
            <div class="flex-shrink-0 w-8 h-8">
                <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" class="w-full h-full">
                    <defs>
                        <linearGradient id="flame" x1="0" y1="1" x2="0" y2="0">
                            <stop offset="0%" stop-color="#f59e0b"/>
                            <stop offset="50%" stop-color="#ef4444"/>
                            <stop offset="100%" stop-color="#f97316"/>
                        </linearGradient>
                    </defs>
                    <path d="M32 4 C24 16, 12 24, 12 38 C12 50, 20 60, 32 60 C44 60, 52 50, 52 38 C52 24, 40 16, 32 4Z"
                        fill="url(#flame)" opacity="0.9"/>
                    <path d="M32 22 C28 30, 22 34, 22 42 C22 50, 26 54, 32 54 C38 54, 42 50, 42 42 C42 34, 36 30, 32 22Z"
                        fill="#fbbf24" opacity="0.85"/>
                    <circle cx="32" cy="38" r="3" fill="#ffffff" opacity="0.9"/>
                    <circle cx="26" cy="45" r="2" fill="#ffffff" opacity="0.7"/>
                    <circle cx="38" cy="45" r="2" fill="#ffffff" opacity="0.7"/>
                    <line x1="32" y1="38" x2="26" y2="45" stroke="#ffffff" stroke-width="0.8" opacity="0.5"/>
                    <line x1="32" y1="38" x2="38" y2="45" stroke="#ffffff" stroke-width="0.8" opacity="0.5"/>
                    <line x1="26" y1="45" x2="38" y2="45" stroke="#ffffff" stroke-width="0.8" opacity="0.5"/>
                </svg>
            </div>
            <div
                class="flex-1 flex items-center justify-between min-w-0 overflow-hidden"
                class:hidden=move || collapsed.get()
            >
                // Title and version stacked vertically — keeps the title on
                // its own line so it never gets truncated by the (?) +
                // dark-mode icons on its right.  Version lives under the
                // title as a small footnote.
                <div class="flex flex-col min-w-0 leading-tight">
                    <span class="font-display font-semibold text-stone-900 dark:text-stone-100 truncate">
                        "Ember Trove"
                    </span>
                    {move || {
                        let v = app_version.0.get();
                        (!v.is_empty()).then(|| view! {
                            <span class="text-[10px] font-mono text-stone-400 dark:text-stone-500 select-none">
                                {format!("v{v}")}
                            </span>
                        })
                    }}
                </div>
                <div class="flex items-center gap-1">
                    {help_toggle.map(|h| view! {
                        <button
                            type="button"
                            class="flex-shrink-0 p-1 rounded text-stone-400 \
                                   hover:text-amber-600 dark:hover:text-amber-500 \
                                   hover:bg-stone-100 dark:hover:bg-stone-800 \
                                   transition-colors cursor-pointer"
                            title="Help (?)"
                            on:click=move |_| h.0.update(|v| *v = !*v)
                        >
                            <span aria-hidden="true" class="material-symbols-outlined" style="font-size:18px;">
                                "help_outline"
                            </span>
                        </button>
                    })}
                </div>
            </div>
            <crate::components::notifications::NotificationBell test_id="notification-bell" />
        </div>
    }
}

/// Human-readable section name for `document.title`, derived from the path.
fn section_title(path: &str) -> &'static str {
    if path.starts_with("/tasks/my-day") {
        "My Day"
    } else if path.starts_with("/tasks/captures") {
        "Captures"
    } else if path.starts_with("/tasks/calendar") {
        "Calendar"
    } else if path.starts_with("/dashboard") {
        "Dashboard"
    } else if path.starts_with("/graph") {
        "Graph"
    } else if path.starts_with("/search") {
        "Search"
    } else if path.starts_with("/notes") {
        "Notes"
    } else if path.starts_with("/people/") {
        "Person"
    } else if path.starts_with("/people") {
        "People"
    } else if path.starts_with("/companies/") {
        "Company"
    } else if path.starts_with("/companies") {
        "Companies"
    } else if path.starts_with("/events") {
        "Events"
    } else if path.starts_with("/review") {
        "Review"
    } else if path == "/nodes/new" {
        "New Node"
    } else if path.starts_with("/nodes/") && path.ends_with("/edit") {
        "Edit Node"
    } else if path.starts_with("/nodes/") {
        "Node"
    } else if path.starts_with("/nodes") {
        "All Nodes"
    } else if path.starts_with("/tags") {
        "Tags"
    } else if path.starts_with("/templates") {
        "Templates"
    } else if path.starts_with("/data-health") {
        "Data health"
    } else if path.starts_with("/webhooks") {
        "Webhooks"
    } else if path.starts_with("/vaults") {
        "Vaults"
    } else if path.starts_with("/admin") {
        "Admin"
    } else {
        "Ember Trove"
    }
}

/// Redirect to `path` once mounted (#246).
///
/// `<Redirect>` navigates while it renders. As the `<Routes>` fallback that
/// panics in leptos_router 0.8 (release WASM: `unreachable`), so every
/// unknown URL, `/admin` among them, froze on the AuthGate's bare
/// "Loading...". An `Effect` runs after the render, outside the router's
/// update, so the navigation is safe. Use this for the fallback and for
/// any new redirect route.
#[component]
fn GoTo(
    path: &'static str,
    /// Carry the current query string over (a renamed page whose old URL
    /// still receives markers such as `?captured=1`).
    #[prop(optional)]
    keep_query: bool,
) -> impl IntoView {
    let navigate = use_navigate();
    let search = use_location().search;
    // Replace, so Back doesn't return to the URL that redirects again.
    let options = leptos_router::NavigateOptions {
        replace: true,
        ..Default::default()
    };
    Effect::new(move |_| {
        let query = if keep_query {
            search.get_untracked()
        } else {
            String::new()
        };
        navigate(&with_query(path, &query), options.clone());
    });
}

/// The text of a share, from the URL fragment the service worker set
/// (`/?capture=1#shared=…`). A fragment never reaches the server or its
/// logs. `None` when there is none or it isn't a share.
fn shared_text_from_fragment() -> Option<String> {
    let hash = web_sys::window()?.location().hash().ok()?;
    let encoded = hash.strip_prefix(common::inbox::SHARED_FRAGMENT)?;
    let json = js_sys::decode_uri_component(encoded).ok()?.as_string()?;
    common::inbox::shared_capture_text(&json)
}

/// `path` with `query` (with or without its leading `?`) appended.
fn with_query(path: &str, query: &str) -> String {
    let query = query.trim_start_matches('?');
    if query.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{query}")
    }
}

/// Auth gate: spinner → login redirect → render app.
#[component]
fn AuthGate(auth_state: AuthState, children: ChildrenFn) -> impl IntoView {
    move || match auth_state.get() {
        AuthStatus::Loading => view! {
            <div class="flex items-center justify-center h-screen bg-stone-50 dark:bg-stone-950">
                <div class="text-stone-400 dark:text-stone-500 text-sm">"Loading..."</div>
            </div>
        }
        .into_any(),
        AuthStatus::Unauthenticated => {
            wasm_bindgen_futures::spawn_local(async {
                if let Ok(url) = crate::api::fetch_login_url().await
                    && let Some(window) = web_sys::window()
                {
                    let _ = window.location().set_href(&url);
                }
            });
            view! {
                <div class="flex items-center justify-center h-screen bg-stone-50 dark:bg-stone-950">
                    <div class="text-stone-400 dark:text-stone-500 text-sm">"Redirecting to login..."</div>
                </div>
            }.into_any()
        }
        AuthStatus::Authenticated(_) => {
            crate::perf::mark("et:auth");
            children().into_any()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_redirect_can_carry_the_query() {
        assert_eq!(with_query("/tasks/captures", ""), "/tasks/captures");
        assert_eq!(with_query("/tasks/captures", "?"), "/tasks/captures");
        assert_eq!(
            with_query("/tasks/captures", "?captured=1"),
            "/tasks/captures?captured=1"
        );
        assert_eq!(
            with_query("/tasks/captures", "a=1&b=2"),
            "/tasks/captures?a=1&b=2"
        );
    }

    #[test]
    fn the_captures_page_is_titled_captures() {
        assert_eq!(section_title("/tasks/captures"), "Captures");
        assert_eq!(section_title("/tasks/my-day"), "My Day");
    }
}
