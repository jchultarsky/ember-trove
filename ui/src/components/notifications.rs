//! The bell (#433): a person's notifications for their own day.
//!
//! The list is the server's answer for `local_today()`, read when the app
//! starts, every [`REREAD_EVERY_MS`] and each time the panel opens. What it
//! holds, in what order, and what counts as unread are
//! `common::notification`'s: nothing is decided here. One
//! [`Notifications`] handle is shared by the bells on the page (the
//! sidebar's and the phone's top bar), so it is read once.

use common::notification::{Kind, Notification, NotificationList, Tier};
use leptos::prelude::*;

use crate::components::format_helpers::local_today;
use crate::components::icon_button::IconButton;
use crate::components::toast::{ToastLevel, push_toast};

/// How often the list is read again while the app is open.
pub const REREAD_EVERY_MS: u32 = 10 * 60 * 1000;

/// The list, as last read. Provided by `Layout`.
#[derive(Clone, Copy)]
pub struct Notifications {
    pub list: RwSignal<Option<NotificationList>>,
    pub failed: RwSignal<bool>,
}

impl Notifications {
    #[must_use]
    pub fn new() -> Self {
        Self {
            list: RwSignal::new(None),
            failed: RwSignal::new(false),
        }
    }

    /// Reads the list again. A failed read keeps what is on screen and says
    /// so in the panel.
    pub fn load(self) {
        leptos::task::spawn_local(async move {
            match crate::api::fetch_notifications(local_today()).await {
                Ok(list) => {
                    let _ = self.list.try_set(Some(list));
                    let _ = self.failed.try_set(false);
                }
                Err(_) => {
                    let _ = self.failed.try_set(true);
                }
            }
        });
    }

    fn unread(self) -> u32 {
        self.list.with(|l| l.as_ref().map_or(0, |l| l.unread))
    }

    /// Marks `keys` read (every item for `None`) and shows the answer.
    fn mark_read(self, keys: Option<Vec<String>>) {
        leptos::task::spawn_local(async move {
            match crate::api::mark_notifications_read(local_today(), keys).await {
                Ok(list) => {
                    let _ = self.list.try_set(Some(list));
                }
                Err(e) => push_toast(
                    ToastLevel::Error,
                    format!("Couldn't mark the notifications read: {e}"),
                ),
            }
        });
    }

    /// Takes one item off the list, at once, and back if the server refuses.
    fn dismiss(self, key: String) {
        let before = self.list.get_untracked();
        self.list.update(|l| {
            if let Some(l) = l {
                let was_unread = l.items.iter().any(|n| n.key == key && !n.read);
                l.items.retain(|n| n.key != key);
                if was_unread {
                    l.unread = l.unread.saturating_sub(1);
                }
            }
        });
        leptos::task::spawn_local(async move {
            if let Err(e) = crate::api::dismiss_notification(local_today(), key).await {
                let _ = self.list.try_set(before);
                push_toast(
                    ToastLevel::Error,
                    format!("Couldn't dismiss the notification: {e}"),
                );
            }
        });
    }
}

impl Default for Notifications {
    fn default() -> Self {
        Self::new()
    }
}

/// The icon an item is shown with.
fn notification_icon(kind: Kind) -> &'static str {
    match kind {
        Kind::TaskDue => "task_alt",
        Kind::Event => "event",
        Kind::Birthday => "cake",
        Kind::TokenExpiring => "key",
        Kind::DataHealth => "checklist",
        Kind::BackupOverdue => "backup",
        Kind::WeeklyReview => crate::components::review::REVIEW_ICON,
    }
}

/// Where the open panel is drawn: against the window, under the bell.
///
/// The panel is put at the end of `<body>` (a `Portal`) and placed with
/// `position: fixed` (#435). Drawn inside the sidebar it was cut to a strip
/// at the sidebar's edge: the sidebar's list scrolls (`overflow-y-auto`),
/// and that clips anything sticking out sideways too.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    top: f64,
    /// Distance from the window's left edge, or from its right edge when
    /// the panel opens leftwards.
    side: f64,
    align_right: bool,
}

/// The panel's width in CSS pixels (`w-80`), as the placement assumes it.
const PANEL_WIDTH: f64 = 320.0;
/// The space kept between the panel and the window's edges.
const MARGIN: f64 = 8.0;

impl Placement {
    /// Under the bell whose box is `(left, right, bottom)`, kept inside a
    /// window `width` wide.
    fn under(left: f64, right: f64, bottom: f64, width: f64, align_right: bool) -> Self {
        let panel = PANEL_WIDTH.min(width - 2.0 * MARGIN).max(0.0);
        let room = (width - panel - MARGIN).max(MARGIN);
        let side = if align_right {
            (width - right).clamp(MARGIN, room)
        } else {
            left.clamp(MARGIN, room)
        };
        Self {
            top: bottom + MARGIN,
            side,
            align_right,
        }
    }

    fn style(self) -> String {
        let edge = if self.align_right { "right" } else { "left" };
        format!("top: {}px; {edge}: {}px;", self.top, self.side)
    }
}

/// The bell and its panel. `align_right` opens the panel leftwards from a
/// bell at the right edge (the phone's top bar).
#[component]
pub fn NotificationBell(
    #[prop(optional)] align_right: bool,
    #[prop(into)] test_id: String,
) -> impl IntoView {
    let ctx = expect_context::<Notifications>();
    let open = RwSignal::new(false);
    let placement = RwSignal::new(None::<Placement>);
    let wrapper = NodeRef::<leptos::html::Div>::new();
    let button = NodeRef::<leptos::html::Button>::new();
    let panel = NodeRef::<leptos::html::Div>::new();

    let place = move || {
        let width = web_sys::window()
            .and_then(|w| w.inner_width().ok())
            .and_then(|v| v.as_f64())
            .unwrap_or(PANEL_WIDTH + 2.0 * MARGIN);
        button.get_untracked().map(|b| {
            let r = b.get_bounding_client_rect();
            Placement::under(r.left(), r.right(), r.bottom(), width, align_right)
        })
    };

    let close = move || {
        open.set(false);
        if let Some(b) = button.get_untracked() {
            let _ = b.focus();
        }
    };

    // A press anywhere outside the bell and its panel closes the panel.
    let outside = window_event_listener(leptos::ev::mousedown, move |ev| {
        use wasm_bindgen::JsCast;
        if !open.get_untracked() {
            return;
        }
        let inside = ev
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Node>().ok())
            .is_some_and(|t| {
                wrapper
                    .get_untracked()
                    .is_some_and(|w| w.contains(Some(&t)))
                    || panel.get_untracked().is_some_and(|p| p.contains(Some(&t)))
            });
        if !inside {
            open.set(false);
        }
    });
    // The panel is placed when it opens; a window that changes size would
    // leave it beside the bell, so it closes.
    let resized = window_event_listener(leptos::ev::resize, move |_| {
        if open.get_untracked() {
            open.set(false);
        }
    });
    on_cleanup(move || {
        outside.remove();
        resized.remove();
    });
    let on_escape = move |ev: leptos::ev::KeyboardEvent| {
        if ev.key() == "Escape" && open.get_untracked() {
            ev.stop_propagation();
            close();
        }
    };

    let label = move || match ctx.unread() {
        0 => "Notifications".to_string(),
        1 => "Notifications, 1 unread".to_string(),
        n => format!("Notifications, {n} unread"),
    };

    view! {
        <div class="relative flex-shrink-0" node_ref=wrapper on:keydown=on_escape>
            <button
                type="button"
                node_ref=button
                data-testid=test_id
                class="relative p-1 rounded text-stone-400 hover:text-amber-600 \
                       dark:hover:text-amber-500 hover:bg-stone-100 dark:hover:bg-stone-800 \
                       transition-colors cursor-pointer"
                title=label
                aria-label=label
                aria-haspopup="dialog"
                aria-expanded=move || if open.get() { "true" } else { "false" }
                on:click=move |_| {
                    let now = !open.get_untracked();
                    if now {
                        placement.set(place());
                        ctx.load();
                    }
                    open.set(now);
                }
            >
                <span aria-hidden="true" class="material-symbols-outlined" style="font-size: 20px;">
                    "notifications"
                </span>
                {move || {
                    let n = ctx.unread();
                    (n > 0).then(|| view! {
                        <span
                            aria-hidden="true"
                            data-testid="notification-count"
                            class="absolute -top-1 -right-1 min-w-4 h-4 px-1 rounded-full \
                                   bg-ember text-white text-[10px] font-semibold leading-4 text-center"
                        >
                            {if n > 99 { "99+".to_string() } else { n.to_string() }}
                        </span>
                    })
                }}
            </button>
            {move || open.get().then(|| view! {
                <leptos::portal::Portal>
                    <NotificationPanel
                        ctx=ctx
                        panel=panel
                        style=placement.get_untracked().map(Placement::style).unwrap_or_default()
                        on_keydown=Callback::new(on_escape)
                        on_leave=Callback::new(move |()| open.set(false))
                    />
                </leptos::portal::Portal>
            })}
        </div>
    }
}

#[component]
fn NotificationPanel(
    ctx: Notifications,
    panel: NodeRef<leptos::html::Div>,
    style: String,
    on_keydown: Callback<leptos::ev::KeyboardEvent>,
    on_leave: Callback<()>,
) -> impl IntoView {
    // The panel is at the end of the page, not after the bell: the keyboard
    // goes into it when it opens, or Tab from the bell would skip it.
    Effect::new(move |_| {
        if let Some(p) = panel.get() {
            let _ = p.focus();
        }
    });
    // A dismissed row takes its button with it: the keyboard goes back to
    // the panel, not to the page's shortcuts.
    let refocus = Callback::new(move |()| {
        if let Some(p) = panel.get_untracked() {
            let _ = p.focus();
        }
    });
    let class = "fixed z-50 w-80 max-w-[calc(100vw-1rem)] rounded-xl border \
                 border-stone-200 dark:border-stone-700 bg-white dark:bg-stone-900 shadow-lg \
                 outline-none";
    view! {
        <div role="dialog" aria-label="Notifications" data-testid="notification-panel" class=class
            style=style tabindex="-1" node_ref=panel
            on:keydown=move |ev| on_keydown.run(ev)>
            <div class="flex items-center justify-between gap-2 px-3 py-2 border-b \
                        border-stone-100 dark:border-stone-800">
                <h2 class="text-sm font-semibold text-stone-800 dark:text-stone-100">"Notifications"</h2>
                <button
                    type="button"
                    class="text-xs text-stone-500 hover:text-amber-700 dark:text-stone-400 \
                           dark:hover:text-amber-500 aria-disabled:opacity-50 cursor-pointer"
                    aria-disabled=move || if ctx.unread() == 0 { "true" } else { "false" }
                    on:click=move |_| {
                        if ctx.unread() > 0 {
                            ctx.mark_read(None);
                        }
                    }
                >
                    "Mark all as read"
                </button>
            </div>
            {move || ctx.failed.get().then(|| view! {
                <p role="alert" class="px-3 py-2 text-xs text-red-700 dark:text-red-400">
                    "Couldn't read your notifications. "
                    <button type="button" class="underline cursor-pointer" on:click=move |_| ctx.load()>
                        "Try again"
                    </button>
                </p>
            })}
            {move || match ctx.list.get() {
                None => (!ctx.failed.get()).then(|| view! {
                    <p class="px-3 py-4 text-sm text-stone-500 dark:text-stone-400">"Loading…"</p>
                }.into_any()),
                Some(list) if list.items.is_empty() => Some(view! {
                    <p data-testid="no-notifications"
                        class="px-3 py-4 text-sm text-stone-500 dark:text-stone-400">
                        "Nothing for today."
                    </p>
                }.into_any()),
                Some(list) => Some(view! {
                    <ul class="max-h-96 overflow-auto divide-y divide-stone-100 dark:divide-stone-800">
                        {list.items.into_iter().map(|n| view! {
                            <NotificationRow n=n ctx=ctx on_leave=on_leave on_removed=refocus />
                        }).collect_view()}
                    </ul>
                }.into_any()),
            }}
        </div>
    }
}

#[component]
fn NotificationRow(
    n: Notification,
    ctx: Notifications,
    on_leave: Callback<()>,
    on_removed: Callback<()>,
) -> impl IntoView {
    let act = n.tier == Tier::Act;
    let edge = if act {
        "border-l-2 border-ember"
    } else {
        "border-l-2 border-transparent"
    };
    let tone = if n.read {
        "text-stone-500 dark:text-stone-400"
    } else {
        "text-stone-900 dark:text-stone-100 font-medium"
    };
    let key = n.key.clone();
    let read = n.read;
    let dismiss_key = n.key.clone();
    let dismiss_label = format!("Dismiss {}", n.title);
    view! {
        <li
            data-testid="notification"
            data-kind=format!("{:?}", n.kind)
            data-tier=if act { "act" } else { "info" }
            data-read=if read { "true" } else { "false" }
            class=format!("flex items-start gap-2 px-3 py-2 {edge}")
        >
            <a
                href=n.link.clone()
                class="flex-1 min-w-0 flex items-start gap-2 rounded hover:bg-stone-50 \
                       dark:hover:bg-stone-800"
                on:click=move |_| {
                    if !read {
                        ctx.mark_read(Some(vec![key.clone()]));
                    }
                    on_leave.run(());
                }
            >
                <span aria-hidden="true" class="material-symbols-outlined text-stone-400 mt-0.5"
                    style="font-size: 18px;">
                    {notification_icon(n.kind)}
                </span>
                <span class="flex-1 min-w-0">
                    <span class=format!("block text-sm truncate {tone}")>{n.title.clone()}</span>
                    {n.detail.clone().map(|d| view! {
                        <span class="block text-xs text-stone-500 dark:text-stone-400 truncate">{d}</span>
                    })}
                    <span class="sr-only">
                        {if act { "To do today." } else { "For your information." }}
                        {if read { "" } else { " Unread." }}
                    </span>
                </span>
                {(!read).then(|| view! {
                    <span aria-hidden="true" class="mt-1.5 w-2 h-2 rounded-full bg-ember flex-shrink-0" />
                })}
            </a>
            <IconButton
                icon="close"
                label=dismiss_label
                on_click=Callback::new(move |()| {
                    ctx.dismiss(dismiss_key.clone());
                    on_removed.run(());
                })
            />
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_opens_under_the_bell_from_its_left_edge() {
        let p = Placement::under(200.0, 230.0, 60.0, 1280.0, false);
        assert_eq!(
            p,
            Placement {
                top: 68.0,
                side: 200.0,
                align_right: false
            }
        );
        assert_eq!(p.style(), "top: 68px; left: 200px;");
    }

    #[test]
    fn a_bell_near_the_right_edge_never_pushes_the_panel_off_the_window() {
        // Left-aligned from a bell 40px from the edge: moved in to fit.
        let p = Placement::under(1240.0, 1270.0, 60.0, 1280.0, false);
        assert_eq!(p.side, 1280.0 - PANEL_WIDTH - MARGIN);
        // The phone's top bar: opens leftwards from the bell's right edge.
        let p = Placement::under(330.0, 360.0, 48.0, 375.0, true);
        assert_eq!(
            p,
            Placement {
                top: 56.0,
                side: 15.0,
                align_right: true
            }
        );
        assert_eq!(p.style(), "top: 56px; right: 15px;");
    }

    #[test]
    fn a_window_narrower_than_the_panel_keeps_the_margin() {
        let p = Placement::under(2.0, 30.0, 40.0, 300.0, false);
        assert_eq!(p.side, MARGIN);
        let p = Placement::under(270.0, 299.0, 40.0, 300.0, true);
        assert_eq!(p.side, MARGIN);
    }
}
