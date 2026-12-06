/// Compact search bar in the sidebar header.
///
/// Writes to the shared `search_query` context signal so SearchView can read
/// the same value without a duplicate input. When already on the Search view
/// the live-results dropdown is suppressed — SearchView shows the full results.
/// Pressing Enter (or clicking "View all") navigates to the Search view.
use common::search::SearchResult;
use leptos::prelude::*;
use leptos_router::hooks::{use_location, use_navigate};

#[component]
pub fn SearchBar() -> impl IntoView {
    let navigate = use_navigate();
    let location = use_location();
    // Shared query — also read by SearchView.
    let search_query = expect_context::<RwSignal<String>>();

    let results: RwSignal<Vec<SearchResult>> = RwSignal::new(vec![]);
    // People matches (#147), from the owner-only /api/people.
    let people: RwSignal<Vec<common::person::Person>> = RwSignal::new(vec![]);
    let show_dropdown = RwSignal::new(false);
    // The query the shown results answer (#420): `None` until one has been
    // answered. While it differs from what is typed the list is dimmed, so
    // an older query's results don't read as this one's.
    let results_for: RwSignal<Option<String>> = RwSignal::new(None);
    // The node search failed: said, never shown as "No results".
    let failed = RwSignal::new(false);
    let loading = RwSignal::new(false);
    let debounce_version = RwSignal::new(0u32);

    // Debounced search: fires 300 ms after last keystroke.
    // Suppressed when already on the Search view.
    let trigger_search = move || {
        debounce_version.update(|v| *v += 1);
        let version = debounce_version.get_untracked();
        let q = search_query.get_untracked().trim().to_string();

        if q.chars().count() < 2 || location.pathname.get_untracked() == "/search" {
            results.set(vec![]);
            people.set(vec![]);
            results_for.set(None);
            failed.set(false);
            show_dropdown.set(false);
            loading.set(false);
            return;
        }

        loading.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            gloo_timers::future::TimeoutFuture::new(300).await;
            if debounce_version.get_untracked() != version {
                return;
            }
            // Re-check: user might have navigated to Search view during debounce.
            if location.pathname.get_untracked() == "/search" {
                loading.set(false);
                show_dropdown.set(false);
                return;
            }
            // One after the other: the ui crate has no `futures` for a join,
            // and the people query is a cheap indexed lookup.
            let nodes =
                crate::api::search_nodes(&q, false, None, None, &[], "or", None, None, None, 1, 6)
                    .await;
            let found = crate::api::search_people(&q, 3).await;
            if debounce_version.get_untracked() == version {
                failed.set(nodes.is_err());
                results.set(nodes.map(|r| r.results).unwrap_or_default());
                // People are a secondary read: a failure shows none.
                people.set(found.unwrap_or_default());
                results_for.set(Some(q));
                show_dropdown.set(true);
            }
            loading.set(false);
        });
    };

    // The query is global (shared with SearchView), so on any navigation that
    // doesn't land on /search, clear it — a stale term left in the header
    // reads as if it filters the node being viewed (#98 item 4). Navigating
    // *to* /search (Enter, "View all") keeps it for the results page.
    let pathname = location.pathname;
    Effect::new(move |prev: Option<String>| {
        let path = pathname.get();
        if prev.is_some_and(|p| p != path) && path != "/search" {
            search_query.set(String::new());
            results.set(vec![]);
            people.set(vec![]);
            results_for.set(None);
            failed.set(false);
            show_dropdown.set(false);
        }
        path
    });

    let on_input = move |ev: web_sys::Event| {
        search_query.set(event_target_value(&ev));
        trigger_search();
    };

    let on_keydown = {
        let navigate = navigate.clone();
        move |ev: web_sys::KeyboardEvent| {
            if ev.key() == "Enter" {
                ev.prevent_default();
                show_dropdown.set(false);
                navigate("/search", Default::default());
            } else if ev.key() == "Escape" {
                show_dropdown.set(false);
            }
        }
    };

    let on_blur = move |_| {
        wasm_bindgen_futures::spawn_local(async move {
            gloo_timers::future::TimeoutFuture::new(200).await;
            show_dropdown.set(false);
        });
    };

    let on_focus = move |_| {
        if location.pathname.get_untracked() != "/search" && results_for.get_untracked().is_some() {
            show_dropdown.set(true);
        }
    };

    view! {
        <div class="relative">
            <input
                type="search"
                class="w-full px-4 py-2 pl-10 text-sm bg-stone-100 dark:bg-stone-800
                    border border-transparent rounded-lg focus:outline-none
                    focus:ring-2 focus:ring-amber-500 dark:text-stone-100"
                placeholder="Search\u{2026} (Enter)"
                prop:value=move || search_query.get()
                on:input=on_input
                on:keydown=on_keydown
                on:blur=on_blur
                on:focus=on_focus
            />
            <span class="material-symbols-outlined absolute left-3 top-1/2 -translate-y-1/2
                text-stone-400 pointer-events-none text-lg">
                "search"
            </span>
            {move || loading.get().then_some(view! {
                <span class="absolute right-3 top-1/2 -translate-y-1/2
                    text-stone-400 text-xs animate-pulse">
                    "\u{2026}"
                </span>
            })}

            // Dropdown — only when NOT on Search view
            {move || {
                let visible = show_dropdown.get();
                let on_search_view = location.pathname.get() == "/search";
                let items = results.get();
                let found = people.get();
                let answered = results_for.get().filter(|_| visible && !on_search_view)?;
                let stale = search_query.get().trim() != answered;
                let none = items.is_empty() && found.is_empty();
                let fail = failed.get();
                Some(view! {
                    <div
                        class="absolute z-50 mt-1 w-full bg-white dark:bg-stone-900 border
                            border-stone-200 dark:border-stone-700 rounded-lg shadow-lg overflow-hidden"
                        class:opacity-60=stale
                        aria-busy=move || stale.to_string()
                        data-testid="search-bar-dropdown"
                    >
                        {fail.then(|| view! {
                            <p role="alert" data-testid="search-bar-failed"
                                class="px-3 py-2 text-sm text-stone-600 dark:text-stone-300">
                                "Search failed. Press Enter to try the full search."
                            </p>
                        })}
                        {(none && !fail).then(|| view! {
                            <p role="status" data-testid="search-bar-empty"
                                class="px-3 py-2 text-sm text-stone-500 dark:text-stone-400">
                                {format!("No results for \u{201c}{answered}\u{201d}")}
                            </p>
                        })}
                        {items.into_iter().map(|r| {
                            let node_id = r.node_id;
                            let navigate = navigate.clone();
                            view! {
                                <button
                                    class="w-full text-left px-3 py-2 text-sm hover:bg-stone-50
                                        dark:hover:bg-stone-800 transition-colors border-b
                                        border-stone-100 dark:border-stone-800 last:border-0"
                                    on:mousedown=move |ev| {
                                        ev.prevent_default();
                                        show_dropdown.set(false);
                                        navigate(&format!("/nodes/{node_id}"), Default::default());
                                    }
                                >
                                    <div class="font-medium text-stone-900 dark:text-stone-100 truncate">
                                        {r.title}
                                    </div>
                                    // Type + recency, not the slug (an opaque id; #107).
                                    <div class="text-xs text-stone-400 truncate">
                                        {crate::components::node_meta::type_label(&r.node_type)}
                                        {r.updated_at.as_ref().map(|u| format!(
                                            " \u{00b7} Updated {}",
                                            crate::components::format_helpers::format_relative_short(u)
                                        ))}
                                    </div>
                                </button>
                            }
                        }).collect::<Vec<_>>()}
                        {found.into_iter().map(|p| {
                            let id = p.id;
                            let navigate = navigate.clone();
                            view! {
                                <button
                                    class="w-full text-left px-3 py-2 text-sm hover:bg-stone-50
                                        dark:hover:bg-stone-800 transition-colors border-b
                                        border-stone-100 dark:border-stone-800 flex items-center gap-2"
                                    data-testid="search-bar-person"
                                    on:mousedown=move |ev| {
                                        ev.prevent_default();
                                        show_dropdown.set(false);
                                        navigate(&format!("/people/{id}"), Default::default());
                                    }
                                >
                                    <span class="material-symbols-outlined text-stone-400" style="font-size:16px;" aria-hidden="true">"person"</span>
                                    <span class="min-w-0">
                                        <span class="block font-medium text-stone-900 dark:text-stone-100 truncate">{p.display_name}</span>
                                        <span class="block text-xs text-stone-400 truncate">
                                            {p.company.map(|c| format!("Person \u{00b7} {c}")).unwrap_or_else(|| "Person".into())}
                                        </span>
                                    </span>
                                </button>
                            }
                        }).collect::<Vec<_>>()}
                        <button
                            class="w-full text-center px-3 py-2 text-xs text-amber-600
                                dark:text-amber-400 hover:bg-stone-50 dark:hover:bg-stone-800
                                transition-colors font-medium"
                            on:mousedown={
                                let navigate = navigate.clone();
                                move |ev| {
                                    ev.prevent_default();
                                    show_dropdown.set(false);
                                    navigate("/search", Default::default());
                                }
                            }
                        >
                            {if none { "Open Search \u{2192}" } else { "View all results \u{2192}" }}
                        </button>
                    </div>
                })
            }}
        </div>
    }
}
