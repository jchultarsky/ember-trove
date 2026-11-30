//! Companies (S10a, #368; ONTOLOGY §8): the registry (`/companies`), a
//! company's page (`/companies/:id`) and the one editor both use.
//!
//! A company is its owner's alone: the API only ever returns the caller's
//! own, so nothing here filters by account. Names, contact values and key
//! links render as text and as links the API has checked; the body is
//! Markdown through `render_markdown_plain`, which sanitizes it.
//!
//! Nothing typed here travels in a query string: the list is filtered in
//! the page (`CompanySummary::matches`), and the domain check posts.

use chrono::{DateTime, Utc};
use common::company::{
    Company, CompanyInput, CompanyRef, CompanySummary, KeyLink, ViewedCompany, domain_key,
    normalize,
};
use common::form_draft::{CompanyForm, CompanyFormDraft, FormRecovery};
use common::id::CompanyId;
use common::node_link::{is_web_url, with_web_scheme};
use common::person::ContactPoint;
use leptos::prelude::*;
use leptos_router::hooks::{use_navigate, use_params_map};

use crate::components::company_accounts::CompanyAccountsSection;
use crate::components::company_links::{CompanyPeople, LineSuggestions};
use crate::components::empty_state::EmptyState;
use crate::components::icon_button::{IconButton, IconButtonVariant};
use crate::components::load_error::LoadError;
use crate::components::modals::delete_confirm::{DeleteConfirmModal, DeleteDetails};
use crate::components::modals::{ModalPlacement, ModalShell};
use crate::components::page_header::PageHeader;
use crate::components::people_view::{
    ContactAction, ContactKind, ContactListEditor, HINT_CLASS, INPUT_CLASS, LABEL_CLASS,
};
use crate::components::sidebar::COMPANIES_ICON;
use crate::components::toast::{ToastLevel, push_toast, push_undo_toast};
use crate::error::UiError;
use crate::markdown::render_markdown_plain;

/// A link in running text.
const LINK_CLASS: &str = "text-amber-700 dark:text-amber-400 hover:underline";

/// What the editor sends for what was typed: a website or a key link
/// typed without a scheme (`acme.example`) gets `https://`, as the node
/// link forms do. The API's rule then has something to accept, and
/// refuses anything that is still not a web address.
fn for_sending(mut input: CompanyInput) -> CompanyInput {
    fn schemed(typed: &str) -> String {
        let typed = typed.trim();
        if typed.is_empty() {
            String::new()
        } else {
            with_web_scheme(typed)
        }
    }
    input.website = input.website.map(|w| schemed(&w)).filter(|w| !w.is_empty());
    for link in &mut input.key_links {
        link.url = schemed(&link.url);
    }
    input
}

/// What a save of a saved company is told when the API refuses it because
/// the company is no longer as this page read it (412), or is no longer
/// there (`gone`, 404). `kept`: what was typed is stored on this device.
/// It promises a kept draft only when one was stored.
fn stale_save_message(gone: bool, kept: bool) -> String {
    let what = if gone {
        "Not saved. This company is no longer in your registry."
    } else {
        "Not saved. This company was changed somewhere else since this page read it."
    };
    let then = match (gone, kept) {
        (true, _) => " Go back to Companies to look for it.",
        (false, true) => {
            " Reload the page to see it as it is now: what you typed is kept on this device \
             and is offered again after the reload. Cancel discards it."
        }
        (false, false) => " Reload the page to see it as it is now.",
    };
    format!("{what}{then}")
}

/// The notice over a dialog the app reopened from its draft.
fn recovery_message(changed: bool) -> &'static str {
    if changed {
        "This device kept what you\u{2019}d typed here. The company has been changed since: \
         what you had not changed is shown as it is now, and what you changed is as you \
         typed it. Check the lists and the text before you save."
    } else {
        "This device kept what you\u{2019}d typed here."
    }
}

/// The line under a company's name in the list: its industry and the
/// host of its website.
fn card_subtitle(c: &CompanySummary) -> String {
    [c.industry.clone(), c.host()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

/// A validation message in the API's own words, as a sentence.
fn said(message: String) -> String {
    UiError::api(422, message.clone())
        .explained()
        .unwrap_or(message)
}

// ── The editor ───────────────────────────────────────────────────────────

/// The editor's working copy: a signal per field.
#[derive(Clone, Copy)]
struct CompanyDraft {
    name: RwSignal<String>,
    legal_name: RwSignal<String>,
    alternate_names: RwSignal<Vec<String>>,
    website: RwSignal<String>,
    industry: RwSignal<String>,
    description: RwSignal<String>,
    emails: RwSignal<Vec<ContactPoint>>,
    phones: RwSignal<Vec<ContactPoint>>,
    addresses: RwSignal<Vec<ContactPoint>>,
    time_zone: RwSignal<String>,
    key_links: RwSignal<Vec<KeyLink>>,
    body: RwSignal<String>,
}

impl CompanyDraft {
    fn new() -> Self {
        Self {
            name: RwSignal::new(String::new()),
            legal_name: RwSignal::new(String::new()),
            alternate_names: RwSignal::new(Vec::new()),
            website: RwSignal::new(String::new()),
            industry: RwSignal::new(String::new()),
            description: RwSignal::new(String::new()),
            emails: RwSignal::new(Vec::new()),
            phones: RwSignal::new(Vec::new()),
            addresses: RwSignal::new(Vec::new()),
            time_zone: RwSignal::new(String::new()),
            key_links: RwSignal::new(Vec::new()),
            body: RwSignal::new(String::new()),
        }
    }

    fn load(&self, c: CompanyInput) {
        self.name.set(c.name);
        self.legal_name.set(c.legal_name.unwrap_or_default());
        self.alternate_names.set(c.alternate_names);
        self.website.set(c.website.unwrap_or_default());
        self.industry.set(c.industry.unwrap_or_default());
        self.description.set(c.description.unwrap_or_default());
        self.emails.set(c.emails);
        self.phones.set(c.phones);
        self.addresses.set(c.addresses);
        self.time_zone.set(c.time_zone.unwrap_or_default());
        self.key_links.set(c.key_links);
        self.body.set(c.body.unwrap_or_default());
    }

    /// The current values. Untouched list rows are left out: the server
    /// drops them anyway, and they mustn't make a draft look edited.
    fn read(&self) -> CompanyInput {
        self.try_read().unwrap_or_default()
    }

    /// [`Self::read`], or `None` once the editor's signals are gone (the
    /// page is unmounting it).
    fn try_read(&self) -> Option<CompanyInput> {
        let opt = |s: String| (!s.trim().is_empty()).then_some(s);
        let rows = |v: Vec<ContactPoint>| {
            v.into_iter()
                .filter(|c| !(c.label.trim().is_empty() && c.value.trim().is_empty()))
                .collect()
        };
        Some(CompanyInput {
            name: self.name.try_get_untracked()?,
            legal_name: opt(self.legal_name.try_get_untracked()?),
            alternate_names: self
                .alternate_names
                .try_get_untracked()?
                .into_iter()
                .filter(|n| !n.trim().is_empty())
                .collect(),
            website: opt(self.website.try_get_untracked()?),
            industry: opt(self.industry.try_get_untracked()?),
            description: opt(self.description.try_get_untracked()?),
            emails: rows(self.emails.try_get_untracked()?),
            phones: rows(self.phones.try_get_untracked()?),
            addresses: rows(self.addresses.try_get_untracked()?),
            time_zone: opt(self.time_zone.try_get_untracked()?),
            key_links: self
                .key_links
                .try_get_untracked()?
                .into_iter()
                .filter(|l| !(l.label.trim().is_empty() && l.url.trim().is_empty()))
                .collect(),
            body: opt(self.body.try_get_untracked()?),
        })
    }
}

/// A list of one-line names ("Also known as"). Typing writes through
/// untracked, so a row never redraws (and loses the keyboard) mid-word;
/// adding, removing or loading redraws the list.
#[component]
fn NameListEditor(names: RwSignal<Vec<String>>) -> impl IntoView {
    view! {
        <div class="space-y-1.5" role="group" aria-label="Also known as">
            <div class="flex items-center justify-between">
                <span class=LABEL_CLASS>"Also known as"</span>
                <IconButton icon="add" label="Add another name"
                    on_click=Callback::new(move |()| names.update(|ns| ns.push(String::new()))) />
            </div>
            {move || names.get().into_iter().enumerate().map(|(i, name)| view! {
                <div class="flex items-center gap-1.5" data-testid="alternate-name-row">
                    <input type="text" class=INPUT_CLASS autocomplete="off"
                        aria-label="Another name" placeholder="A short name or a former one"
                        prop:value=name
                        on:input=move |ev| {
                            let v = event_target_value(&ev);
                            names.update_untracked(|ns| if let Some(x) = ns.get_mut(i) { *x = v; });
                        } />
                    <IconButton icon="close" label="Remove name" variant=IconButtonVariant::Danger
                        on_click=Callback::new(move |()| names.update(|ns| {
                            if i < ns.len() { ns.remove(i); }
                        })) />
                </div>
            }).collect_view()}
        </div>
    }
}

/// The key links (a payroll portal, a help desk): a label and a web
/// address per row. Written through like [`NameListEditor`].
#[component]
fn KeyLinkEditor(links: RwSignal<Vec<KeyLink>>) -> impl IntoView {
    view! {
        <div class="space-y-1.5" role="group" aria-label="Key links">
            <div class="flex items-center justify-between">
                <span class=LABEL_CLASS>"Key links"</span>
                <IconButton icon="add" label="Add key link"
                    on_click=Callback::new(move |()| links.update(|ls| ls.push(KeyLink {
                        label: String::new(),
                        url: String::new(),
                    }))) />
            </div>
            {move || links.get().into_iter().enumerate().map(|(i, link)| view! {
                <div class="grid grid-cols-[1fr_auto] sm:grid-cols-[10rem_1fr_auto] gap-x-1.5 gap-y-1 items-center"
                    data-testid="key-link-row">
                    <div class="col-span-2 sm:col-span-1">
                        <input type="text" class=INPUT_CLASS autocomplete="off"
                            aria-label="Key link label" placeholder="Payroll"
                            prop:value=link.label
                            on:input=move |ev| {
                                let v = event_target_value(&ev);
                                links.update_untracked(|ls| if let Some(x) = ls.get_mut(i) { x.label = v; });
                            } />
                    </div>
                    // `text` with a url keyboard: `type="url"` makes the
                    // browser refuse an address typed without a scheme,
                    // which the editor adds itself.
                    <input type="text" inputmode="url" class=INPUT_CLASS autocomplete="off"
                        autocapitalize="off" spellcheck="false"
                        aria-label="Key link address" placeholder="https://\u{2026}"
                        prop:value=link.url
                        on:input=move |ev| {
                            let v = event_target_value(&ev);
                            links.update_untracked(|ls| if let Some(x) = ls.get_mut(i) { x.url = v; });
                        } />
                    <IconButton icon="close" label="Remove key link" variant=IconButtonVariant::Danger
                        on_click=Callback::new(move |()| links.update(|ls| {
                            if i < ls.len() { ls.remove(i); }
                        })) />
                </div>
            }).collect_view()}
        </div>
    }
}

/// The one company editor (create and edit look the same): a centred
/// dialog on desktop and a full-screen sheet on phones, with Save and
/// Cancel pinned at the bottom. Only the name is required.
///
/// It follows the person editor (#123, #170, S8c):
/// - Cancel closes and discards; Escape or a backdrop click with changes
///   closes with "Changes discarded · Undo"; Ctrl/⌘+Enter saves.
/// - What is typed is kept on this device while the dialog is open, and
///   offered again when its page next loads. Every closing drops it.
/// - An edit's save carries the version the page read. A form that comes
///   back (a kept draft, Undo) over a company changed since holds only
///   what was typed, on the company as it is now
///   (`CompanyFormDraft::rebased_on`).
/// - Another company at the website's domain is said, and never refuses
///   the save (§8.1).
#[component]
pub fn CompanyEditor(
    /// Open state, owned by the caller.
    open: RwSignal<bool>,
    /// Which dialog this is; it names the draft and decides create or edit.
    form: CompanyForm,
    /// The values to start from, read each time the editor opens.
    #[prop(into)]
    initial: Signal<CompanyInput>,
    /// Runs after a successful save; the editor has already closed.
    #[prop(into)]
    on_saved: Callback<Company>,
    /// False while `initial` is still loading (an edit's company). A
    /// stored draft is only weighed against the loaded values.
    #[prop(optional, into)]
    ready: Option<Signal<bool>>,
    /// Editing: the company's `updated_at` as the page read it.
    #[prop(optional, into)]
    based_on: Option<Signal<Option<DateTime<Utc>>>>,
) -> impl IntoView {
    let draft = CompanyDraft::new();
    let baseline = StoredValue::new(CompanyInput::default());
    // Set by Undo and by a draft restore, so reopening keeps their values.
    let restoring = StoredValue::new(false);
    // The version the form's values were read at: taken with them, each
    // time the form is filled from `initial` or put onto it, never when
    // Save is pressed. Read at Save, it is the page's newest version, and
    // a form filled before a refetch landed would pass the check and
    // write its older values back (review of S10a's page).
    let read_at = StoredValue::new(None::<DateTime<Utc>>);
    let stamp = move || {
        read_at.try_set_value(based_on.and_then(|v| v.try_get_untracked().flatten()));
    };
    let saving = RwSignal::new(false);
    // Some(changed) while the dialog shows input restored from a draft.
    let recovered = RwSignal::new(None::<bool>);
    let error = RwSignal::new(None::<String>);
    // The caller's other companies at the typed website's domain.
    let same = RwSignal::new(Vec::<CompanyRef>::new());
    // The draft's storage key, per account. None (never expected inside
    // AuthGate) turns drafts off rather than sharing them.
    let draft_key = StoredValue::new(use_context::<crate::auth::AuthState>().and_then(|a| {
        match a.get_untracked() {
            crate::auth::AuthStatus::Authenticated(u) => Some(form.key(&u.sub)),
            _ => None,
        }
    }));
    let open_forms = use_context::<crate::draft::OpenForms>();
    let (title, form_id) = match form {
        CompanyForm::New => ("New company", "company-editor-form-new"),
        CompanyForm::Edit(_) => ("Edit company", "company-editor-form-edit"),
    };

    // Keep the open dialog's input on this device, or drop the draft once
    // it holds nothing beyond what the dialog opened with. `try_` access:
    // this also runs while the page unmounts the editor. True when what
    // the dialog holds is safe here: stored, or nothing worth storing.
    let try_keep = move || -> bool {
        if open.try_get_untracked() != Some(true) {
            return false;
        }
        let Some(Some(key)) = draft_key.try_get_value() else {
            return false;
        };
        let (Some(company), Some(base)) = (draft.try_read(), baseline.try_get_value()) else {
            return false;
        };
        let d = CompanyFormDraft {
            company,
            base,
            saved_at: None,
            rebased: recovered.try_get_untracked().flatten() == Some(true),
        };
        if d.is_dirty() {
            crate::draft::write_company_draft(&key, &d)
        } else {
            crate::draft::clear_form_draft(&key);
            true
        }
    };
    let keep = move || {
        try_keep();
    };
    // The page going away (reload, tab close) and an in-app navigation,
    // which unmounts the dialog with its page. Typing already wrote the
    // draft; these catch row removals and the radios.
    let unload = window_event_listener(leptos::ev::beforeunload, move |_| keep());
    let pagehide = window_event_listener(leptos::ev::pagehide, move |_| keep());
    on_cleanup(move || {
        unload.remove();
        pagehide.remove();
        keep();
        if open.try_get_untracked() == Some(true)
            && let Some(f) = open_forms
        {
            f.0.try_update(|n| *n = n.saturating_sub(1));
        }
    });

    // A draft left by an earlier page: reopen with it, once, as soon as
    // the values it is weighed against have loaded.
    let checked = StoredValue::new(false);
    Effect::new(move |_| {
        if checked.get_value() || !ready.is_none_or(|r| r.get()) {
            return;
        }
        checked.set_value(true);
        let Some(key) = draft_key.get_value() else {
            return;
        };
        // Not a draft whose save is still on its way (the page was left
        // and come back to before the answer): reopened, it would hold
        // what is being saved, and a second Save would make it twice.
        if crate::draft::is_form_saving(&key) {
            return;
        }
        let Some(stored) = crate::draft::read_company_draft(&key) else {
            return;
        };
        let current = initial.get_untracked();
        let (d, changed) = match stored.recovery(&current) {
            FormRecovery::Discard => {
                crate::draft::clear_form_draft(&key);
                return;
            }
            // Changed elsewhere since the draft was kept: only what was
            // typed goes onto the company as it is now. Offered as it was
            // read, the form would pass the version check (Save sends the
            // version this page just read) and write the old values back.
            FormRecovery::Offer { changed: true } => {
                let d = CompanyFormDraft {
                    company: stored.rebased_on(&current),
                    base: current,
                    rebased: true,
                    ..stored
                };
                if !d.is_dirty() {
                    // All that was typed is what it holds now.
                    crate::draft::clear_form_draft(&key);
                    return;
                }
                (d, true)
            }
            FormRecovery::Offer { changed: false } => {
                // Put onto it before an earlier reload: still said.
                let was = stored.rebased;
                (stored, was)
            }
        };
        draft.load(d.company);
        baseline.set_value(d.base);
        stamp();
        restoring.set_value(true);
        recovered.set(Some(changed));
        open.set(true);
    });

    // Each opening starts from `initial`, except right after an Undo or a
    // draft restore. Every closing (Save, Cancel, Escape) drops the draft.
    Effect::new(move |was_open: Option<bool>| {
        let is_open = open.get();
        if is_open != was_open.unwrap_or(false)
            && let Some(f) = open_forms
        {
            f.0.update(|n| {
                *n = if is_open {
                    n.saturating_add(1)
                } else {
                    n.saturating_sub(1)
                }
            });
        }
        if !is_open && was_open == Some(true) {
            recovered.set(None);
            if let Some(key) = draft_key.get_value() {
                crate::draft::clear_form_draft(&key);
            }
        }
        if is_open && was_open != Some(true) {
            error.set(None);
            same.set(Vec::new());
            if restoring.get_value() {
                restoring.set_value(false);
            } else {
                draft.load(initial.get_untracked());
                baseline.set_value(draft.read());
                stamp();
            }
        }
        is_open
    });

    // The domain warning (§8.1): asked a moment after the website stops
    // changing, with the address in the request's body. A warning only,
    // and a secondary read: when it can't be asked, nothing is said.
    let asked = StoredValue::new(0u32);
    // The domain the names on screen are for.
    let shown_for = StoredValue::new(None::<String>);
    Effect::new(move |_| {
        let typed = draft.website.get();
        let is_open = open.get();
        // Every change, and a closing, makes an answer on its way stale.
        let n = asked.get_value().wrapping_add(1);
        asked.set_value(n);
        let website = with_web_scheme(typed.trim());
        let key = (is_open && !typed.trim().is_empty())
            .then(|| domain_key(&website))
            .flatten();
        // Names for another domain go at once, not when the next answer
        // lands: until then they would be said of the wrong address.
        if shown_for.get_value() != key {
            shown_for.set_value(key.clone());
            same.set(Vec::new());
        }
        if key.is_none() {
            return;
        }
        let exclude = match form {
            CompanyForm::Edit(id) => Some(id),
            CompanyForm::New => None,
        };
        set_timeout(
            move || {
                // Only the latest thing typed is asked about.
                if asked.try_get_value() != Some(n) {
                    return;
                }
                wasm_bindgen_futures::spawn_local(async move {
                    let found = crate::api::companies_at_domain(&website, exclude)
                        .await
                        .unwrap_or_default();
                    if asked.try_get_value() == Some(n) {
                        same.try_set(found);
                    }
                });
            },
            std::time::Duration::from_millis(400),
        );
    });

    // A message at the top of a long form is of no use out of view.
    let show_alert = move || {
        set_timeout(
            move || {
                use wasm_bindgen::JsCast;
                let Some(form) = document().get_element_by_id(form_id) else {
                    return;
                };
                form.set_scroll_top(0);
                if let Some(alert) = form
                    .query_selector("[role=\"alert\"]")
                    .ok()
                    .flatten()
                    .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
                {
                    let _ = alert.focus();
                }
            },
            std::time::Duration::ZERO,
        );
    };

    let save = move || {
        if saving.get_untracked() {
            return;
        }
        error.set(None);
        // The API's own rule, before the round trip, in the API's words.
        let input = match normalize(for_sending(draft.read())) {
            Ok(input) => input,
            Err(e) => {
                error.set(Some(said(e.to_string())));
                show_alert();
                return;
            }
        };
        let version = match form {
            CompanyForm::New => None,
            CompanyForm::Edit(id) => {
                let Some(at) = read_at.get_value() else {
                    error.set(Some(
                        "Not saved: the company has not finished loading. Try again.".to_string(),
                    ));
                    show_alert();
                    return;
                };
                Some((id, at))
            }
        };
        saving.set(true);
        let key = draft_key.get_value();
        if let Some(key) = &key {
            crate::draft::set_form_saving(key, true);
        }
        wasm_bindgen_futures::spawn_local(async move {
            let result = match version {
                Some((id, at)) => crate::api::update_company(id, &input, at).await,
                None => crate::api::create_company(&input).await,
            };
            if let Some(key) = &key {
                crate::draft::set_form_saving(key, false);
            }
            saving.try_set(false);
            match result {
                Ok(company) => {
                    // Saved: the draft goes, even when the page was left
                    // while the request was on its way. The unmount kept
                    // one then, and with the signals gone no closing
                    // drops it: the next visit would offer the saved
                    // company again as a new one.
                    if let Some(key) = &key {
                        crate::draft::clear_form_draft(key);
                    }
                    open.try_set(false);
                    on_saved.try_run(company);
                }
                // The company is no longer as this page read it (another
                // tab), or is gone. Nothing was written.
                Err(UiError::Api {
                    status: status @ (404 | 412),
                    ..
                }) if version.is_some() => {
                    error.try_set(Some(stale_save_message(status == 404, try_keep())));
                    show_alert();
                }
                // A refusal the API explained reads as its own sentence.
                Err(e) => {
                    error.try_set(Some(e.explained().unwrap_or_else(|| e.to_string())));
                    show_alert();
                }
            }
        });
    };

    // Put a form that was set aside (Undo) on screen again. True when the
    // company was changed meanwhile: then only what was typed goes onto it
    // as it is now.
    let put_back = move |typed: CompanyInput, read: CompanyInput| -> bool {
        let now = match (form, initial.try_get_untracked()) {
            (CompanyForm::Edit(_), Some(now)) if now != read => now,
            _ => {
                draft.load(typed);
                stamp();
                return false;
            }
        };
        let rebased = CompanyFormDraft {
            company: typed,
            base: read,
            ..Default::default()
        }
        .rebased_on(&now);
        draft.load(rebased);
        baseline.try_set_value(now);
        stamp();
        true
    };

    // Escape and the backdrop: discard, with Undo when something changed.
    let dismiss = Callback::new(move |()| {
        let typed = draft.read();
        let read = baseline.get_value();
        let was_recovered = recovered.get_untracked();
        open.set(false);
        if typed != read {
            push_undo_toast(
                "Changes discarded",
                std::sync::Arc::new(move || {
                    // The page may have been left meanwhile, or the dialog
                    // opened again: an Undo then would load over a form
                    // in use, and the contact rows on screen would not
                    // be the ones a save sends.
                    if open.try_get_untracked() != Some(false) {
                        return;
                    }
                    let changed = put_back(typed.clone(), read.clone());
                    restoring.try_set_value(true);
                    // Closing dropped the notice.
                    if changed {
                        recovered.try_set(Some(true));
                    } else if was_recovered.is_some() {
                        recovered.try_set(was_recovered);
                    }
                    open.try_set(true);
                }),
            );
        }
    });
    let on_key = Callback::new(move |ev: web_sys::KeyboardEvent| {
        if ev.key() == "Enter" && (ev.ctrl_key() || ev.meta_key()) {
            ev.prevent_default();
            save();
        }
    });
    let name_ref: NodeRef<leptos::html::Input> = NodeRef::new();
    Effect::new(move |_| {
        if open.get()
            && let Some(el) = name_ref.get()
        {
            let _ = el.focus();
        }
    });

    view! {
        <ModalShell
            show=open
            on_close=dismiss
            label=title
            placement=ModalPlacement::Sheet
            panel_class="h-full sm:h-auto sm:max-h-[90vh] sm:max-w-2xl flex flex-col"
            on_key=on_key
        >
            <div class="flex items-center justify-between gap-3 px-4 py-3 border-b border-stone-200 dark:border-stone-800"
                data-testid="company-editor">
                <h2 class="font-display text-lg text-stone-900 dark:text-stone-100">{title}</h2>
                <IconButton icon="close" label="Close" on_click=dismiss />
            </div>
            // Every field describes an organisation, never the signed-in
            // user: browser autofill stays out. The fields a browser takes
            // for identity fields carry a token of their own, because
            // Chrome ignores `off` on them (#184).
            <form
                id=form_id
                autocomplete="off"
                class="flex-1 overflow-y-auto px-4 py-4 space-y-4"
                data-testid="company-form"
                on:submit=move |ev| { ev.prevent_default(); save(); }
                // Every field's `input` and the radios' `change` bubble here.
                on:input=move |_| keep()
                on:change=move |_| keep()
            >
                {move || recovered.get().map(|changed| view! {
                    <div data-testid="form-draft-recovery" role="status"
                        class="flex flex-wrap items-center gap-3 rounded-lg px-3 py-2 text-sm
                            bg-amber-50 dark:bg-amber-900/20 text-amber-900 dark:text-amber-200">
                        <span>{recovery_message(changed)}</span>
                        // Discard ends the dialog, like Cancel: the app
                        // opened it only to give the input back.
                        <button type="button" class="text-xs underline cursor-pointer"
                            on:click=move |_| open.set(false)>
                            "Discard"
                        </button>
                    </div>
                })}
                {move || error.get().map(|e| view! {
                    <p class="text-sm text-red-600 dark:text-red-400" role="alert" tabindex="-1">{e}</p>
                })}
                <label class="block">
                    <span class=LABEL_CLASS>"Name"</span>
                    <input type="text" node_ref=name_ref class=INPUT_CLASS required=true
                        autocomplete="ember-company-name"
                        prop:value=move || draft.name.get()
                        on:input=move |ev| draft.name.set(event_target_value(&ev)) />
                </label>
                <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
                    <label class="block">
                        <span class=LABEL_CLASS>"Legal name"</span>
                        <input type="text" class=INPUT_CLASS autocomplete="ember-company-legal-name"
                            prop:value=move || draft.legal_name.get()
                            on:input=move |ev| draft.legal_name.set(event_target_value(&ev)) />
                    </label>
                    <label class="block">
                        <span class=LABEL_CLASS>"Industry"</span>
                        <input type="text" class=INPUT_CLASS autocomplete="off"
                            prop:value=move || draft.industry.get()
                            on:input=move |ev| draft.industry.set(event_target_value(&ev)) />
                    </label>
                </div>
                <NameListEditor names=draft.alternate_names />
                // The hint and the warning sit beside the field, not in
                // its label: a label's words are the field's name.
                <div>
                    <label class=LABEL_CLASS for="company-website">"Website"</label>
                    <input type="text" inputmode="url" id="company-website" class=INPUT_CLASS
                        autocomplete="ember-company-website" autocapitalize="off" spellcheck="false"
                        placeholder="https://\u{2026}"
                        aria-describedby="company-same-domain"
                        prop:value=move || draft.website.get()
                        on:input=move |ev| draft.website.set(event_target_value(&ev)) />
                    // Always there, so the field can point at it; filled
                    // when another company has this domain. A warning:
                    // subsidiaries share a domain, and the save goes
                    // through. Opening one leaves the dialog open, so the
                    // page's unmount keeps what was typed as a draft.
                    <span id="company-same-domain" class=HINT_CLASS role="status"
                        data-testid="same-domain-warning">
                        {move || {
                            let others = same.get();
                            (!others.is_empty()).then(|| view! {
                                "Already at this domain: "
                                {others.into_iter().enumerate().map(|(i, c)| view! {
                                    {(i > 0).then_some(", ")}
                                    <a href=format!("/companies/{}", c.id) class=LINK_CLASS>{c.name}</a>
                                }).collect_view()}
                                ". You can still save."
                            })
                        }}
                    </span>
                </div>
                <div>
                    <label class=LABEL_CLASS for="company-description">"Description"</label>
                    <input type="text" id="company-description" class=INPUT_CLASS autocomplete="off"
                        aria-describedby="company-description-hint"
                        prop:value=move || draft.description.get()
                        on:input=move |ev| draft.description.set(event_target_value(&ev)) />
                    <span id="company-description-hint" class=HINT_CLASS>
                        "One line: what they do, or what they are to you."
                    </span>
                </div>
                <ContactListEditor kind=ContactKind::Email points=draft.emails />
                <ContactListEditor kind=ContactKind::Phone points=draft.phones />
                <ContactListEditor kind=ContactKind::Address points=draft.addresses />
                <label class="block">
                    <span class=LABEL_CLASS>"Time zone"</span>
                    <input type="text" class=INPUT_CLASS autocomplete="off" autocapitalize="off"
                        spellcheck="false" placeholder="Europe/Berlin"
                        prop:value=move || draft.time_zone.get()
                        on:input=move |ev| draft.time_zone.set(event_target_value(&ev)) />
                </label>
                <KeyLinkEditor links=draft.key_links />
                <div>
                    <label class=LABEL_CLASS for="company-body">"Notes"</label>
                    <textarea rows="6" id="company-body" class=INPUT_CLASS autocomplete="off"
                        aria-describedby="company-body-hint"
                        prop:value=move || draft.body.get()
                        on:input=move |ev| draft.body.set(event_target_value(&ev)) />
                    <span id="company-body-hint" class=HINT_CLASS>
                        "Markdown. Only you read it."
                    </span>
                </div>
            </form>
            // Pinned, so Save stays reachable on a phone however long the form.
            <div class="flex items-center justify-end gap-2 px-4 pt-3 border-t border-stone-200 dark:border-stone-800"
                style="padding-bottom: max(0.75rem, env(safe-area-inset-bottom));">
                <button type="button"
                    class="px-3 py-2 rounded-lg text-sm text-stone-600 dark:text-stone-300 hover:bg-stone-100 dark:hover:bg-stone-800 cursor-pointer"
                    on:click=move |_| open.set(false)>
                    "Cancel"
                </button>
                <button type="submit" form=form_id
                    class="px-4 py-2 rounded-lg text-sm font-medium bg-ember hover:bg-ember-strong text-white
                        disabled:opacity-50 disabled:cursor-not-allowed cursor-pointer flex items-center gap-1.5"
                    // While it saves it keeps the keyboard: `aria-disabled`,
                    // and `save` ignores a second press.
                    aria-disabled=move || if saving.get() { "true" } else { "false" }
                    disabled=move || draft.name.get().trim().is_empty()>
                    <span class="material-symbols-outlined" style="font-size: 16px;" aria-hidden="true">"check"</span>
                    "Save"
                </button>
            </div>
        </ModalShell>
    }
}

// ── /companies ───────────────────────────────────────────────────────────

/// How long a just-created row stays highlighted in the registry.
const NEW_ROW_HIGHLIGHT: std::time::Duration = std::time::Duration::from_millis(2500);

#[component]
pub fn CompaniesView() -> impl IntoView {
    // The filter box. It never leaves the page: the list is whole.
    let query = RwSignal::new(String::new());
    // Bumped after a create, and by Retry.
    let version = RwSignal::new(0u32);
    let companies = LocalResource::new(move || {
        version.track();
        crate::api::fetch_companies()
    });
    let editor_open = RwSignal::new(false);
    // The row to highlight briefly: the company just created.
    let highlight = RwSignal::new(None::<CompanyId>);
    // Creating from the registry stays on the registry (#154).
    let on_created = Callback::new(move |c: Company| {
        // A filter that doesn't match the new company would hide its row.
        query.set(String::new());
        version.update(|v| *v += 1);
        highlight.set(Some(c.id));
        push_toast(ToastLevel::Success, "Company added.");
        set_timeout(
            move || {
                // Only clear our own highlight, not a newer one.
                if highlight.try_get_untracked() == Some(Some(c.id)) {
                    highlight.try_set(None);
                }
            },
            NEW_ROW_HIGHLIGHT,
        );
    });

    view! {
        <div class="flex flex-col h-full">
            <PageHeader icon=COMPANIES_ICON title="Companies">
                <IconButton icon="add" label="New company"
                    on_click=Callback::new(move |()| editor_open.set(true)) />
            </PageHeader>
            <div class="flex-1 overflow-auto p-4 md:p-6 space-y-4">
                <CompanyEditor open=editor_open form=CompanyForm::New
                    initial=Signal::derive(CompanyInput::default) on_saved=on_created />
                <input
                    type="search"
                    class=INPUT_CLASS
                    placeholder="Filter companies\u{2026}"
                    aria-label="Filter companies"
                    prop:value=move || query.get()
                    on:input=move |ev| query.set(event_target_value(&ev))
                />
                // S10b: the company names typed on people. Linking one
                // may make a company, so the list is read again.
                <LineSuggestions on_linked=Callback::new(move |()| {
                    version.try_update(|v| *v += 1);
                }) />
                // Transition, not Suspense: a refetch after a create keeps
                // the current list on screen.
                <Transition fallback=|| view! { <p class="text-sm text-stone-400">"Loading\u{2026}"</p> }>
                    {move || companies.get().map(|r| match r {
                        // Never the empty state (#281, 1.7).
                        Err(_) => view! {
                            <LoadError what="your companies"
                                on_retry=Callback::new(move |()| version.update(|n| *n += 1)) />
                        }.into_any(),
                        Ok(list) if list.is_empty() => view! {
                            <EmptyState icon=COMPANIES_ICON message="No companies yet."
                                hint="Employers, clients, vendors: the organisations your work touches." />
                        }.into_any(),
                        Ok(list) => {
                            let typed = query.get();
                            let shown: Vec<_> = list.into_iter().filter(|c| c.matches(&typed)).collect();
                            if shown.is_empty() {
                                view! {
                                    <p class="text-sm text-stone-500 dark:text-stone-400" role="status"
                                        data-testid="no-company-matches">
                                        "No company matches."
                                    </p>
                                }.into_any()
                            } else {
                                view! {
                                    <ul class="divide-y divide-stone-100 dark:divide-stone-800 rounded-lg border border-stone-200 dark:border-stone-800">
                                        {shown.into_iter().map(|c| {
                                            let id = c.id;
                                            view! {
                                                <CompanyRow company=c
                                                    highlighted=Signal::derive(move || highlight.get() == Some(id)) />
                                            }
                                        }).collect_view()}
                                    </ul>
                                }.into_any()
                            }
                        }
                    })}
                </Transition>
            </div>
        </div>
    }
}

/// One company in the registry: a link, so it opens from the keyboard and
/// in a new tab like any other.
#[component]
fn CompanyRow(
    company: CompanySummary,
    /// Just created: tinted for a moment and scrolled into view.
    #[prop(into)]
    highlighted: Signal<bool>,
) -> impl IntoView {
    let subtitle = card_subtitle(&company);
    let row_ref: NodeRef<leptos::html::Li> = NodeRef::new();
    Effect::new(move |_| {
        if highlighted.get()
            && let Some(el) = row_ref.get()
        {
            let opts = web_sys::ScrollIntoViewOptions::new();
            opts.set_block(web_sys::ScrollLogicalPosition::Nearest);
            el.scroll_into_view_with_scroll_into_view_options(&opts);
        }
    });
    view! {
        <li node_ref=row_ref
            class=move || if highlighted.get() {
                "transition-colors bg-amber-50 dark:bg-amber-900/20"
            } else {
                "transition-colors hover:bg-stone-50 dark:hover:bg-stone-900/60"
            }
            data-testid="company-row"
            data-new=move || highlighted.get().then_some("true")>
            <a href=format!("/companies/{}", company.id)
                class="block px-4 py-3 min-w-0 focus-visible:outline-2 focus-visible:outline-amber-500 rounded">
                <span class="block text-sm font-medium text-stone-900 dark:text-stone-100 break-words">
                    {company.name.clone()}
                </span>
                {(!subtitle.is_empty()).then(|| view! {
                    <span class="block text-xs text-stone-500 break-words">{subtitle}</span>
                })}
                {company.description.clone().map(|d| view! {
                    <span class="block text-xs text-stone-500 dark:text-stone-400 truncate">{d}</span>
                })}
            </a>
        </li>
    }
}

// ── /companies/:id ───────────────────────────────────────────────────────

#[component]
pub fn CompanyRoute() -> impl IntoView {
    let params = use_params_map();
    move || match params.with(|p| p.get("id").and_then(|s| s.parse::<CompanyId>().ok())) {
        Some(id) => view! { <CompanyView id=id /> }.into_any(),
        None => view! { <p class="p-6 text-red-500">"Invalid company ID"</p> }.into_any(),
    }
}

#[component]
fn CompanyView(id: CompanyId) -> impl IntoView {
    let navigate = StoredValue::new(use_navigate());
    let version = RwSignal::new(0u32);
    let viewed = LocalResource::new(move || {
        version.track();
        crate::api::fetch_company(id)
    });
    let editor_open = RwSignal::new(false);
    let confirm_delete = RwSignal::new(false);
    // Whether there is a company of the caller's on the page. A memo: it
    // changes only when the answer does, not on every read.
    let present = Memo::new(move |_| viewed.get().is_some_and(|r| r.is_ok()));
    // What the last save here answered with. A resource keeps its old
    // value while it reads again, so until that read lands the page's
    // company is the one from before the save: a form opened then showed
    // the old values, and its save was refused as "changed somewhere
    // else". The newer of the two is the company.
    let saved = RwSignal::new(None::<Company>);
    let loaded = move || {
        let read = viewed.get().and_then(Result::ok).map(|v| v.company)?;
        Some(match saved.get() {
            Some(s) if s.updated_at > read.updated_at => s,
            _ => read,
        })
    };
    let current =
        Signal::derive(move || loaded().map(|c| CompanyInput::from(&c)).unwrap_or_default());
    // The version a save is made from.
    let based_on = Signal::derive(move || loaded().map(|c| c.updated_at));
    let name = Signal::derive(move || loaded().map(|c| c.name).unwrap_or_default());
    let on_saved = Callback::new(move |company: Company| {
        saved.try_set(Some(company));
        version.try_update(|v| *v += 1);
        push_toast(ToastLevel::Success, "Saved.");
    });
    // S10b: what the delete takes with it, from the page's own read of
    // the company. Delete stays off until that read is on screen.
    let delete_details = Signal::derive(move || match viewed.get() {
        None => DeleteDetails::Counting,
        Some(Err(_)) => DeleteDetails::Failed,
        Some(Ok(v)) => DeleteDetails::Counted {
            losses: common::company_link::delete_losses(v.people.len())
                .into_iter()
                // S10c: its account numbers go with it, for good.
                .chain(common::company_account::delete_loss(v.account_numbers))
                .collect(),
            kept: 0,
            warning: common::company_link::delete_note(v.people.len()),
        },
    });
    let delete = Callback::new(move |()| {
        confirm_delete.set(false);
        wasm_bindgen_futures::spawn_local(async move {
            match crate::api::delete_company(id).await {
                // The page may be gone by now: `try_` access (#281).
                Ok(()) => {
                    push_toast(ToastLevel::Success, "Company deleted.");
                    if let Some(go) = navigate.try_get_value() {
                        go("/companies", Default::default());
                    }
                }
                Err(e) => push_toast(ToastLevel::Error, format!("Couldn\u{2019}t delete: {e}")),
            }
        });
    });

    view! {
        <div class="flex flex-col h-full">
            <PageHeader icon=COMPANIES_ICON title="Company">
                <a href="/companies"
                    class="p-1.5 rounded-lg text-stone-400 hover:text-stone-600 hover:bg-stone-100 dark:hover:bg-stone-800"
                    title="Back to Companies" aria-label="Back to Companies">
                    <span class="material-symbols-outlined" aria-hidden="true">"arrow_back"</span>
                </a>
            </PageHeader>
            <div class="flex-1 overflow-auto p-4 md:p-6 max-w-3xl space-y-6">
                <CompanyEditor open=editor_open form=CompanyForm::Edit(id)
                    initial=current on_saved=on_saved based_on=based_on
                    ready=Signal::derive(move || viewed.get().is_some_and(|r| r.is_ok())) />
                <DeleteConfirmModal
                    show=confirm_delete
                    item_name=name
                    on_confirm=delete
                    on_cancel=Callback::new(move |()| confirm_delete.set(false))
                    details=delete_details
                />
                // Transition: a refetch after a save keeps the page on
                // screen, and its scroll.
                <Transition fallback=|| view! { <p class="text-sm text-stone-400">"Loading\u{2026}"</p> }>
                    {move || viewed.get().map(|r| match r {
                        // Not the caller's, or not there: one answer.
                        Err(UiError::Api { status: 404, .. }) => view! {
                            <p class="text-sm text-stone-600 dark:text-stone-400" role="alert"
                                data-testid="company-missing">
                                "This company is not in your registry. "
                                <a href="/companies" class=LINK_CLASS>"Back to Companies"</a>
                            </p>
                        }.into_any(),
                        Err(_) => view! {
                            <LoadError what="this company"
                                on_retry=Callback::new(move |()| version.update(|n| *n += 1)) />
                        }.into_any(),
                        Ok(v) => view! {
                            <CompanyCard viewed=v
                                // Not before there is a company to
                                // fill the form from.
                                on_edit=Callback::new(move |()| {
                                    if based_on.get_untracked().is_some() {
                                        editor_open.set(true);
                                    }
                                })
                                on_delete=Callback::new(move |()| confirm_delete.set(true)) />
                        }.into_any(),
                    })}
                </Transition>
                // S10c: outside the Transition, and shown by a memo: the
                // page reading the company again must not rebuild it (a
                // number that is shown, a form that is open). Applies at
                // once, and is no part of the editor's draft.
                <Show when=move || present.get()>
                    <CompanyAccountsSection id=id
                        on_changed=Callback::new(move |()| {
                            version.try_update(|v| *v += 1);
                        }) />
                </Show>
            </div>
        </div>
    }
}

/// A web address as a link that opens in a new tab, or as plain text when
/// it is not one. The API refuses anything else on a save and a restore
/// leaves it out; this is the page's own check, so nothing but
/// `http(s)` ever reaches an `href` here.
fn web_link(url: String, words: String) -> AnyView {
    if is_web_url(&url) {
        view! {
            <a href=url target="_blank" rel="noopener noreferrer"
                class=format!("{LINK_CLASS} break-all")>{words}</a>
        }
        .into_any()
    } else {
        view! { <span class="break-all">{words}</span> }.into_any()
    }
}

#[component]
fn CompanyCard(
    viewed: ViewedCompany,
    #[prop(into)] on_edit: Callback<()>,
    #[prop(into)] on_delete: Callback<()>,
) -> impl IntoView {
    let ViewedCompany {
        company,
        same_domain,
        people,
        // The page's delete confirmation counts them; the card doesn't.
        account_numbers: _,
    } = viewed;
    let subtitle = [company.legal_name.clone(), company.industry.clone()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    let just_a_name = company.website.is_none()
        && company.description.is_none()
        && company.emails.is_empty()
        && company.phones.is_empty()
        && company.addresses.is_empty()
        && company.time_zone.is_none()
        && company.key_links.is_empty()
        && company.body.is_none();
    let has_contacts = !company.emails.is_empty() || !company.phones.is_empty();
    let body_html = company.body.as_deref().map(render_markdown_plain);
    view! {
        <div class="space-y-4" data-testid="company-card">
            // Wraps (#262): a long name keeps the width of a phone.
            <div class="flex flex-wrap items-start justify-between gap-3">
                <div class="min-w-[12rem] flex-1">
                    <h1 class="font-display text-2xl text-stone-900 dark:text-stone-100 break-words">
                        {company.name.clone()}
                    </h1>
                    {(!subtitle.is_empty()).then(|| view! {
                        <p class="text-sm text-stone-500 break-words">{subtitle}</p>
                    })}
                    {(!company.alternate_names.is_empty()).then(|| view! {
                        <p class="text-sm text-stone-500 break-words" data-testid="company-alternate-names">
                            "Also known as: " {company.alternate_names.join(", ")}
                        </p>
                    })}
                </div>
                <div class="flex items-center gap-1">
                    <IconButton icon="edit" label="Edit company" on_click=on_edit />
                    <IconButton icon="delete" label="Delete company" variant=IconButtonVariant::Danger
                        on_click=on_delete />
                </div>
            </div>
            {company.description.clone().map(|d| view! {
                <p class="text-sm text-stone-700 dark:text-stone-300 break-words">{d}</p>
            })}
            {company.website.clone().map(|w| view! {
                <p class="flex items-start gap-1 text-sm min-w-0" data-testid="company-website">
                    <span class="material-symbols-outlined text-stone-400" style="font-size:14px;" aria-hidden="true">
                        "public"
                    </span>
                    {web_link(w.clone(), w)}
                </p>
            })}
            // A warning only (§8.1): subsidiaries share a domain.
            {(!same_domain.is_empty()).then(|| view! {
                <p class="text-sm text-stone-600 dark:text-stone-400" role="note" data-testid="same-domain">
                    "Same domain as: "
                    {same_domain.into_iter().enumerate().map(|(i, c)| view! {
                        {(i > 0).then_some(", ")}
                        <a href=format!("/companies/{}", c.id) class=LINK_CLASS>{c.name}</a>
                    }).collect_view()}
                </p>
            })}
            {has_contacts.then(|| view! {
                <div class="space-y-1.5" data-testid="company-contacts">
                    {company.emails.clone().into_iter().map(|e| view! { <div><ContactAction kind=ContactKind::Email point=e /></div> }).collect_view()}
                    {company.phones.clone().into_iter().map(|p| view! { <div><ContactAction kind=ContactKind::Phone point=p /></div> }).collect_view()}
                </div>
            })}
            {(!company.addresses.is_empty()).then(|| view! {
                <div class="space-y-1.5" data-testid="company-addresses">
                    {company.addresses.clone().into_iter().map(|a| view! { <div><ContactAction kind=ContactKind::Address point=a /></div> }).collect_view()}
                </div>
            })}
            {company.time_zone.clone().map(|z| view! {
                <p class="flex items-center gap-1 text-sm text-stone-700 dark:text-stone-300" data-testid="company-time-zone">
                    <span class="material-symbols-outlined text-stone-400" style="font-size:14px;" aria-hidden="true">
                        "schedule"
                    </span>
                    <span class="sr-only">"Time zone: "</span>
                    {z}
                </p>
            })}
            {(!company.key_links.is_empty()).then(|| view! {
                <section aria-labelledby="company-key-links-heading" data-testid="company-key-links">
                    <h2 id="company-key-links-heading" class="text-sm font-semibold text-stone-700 dark:text-stone-300 mb-2">
                        "Key links"
                    </h2>
                    <ul class="space-y-1 text-sm">
                        {company.key_links.clone().into_iter().map(|l| {
                            // The label is the link's words; without one,
                            // the address is.
                            let words = if l.label.is_empty() { l.url.clone() } else { l.label.clone() };
                            let host = (!l.label.is_empty()).then(|| domain_key(&l.url)).flatten();
                            view! {
                                <li class="flex flex-wrap items-baseline gap-x-2 min-w-0">
                                    {web_link(l.url, words)}
                                    {host.map(|h| view! { <span class="text-xs text-stone-400 break-all">{h}</span> })}
                                </li>
                            }
                        }).collect_view()}
                    </ul>
                </section>
            })}
            {body_html.map(|html| view! {
                <section aria-labelledby="company-notes-heading">
                    <h2 id="company-notes-heading" class="text-sm font-semibold text-stone-700 dark:text-stone-300 mb-2">
                        "Notes"
                    </h2>
                    // Sanitized by `render_markdown_plain`.
                    <div class="prose prose-sm max-w-none dark:prose-invert break-words"
                        data-testid="company-body" inner_html=html />
                </section>
            })}
            {just_a_name.then(|| view! {
                <p class="text-sm text-stone-400">
                    "Just a name so far. Edit to add a website, contact details, key links or notes."
                </p>
            })}
            // S10b: the reverse view of the links.
            <CompanyPeople people=people />
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(n: &str) -> CompanyInput {
        CompanyInput {
            name: n.to_string(),
            ..Default::default()
        }
    }

    /// A website or key link typed without a scheme is sent with one; a
    /// blank website is sent as none, and nothing else is touched.
    #[test]
    fn an_address_typed_without_a_scheme_is_sent_with_https() {
        let typed = CompanyInput {
            website: Some("  acme.example ".into()),
            key_links: vec![
                KeyLink {
                    label: "Payroll".into(),
                    url: "pay.acme.example/login".into(),
                },
                KeyLink {
                    label: "Help".into(),
                    url: "http://help.acme.example".into(),
                },
                // A label with no address: left for the API's rule to
                // refuse, in its own words.
                KeyLink {
                    label: "Later".into(),
                    url: "  ".into(),
                },
            ],
            ..named(" Acme ")
        };
        let sent = for_sending(typed);
        assert_eq!(sent.name, " Acme ");
        assert_eq!(sent.website.as_deref(), Some("https://acme.example"));
        let urls: Vec<_> = sent.key_links.iter().map(|l| l.url.as_str()).collect();
        assert_eq!(
            urls,
            [
                "https://pay.acme.example/login",
                "http://help.acme.example",
                ""
            ]
        );
        assert_eq!(
            normalize(sent),
            Err(common::company::CompanyError::InvalidKeyLink)
        );
        assert_eq!(
            for_sending(CompanyInput {
                website: Some("   ".into()),
                ..named("Acme")
            })
            .website,
            None
        );
        // What a scheme can't make a web address is still refused.
        assert!(
            normalize(for_sending(CompanyInput {
                website: Some("javascript:alert(1)".into()),
                ..named("Acme")
            }))
            .is_err()
        );
    }

    #[test]
    fn a_stale_save_says_what_to_do_and_only_what_is_true() {
        let kept = stale_save_message(false, true);
        assert!(kept.contains("changed somewhere else"));
        assert!(kept.contains("kept on this device"));
        let not_kept = stale_save_message(false, false);
        assert!(not_kept.contains("Reload"));
        assert!(!not_kept.contains("kept on this device"));
        for gone in [
            stale_save_message(true, true),
            stale_save_message(true, false),
        ] {
            assert!(gone.contains("no longer in your registry"));
            assert!(!gone.contains("kept on this device"));
        }
    }

    #[test]
    fn a_rows_second_line_is_the_industry_and_the_host() {
        let mut c = CompanySummary {
            id: CompanyId(uuid::Uuid::from_u128(1)),
            name: "Acme".into(),
            legal_name: None,
            alternate_names: Vec::new(),
            industry: Some("Logistics".into()),
            website: Some("https://www.acme.example/x".into()),
            description: None,
            updated_at: DateTime::<Utc>::UNIX_EPOCH,
        };
        assert_eq!(card_subtitle(&c), "Logistics \u{b7} acme.example");
        c.industry = None;
        assert_eq!(card_subtitle(&c), "acme.example");
        c.website = None;
        assert_eq!(card_subtitle(&c), "");
    }

    /// A validation message reads as a sentence, in the API's words.
    #[test]
    fn a_refusal_is_said_as_a_sentence() {
        assert_eq!(said("a name is required".into()), "A name is required");
    }
}
