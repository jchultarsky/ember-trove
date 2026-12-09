//! The question before a project is parked (#443, readiness slice 1):
//! "What will you need to know when this wakes up?"
//!
//! The answer is the project's Brief (owner decision, 2026-12-08): the
//! dialog shows the Brief editor filled with the current Brief. "Park"
//! saves it when something was typed, then parks; "Park without changing
//! the Brief" only parks. The Brief is saved first and the state second,
//! so a park that fails leaves the words saved and says the project is
//! not parked ("save the copy first", leptos.md).
//!
//! One dialog for the whole app, mounted in `Layout`, opened with [`ask`]
//! by `project_state::declare` whenever a project is parked: the state
//! chip, a dashboard card's Park button and the quiet review all go
//! through it. Parking several at once (the review's bulk park,
//! `quiet_review.rs`) does not ask: it says so before it starts.

use std::sync::Arc;

use common::id::NodeId;
use common::node::Node;
use common::project_state::ProjectState;
use common::when::Timestamp;
use leptos::prelude::*;

use super::ModalShell;
use crate::components::load_error::LoadError;
use crate::components::node_brief::{BriefEditor, BriefForm, Done};
use crate::components::toast::{ToastLevel, push_toast};

/// One park to ask about.
#[derive(Clone)]
pub struct ParkRequest {
    pub node_id: NodeId,
    /// Run with the saved node once it is parked.
    pub on_saved: Arc<dyn Fn(Node) + Send + Sync>,
    /// Run when the question ends with the project not parked: the person
    /// went back, or the park failed (said in a toast).
    pub on_back: Arc<dyn Fn() + Send + Sync>,
}

/// The app's one park dialog, in context for `Layout`.
#[derive(Clone, Copy)]
pub struct ParkHandover {
    request: RwSignal<Option<ParkRequest>>,
}

thread_local! {
    /// The app's one [`ParkHandover`], for `declare`, which may be called
    /// where there is no context.
    static GLOBAL: std::cell::Cell<Option<ParkHandover>> =
        const { std::cell::Cell::new(None) };
}

impl ParkHandover {
    /// Made once, at the app root.
    pub fn new() -> Self {
        let state = Self {
            request: RwSignal::new(None),
        };
        GLOBAL.with(|g| g.set(Some(state)));
        state
    }
}

/// Open the dialog for `request`. Returns whether it was opened: not when
/// another park is being asked about, while another dialog that changes a
/// project or a person is on screen, or when there is no dialog. The
/// caller then parks without asking.
pub fn ask(request: ParkRequest) -> bool {
    let Some(dialog) = GLOBAL.with(std::cell::Cell::get) else {
        return false;
    };
    if dialog.request.try_with_untracked(Option::is_some) != Some(false)
        || super::cascade_confirm::on_screen()
        || super::merge_people::on_screen()
    {
        return false;
    }
    dialog.request.try_set(Some(request)).is_none()
}

/// The dialog. Mounted once, in `Layout`.
#[component]
pub fn ParkHandoverModal() -> impl IntoView {
    let dialog = expect_context::<ParkHandover>();
    let show = Signal::derive(move || dialog.request.with(Option::is_some));
    let node = Memo::new(move |_| dialog.request.with(|r| r.as_ref().map(|r| r.node_id)));

    // Ends the question with the project not parked.
    let back = move || {
        if let Some(asked) = dialog.request.try_update(Option::take).flatten() {
            (asked.on_back)();
        }
    };
    // Parks the project, then ends the question. The Brief, if it was
    // saved, stays saved whatever happens here.
    let park = move |brief_saved: bool| {
        let Some(asked) = dialog.request.get_untracked() else {
            return;
        };
        wasm_bindgen_futures::spawn_local(async move {
            let parked =
                crate::api::declare_project_state(asked.node_id, ProjectState::Parked, None).await;
            // Whatever the answer, this question is over.
            dialog.request.try_set(None);
            match parked {
                Ok(saved) => {
                    let said = if brief_saved {
                        "Parked, with the Brief as its handover"
                    } else {
                        "Parked"
                    };
                    push_toast(ToastLevel::Success, said);
                    (asked.on_saved)(saved);
                }
                Err(e) => {
                    let said = if brief_saved {
                        format!("The Brief is saved, but the project is not parked: {e}")
                    } else {
                        format!("Couldn\u{2019}t park the project: {e}")
                    };
                    push_toast(ToastLevel::Error, said);
                    (asked.on_back)();
                }
            }
        });
    };

    view! {
        <ModalShell
            show=show
            on_close=Callback::new(move |()| back())
            label="Park this project"
            panel_class="w-full max-w-xl p-5"
        >
            <div data-testid="park-dialog">
                <h2 class="font-display text-lg text-stone-900 dark:text-stone-100">
                    "Park this project"
                </h2>
                <p class="mt-1 mb-4 text-sm text-stone-600 dark:text-stone-300">
                    "What will you need to know when this wakes up? The Brief is what the \
                     project\u{2019}s page shows first."
                </p>
                {move || node.get().map(|node_id| view! {
                    <ParkBrief node_id=node_id
                        on_park=Callback::new(park)
                        on_cancel=Callback::new(move |()| back()) />
                })}
            </div>
        </ModalShell>
    }
}

/// The Brief, read for the project being parked, and its editor.
#[component]
fn ParkBrief(node_id: NodeId, on_park: Callback<bool>, on_cancel: Callback<()>) -> impl IntoView {
    let reread = RwSignal::new(0u32);
    let brief = LocalResource::new(move || {
        reread.track();
        crate::api::fetch_brief(node_id)
    });
    let form = BriefForm::new();
    // Loaded into the form once per read, so typing is never overwritten.
    let loaded_for = RwSignal::new(None::<u32>);
    Effect::new(move |_| {
        if let Some(Ok(current)) = brief.get() {
            let read = reread.get_untracked();
            if loaded_for.get_untracked() != Some(read) {
                form.load(current.as_ref());
                loaded_for.set(Some(read));
            }
        }
    });
    let ready = move || loaded_for.get().is_some();
    // The editor saved the Brief, or found nothing typed and saved
    // nothing (the same rule says which): park now.
    // Once a park is on its way the editor leaves: a second press must not
    // save or park again.
    let parking = RwSignal::new(false);
    let start = move |brief_saved: bool| {
        if !parking.get_untracked() {
            parking.set(true);
            on_park.run(brief_saved);
        }
    };
    let on_done = Callback::new(move |_: Done| start(!form.unchanged()));
    view! {
        {move || match brief.get() {
            _ if parking.get() => view! {
                <p class="text-sm text-stone-500 dark:text-stone-400" role="status">"Parking\u{2026}"</p>
            }.into_any(),
            None => view! {
                <p class="text-sm text-stone-400">"Loading the Brief\u{2026}"</p>
            }.into_any(),
            Some(Err(_)) => view! {
                <div class="space-y-3">
                    <LoadError what="the brief"
                        on_retry=Callback::new(move |()| reread.update(|n| *n += 1)) />
                    <div class="flex justify-end gap-2">
                        <button type="button" class="px-3 py-1.5 text-sm text-stone-600 dark:text-stone-300"
                            on:click=move |_| on_cancel.run(())>
                            "Cancel"
                        </button>
                        <button type="button" data-testid="park-without-note"
                            class="px-3 py-1.5 rounded-lg bg-ember text-white text-sm"
                            on:click=move |_| start(false)>
                            "Park without changing the Brief"
                        </button>
                    </div>
                </div>
            }.into_any(),
            Some(Ok(_)) if ready() => view! {
                <BriefEditor node_id=node_id form=form
                    status_move=StoredValue::new(None)
                    body_version=Timestamp::now()
                    on_done=on_done
                    on_cancel=on_cancel
                    park_without=Callback::new(move |()| start(false)) />
            }.into_any(),
            Some(Ok(_)) => view! { <span></span> }.into_any(),
        }}
    }
}
