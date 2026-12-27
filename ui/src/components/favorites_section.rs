use common::{
    favorite::{Favorite, FavoriteMove, move_favorite},
    id::FavoriteId,
};
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::{
    api::{delete_favorite, fetch_favorites, reorder_favorites},
    app::{FavoritesRefresh, storage_get, storage_set},
    components::{
        layout::SidebarCollapsed,
        modals::add_favorite::AddFavoriteModal,
        toast::{ToastLevel, push_toast},
    },
};
use leptos_router::hooks::use_navigate;

// localStorage keys for each sub-group's expand state.  Default false
// (collapsed) so the sidebar stays compact as the lists grow.
const LS_WEB_EXPANDED: &str = "et.fav.web.expanded";
const LS_NODES_EXPANDED: &str = "et.fav.nodes.expanded";

// Glyphs of the "Move to top / bottom" controls (#473). Named `*_ICON` so
// `scripts/refresh-icon-font.sh` puts them in the font subset.
const TO_TOP_ICON: &str = "vertical_align_top";
const TO_BOTTOM_ICON: &str = "vertical_align_bottom";

fn read_expanded(key: &str) -> bool {
    storage_get(key).as_deref() == Some("1")
}

fn write_expanded(key: &str, value: bool) {
    storage_set(key, if value { "1" } else { "0" });
}

/// Sidebar section that shows the user's pinned favorites split into two
/// sub-groups: external Web Links (sky accent) on top, internal Nodes (amber
/// accent) below.  Position: below search, above "All Nodes".
#[component]
pub fn FavoritesSection(collapsed: SidebarCollapsed, on_nav: Callback<()>) -> impl IntoView {
    let favorites: RwSignal<Vec<Favorite>> = RwSignal::new(vec![]);
    let show_modal = RwSignal::new(false);

    // Expand state for the two sub-groups — persisted per-user in
    // localStorage so each section remembers its own state across reloads.
    let web_expanded = RwSignal::new(read_expanded(LS_WEB_EXPANDED));
    let nodes_expanded = RwSignal::new(read_expanded(LS_NODES_EXPANDED));
    Effect::new(move |_| write_expanded(LS_WEB_EXPANDED, web_expanded.get()));
    Effect::new(move |_| write_expanded(LS_NODES_EXPANDED, nodes_expanded.get()));

    // Re-fetch whenever NodeView pins/unpins a node (FavoritesRefresh bumped).
    let fav_refresh = use_context::<FavoritesRefresh>().map(|fr| fr.0);
    Effect::new(move |_| {
        // Track the refresh counter so this effect re-runs on every bump.
        if let Some(r) = fav_refresh {
            let _ = r.get();
        }
        spawn_local(async move {
            if let Ok(favs) = fetch_favorites().await {
                favorites.set(favs);
            }
        });
    });

    let on_added = Callback::new(move |fav: Favorite| {
        favorites.update(|list| list.push(fav));
        // Bump FavoritesRefresh so any open NodeView re-fetches and syncs its pin button.
        if let Some(r) = fav_refresh {
            r.update(|n| *n += 1);
        }
    });

    let on_delete = Callback::new(move |id: FavoriteId| {
        favorites.update(|list| list.retain(|f| f.id != id));
        spawn_local(async move {
            if let Err(e) = delete_favorite(id).await {
                push_toast(ToastLevel::Error, format!("Failed to remove favorite: {e}"));
            }
        });
    });

    // Move an item within its type-group (#473: one place, or to the top or
    // bottom). The rule is `common::favorite::move_favorite`. The screen
    // changes at once; the whole list is sent one request at a time, the
    // latest last, so quick clicks can't land out of order, and a failed
    // send reads the list again so the screen never shows an unsaved order.
    let sending = StoredValue::new(false);
    let queued: StoredValue<Option<Vec<uuid::Uuid>>> = StoredValue::new(None);
    let on_move = Callback::new(move |(id, mv): (FavoriteId, FavoriteMove)| {
        let mut changed = false;
        favorites.update(|list| changed = move_favorite(list, id, mv));
        if !changed {
            return;
        }
        queued.set_value(Some(
            favorites.get_untracked().iter().map(|f| f.id.0).collect(),
        ));
        refocus(id, mv);
        if sending.get_value() {
            return;
        }
        sending.set_value(true);
        spawn_local(async move {
            while let Some(ids) = queued.try_update_value(Option::take).flatten() {
                let req = common::favorite::ReorderFavoritesRequest { ids };
                if let Err(e) = reorder_favorites(&req).await {
                    push_toast(ToastLevel::Error, format!("Reorder failed: {e}"));
                    queued.try_set_value(None);
                    if let Ok(favs) = fetch_favorites().await {
                        favorites.try_set(favs);
                    }
                    break;
                }
            }
            sending.try_set_value(false);
        });
    });

    view! {
        // ── Collapsed: single star icon that opens the add modal ──────────────
        {move || {
            if collapsed.get() {
                return view! {
                    <button
                        class="flex items-center justify-center w-full py-2 rounded-lg
                               text-stone-700 dark:text-stone-300 hover:bg-stone-100
                               dark:hover:bg-stone-800 transition-colors cursor-pointer"
                        title="Favorites"
                        on:click=move |_| show_modal.set(true)
                    >
                        <span aria-hidden="true" class="material-symbols-outlined text-stone-500 dark:text-stone-400">"star"</span>
                    </button>
                }.into_any();
            }

            // ── Expanded: split into Web Links + Nodes sub-groups ─────────────
            view! {
                <div>
                    // Section header
                    <div class="flex items-center justify-between px-3 mb-1">
                        <span class="text-xs font-semibold uppercase tracking-wider
                                     text-stone-500 dark:text-stone-400">
                            "Favorites"
                        </span>
                        <button
                            class="text-stone-400 hover:text-amber-500 dark:hover:text-amber-400
                                   transition-colors cursor-pointer"
                            title="Add favorite"
                            on:click=move |_| show_modal.set(true)
                        >
                            <span aria-hidden="true" class="material-symbols-outlined" style="font-size: 18px">"add"</span>
                        </button>
                    </div>

                    {move || {
                        let list = favorites.get();

                        if list.is_empty() {
                            return view! {
                                <p class="px-3 py-1 text-xs text-stone-400 dark:text-stone-500 italic">
                                    "No favorites yet"
                                </p>
                            }.into_any();
                        }

                        // Partition preserving original relative order.
                        let (web_favs, node_favs): (Vec<_>, Vec<_>) =
                            list.iter().cloned().partition(|f| f.url.is_some());

                        let has_web   = !web_favs.is_empty();
                        let has_nodes = !node_favs.is_empty();
                        let web_len   = web_favs.len();
                        let node_len  = node_favs.len();

                        view! {
                            // ── Web Links sub-group (collapsible) ──────────────
                            {has_web.then(|| {
                                let rows_data = web_favs.clone();
                                view! {
                                    <FavoriteSubheader
                                        icon="public"
                                        icon_class="material-symbols-outlined text-sky-400 dark:text-sky-500"
                                        label_class="text-[10px] font-semibold uppercase tracking-widest \
                                                     text-sky-500/60 dark:text-sky-400/50"
                                        label="Web Links"
                                        count=web_len
                                        expanded=web_expanded
                                    />
                                    {move || {
                                        if !web_expanded.get() { return None; }
                                        let rows = rows_data.clone().into_iter().enumerate().map(|(i, fav)| {
                                            let fav_id = fav.id;
                                            let label  = fav.label.clone();
                                            let url    = fav.url.clone();
                                            view! {
                                                <FavoriteRow
                                                    label=label
                                                    url=url
                                                    node_id=fav.node_id
                                                    fav_id=fav_id
                                                    is_first=i == 0
                                                    is_last=i + 1 == web_len
                                                    on_delete=on_delete
                                                    on_move=on_move
                                                    on_nav=on_nav
                                                />
                                            }
                                        }).collect_view();
                                        Some(rows)
                                    }}
                                }
                            })}

                            // Divider — only when both groups are non-empty
                            {(has_web && has_nodes).then(|| view! {
                                <div class="mx-3 my-1.5 border-t
                                            border-stone-200 dark:border-stone-700/60" />
                            })}

                            // ── Nodes sub-group (collapsible) ──────────────────
                            {has_nodes.then(|| {
                                let rows_data = node_favs.clone();
                                view! {
                                    <FavoriteSubheader
                                        icon="star"
                                        icon_class="material-symbols-outlined text-amber-400 dark:text-amber-500"
                                        label_class="text-[10px] font-semibold uppercase tracking-widest \
                                                     text-amber-500/60 dark:text-amber-400/50"
                                        label="Nodes"
                                        count=node_len
                                        expanded=nodes_expanded
                                    />
                                    {move || {
                                        if !nodes_expanded.get() { return None; }
                                        let rows = rows_data.clone().into_iter().enumerate().map(|(i, fav)| {
                                            let fav_id = fav.id;
                                            let label  = fav.label.clone();
                                            let url    = fav.url.clone();
                                            view! {
                                                <FavoriteRow
                                                    label=label
                                                    url=url
                                                    node_id=fav.node_id
                                                    fav_id=fav_id
                                                    is_first=i == 0
                                                    is_last=i + 1 == node_len
                                                    on_delete=on_delete
                                                    on_move=on_move
                                                    on_nav=on_nav
                                                />
                                            }
                                        }).collect_view();
                                        Some(rows)
                                    }}
                                }
                            })}
                        }.into_any()
                    }}
                </div>
            }.into_any()
        }}

        // Modal
        <AddFavoriteModal
            show=Signal::derive(move || show_modal.get())
            on_close=Callback::new(move |()| show_modal.set(false))
            on_added=on_added
        />
    }
}

/// Header row for a favorites sub-group.  Acts as a button that toggles the
/// `expanded` signal; shows a chevron indicator + item count so the section
/// is useful even when collapsed.
#[component]
fn FavoriteSubheader(
    icon: &'static str,
    icon_class: &'static str,
    label_class: &'static str,
    label: &'static str,
    count: usize,
    expanded: RwSignal<bool>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="w-full flex items-center gap-1.5 px-3 py-0.5 rounded-lg
                   hover:bg-stone-100 dark:hover:bg-stone-800 transition-colors
                   cursor-pointer text-left"
            aria-expanded=move || if expanded.get() { "true" } else { "false" }
            title=move || if expanded.get() {
                format!("Hide {label}")
            } else {
                format!("Show {label} ({count})")
            }
            on:click=move |_| expanded.update(|v| *v = !*v)
        >
            <span class="material-symbols-outlined text-stone-400 dark:text-stone-500 shrink-0"
                  style="font-size: 14px;">
                {move || if expanded.get() { "expand_more" } else { "chevron_right" }}
            </span>
            <span class=icon_class style="font-size: 12px;">{icon}</span>
            <span class=format!("{label_class} select-none")>{label}</span>
            <span class="ml-auto text-[10px] text-stone-400 dark:text-stone-500 tabular-nums select-none">
                {count}
            </span>
        </button>
    }
}

#[component]
#[allow(clippy::too_many_arguments)]
fn FavoriteRow(
    label: String,
    url: Option<String>,
    node_id: Option<common::id::NodeId>,
    fav_id: FavoriteId,
    is_first: bool,
    is_last: bool,
    on_delete: Callback<FavoriteId>,
    on_move: Callback<(FavoriteId, FavoriteMove)>,
    on_nav: Callback<()>,
) -> impl IntoView {
    let navigate = use_navigate();
    let label2 = label.clone();
    let url2 = url.clone();
    let is_url = url.is_some();

    let handle_click = move || {
        if let Some(nid) = node_id {
            navigate(&format!("/nodes/{nid}"), Default::default());
            on_nav.run(());
        } else if let Some(ref u) = url2
            && let Some(win) = web_sys::window()
        {
            // SECURITY: the site is told nothing of Trove (no Referer) and
            // gets no handle on this tab (`window.opener`), like every
            // other link out of the app.
            let _ = win.open_with_url_and_target_and_features(u, "_blank", "noopener,noreferrer");
        }
    };

    // Icon and accent colour differ by type.
    let (icon, icon_class) = if is_url {
        (
            "open_in_new",
            "material-symbols-outlined text-sky-400 dark:text-sky-500 shrink-0",
        )
    } else {
        (
            "star",
            "material-symbols-outlined text-amber-400 dark:text-amber-500 shrink-0",
        )
    };

    view! {
        <div class="group flex items-center gap-1 px-2 py-0.5 rounded-lg
                    hover:bg-stone-100 dark:hover:bg-stone-800 transition-colors"
             data-testid="favorite-row"
             data-favorite-id=fav_id.0.to_string()>
            <span class=icon_class style="font-size: 14px">{icon}</span>

            <button
                class="flex-1 text-left text-sm text-stone-700 dark:text-stone-300
                       truncate cursor-pointer py-1"
                data-favorite-open=""
                title=label.clone()
                on:click=move |_| handle_click()
            >
                {label2}
            </button>

            // Hover controls
            // Shown on hover and while the keyboard is in the row.
            <div class="hidden group-hover:flex group-focus-within:flex items-center gap-0.5 shrink-0">
                {move_button("Move to top", TO_TOP_ICON, is_first, on_move, fav_id, FavoriteMove::Top, &label)}
                {move_button("Move up", "keyboard_arrow_up", is_first, on_move, fav_id, FavoriteMove::Up, &label)}
                {move_button("Move down", "keyboard_arrow_down", is_last, on_move, fav_id, FavoriteMove::Down, &label)}
                {move_button("Move to bottom", TO_BOTTOM_ICON, is_last, on_move, fav_id, FavoriteMove::Bottom, &label)}
                <button
                    class="p-0.5 text-stone-400 hover:text-red-500 cursor-pointer"
                    title="Remove from Favorites"
                    aria-label=format!("Remove {label} from Favorites")
                    on:click=move |_| on_delete.run(fav_id)
                >
                    <span aria-hidden="true" class="material-symbols-outlined" style="font-size: 14px">"delete"</span>
                </button>
            </div>
        </div>
    }
}

/// One of a row's move controls (#473): an icon button whose `label` is its
/// tooltip and accessible name, disabled at the end of the group it points to.
fn move_button(
    label: &'static str,
    icon: &'static str,
    at_end: bool,
    on_move: Callback<(FavoriteId, FavoriteMove)>,
    fav_id: FavoriteId,
    mv: FavoriteMove,
    row: &str,
) -> impl IntoView + use<> {
    let name = format!("{label}: {row}");
    view! {
        <button
            type="button"
            class="p-0.5 text-stone-400 hover:text-stone-600 dark:hover:text-stone-300
                   cursor-pointer disabled:opacity-30 disabled:cursor-default"
            title=label
            aria-label=name
            data-move=move_key(mv)
            disabled=at_end
            on:click=move |_| on_move.run((fav_id, mv))
        >
            <span aria-hidden="true" class="material-symbols-outlined" style="font-size: 14px">
                {icon}
            </span>
        </button>
    }
}

/// A move's name in the markup (`data-move`), for `refocus` and the tests.
fn move_key(mv: FavoriteMove) -> &'static str {
    match mv {
        FavoriteMove::Top => "top",
        FavoriteMove::Up => "up",
        FavoriteMove::Down => "down",
        FavoriteMove::Bottom => "bottom",
    }
}

/// The list is drawn again after a move, which drops the keyboard. Put it
/// back on the same control of the moved row, or on the row's title when
/// that control is now disabled (the row reached the end of its group).
fn refocus(id: FavoriteId, mv: FavoriteMove) {
    let key = move_key(mv);
    request_animation_frame(move || {
        let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
            return;
        };
        let row = format!("[data-favorite-id=\"{}\"]", id.0);
        let focus = |sel: String| {
            doc.query_selector(&sel)
                .ok()
                .flatten()
                .and_then(|el| wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlElement>(el).ok())
                .is_some_and(|el| el.focus().is_ok())
        };
        if !focus(format!("{row} button[data-move=\"{key}\"]:not([disabled])")) {
            focus(format!("{row} [data-favorite-open]"));
        }
    });
}
