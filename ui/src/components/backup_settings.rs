//! How many automatic backups the installation keeps (Admin → Backup,
//! 2026-12-04). The daily backup and the one after each release delete the
//! automatic backups past this number; an admin's own are never deleted
//! that way. A change applies at the next automatic backup, never on save.

use common::backup::{AUTOMATIC_KEPT_MAX, AUTOMATIC_KEPT_MIN, BackupSettings, BackupSettingsInput};
use leptos::prelude::*;

use crate::{
    api,
    components::{
        load_error::LoadError,
        toast::{ToastLevel, push_toast},
    },
};

/// The section: the setting, or why it could not be read.
#[component]
pub fn AutomaticBackups() -> impl IntoView {
    let reload = RwSignal::new(0u32);
    let settings = LocalResource::new(move || {
        let _ = reload.get();
        async move { api::fetch_backup_settings().await }
    });
    view! {
        <section
            class="mb-6 p-4 rounded-xl border border-stone-200 dark:border-stone-700
                bg-white dark:bg-stone-900 space-y-3"
            aria-labelledby="automatic-backups-heading"
            data-testid="automatic-backups"
        >
            <h2
                id="automatic-backups-heading"
                class="text-sm font-semibold text-stone-700 dark:text-stone-300"
            >
                "Automatic backups"
            </h2>
            <p class="text-sm text-stone-500 dark:text-stone-400">
                "The daily backup, and the one after each release, delete the automatic \
                 backups past this number. Backups made with Create Backup are never \
                 deleted this way. A change applies at the next automatic backup."
            </p>
            <Suspense fallback=|| ()>
                {move || {
                    settings
                        .get()
                        .map(|read| match read {
                            Err(_) => {
                                view! {
                                    <LoadError
                                        what="the automatic backup setting"
                                        on_retry=Callback::new(move |()| {
                                            reload.update(|n| *n += 1);
                                        })
                                    />
                                }
                                    .into_any()
                            }
                            Ok(s) => view! { <KeptForm initial=s /> }.into_any(),
                        })
                }}
            </Suspense>
        </section>
    }
}

/// What the setting says now, in words.
fn kept_words(s: &BackupSettings) -> String {
    if s.chosen {
        format!("Keeping the newest {}.", s.automatic_kept)
    } else {
        format!("Keeping the newest {} (the default).", s.automatic_kept)
    }
}

/// The number typed, checked as the API will check it.
fn typed_kept(text: &str) -> Result<u16, String> {
    let range =
        format!("keep between {AUTOMATIC_KEPT_MIN} and {AUTOMATIC_KEPT_MAX} automatic backups");
    let n = text.trim().parse::<u16>().map_err(|_| range.clone())?;
    BackupSettingsInput {
        automatic_kept: Some(n),
    }
    .checked()
    .map(|_| n)
}

#[component]
fn KeptForm(initial: BackupSettings) -> impl IntoView {
    let current = RwSignal::new(initial);
    let text = RwSignal::new(initial.automatic_kept.to_string());
    let saving = RwSignal::new(false);
    let error: RwSignal<Option<String>> = RwSignal::new(None);

    let save = move |kept: Option<u16>| {
        if saving.get_untracked() {
            return;
        }
        saving.set(true);
        error.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            match api::save_backup_settings(kept).await {
                Ok(s) => {
                    let _ = current.try_set(s);
                    let _ = text.try_set(s.automatic_kept.to_string());
                    push_toast(
                        ToastLevel::Success,
                        format!(
                            "Saved. The next automatic backup keeps the newest {}.",
                            s.automatic_kept
                        ),
                    );
                }
                Err(e) => {
                    let msg = match &e {
                        crate::error::UiError::Api { message, .. } => message.clone(),
                        other => format!("Couldn't save: {other}"),
                    };
                    let _ = error.try_set(Some(msg));
                }
            }
            let _ = saving.try_set(false);
        });
    };
    let on_save = move || match typed_kept(&text.get_untracked()) {
        Ok(n) => save(Some(n)),
        Err(m) => error.set(Some(sentence(&m))),
    };

    view! {
        <div class="flex flex-wrap items-center gap-2">
            <label for="automatic-kept" class="text-sm text-stone-700 dark:text-stone-300">
                "Keep the newest"
            </label>
            <input
                id="automatic-kept"
                type="number"
                inputmode="numeric"
                min=AUTOMATIC_KEPT_MIN
                max=AUTOMATIC_KEPT_MAX
                class="w-20 px-2 py-1.5 rounded-lg border border-stone-200 dark:border-stone-700
                    bg-stone-50 dark:bg-stone-800 text-sm text-stone-800 dark:text-stone-200
                    focus:outline-none focus:ring-2 focus:ring-amber-500/40"
                aria-invalid=move || if error.get().is_some() { "true" } else { "false" }
                aria-describedby="automatic-kept-now"
                prop:value=move || text.get()
                on:input=move |ev| {
                    text.set(event_target_value(&ev));
                    error.set(None);
                }
                on:keydown=move |ev| {
                    if ev.key() == "Enter" {
                        ev.prevent_default();
                        on_save();
                    }
                }
            />
            <span class="text-sm text-stone-700 dark:text-stone-300">"automatic backups"</span>
            <button
                type="button"
                class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-ember text-white
                    text-sm font-medium hover:bg-ember-strong transition-colors
                    aria-disabled:opacity-40"
                aria-disabled=move || if saving.get() { "true" } else { "false" }
                on:click=move |_| on_save()
            >
                <span class="material-symbols-outlined" style="font-size: 16px;" aria-hidden="true">
                    "check"
                </span>
                "Save"
            </button>
            {move || {
                current
                    .get()
                    .chosen
                    .then(|| {
                        view! {
                            <button
                                type="button"
                                class="px-3 py-1.5 rounded-lg text-sm text-stone-500
                                    hover:text-stone-700 dark:hover:text-stone-300
                                    hover:bg-stone-100 dark:hover:bg-stone-800 transition-colors"
                                aria-disabled=move || if saving.get() { "true" } else { "false" }
                                on:click=move |_| save(None)
                            >
                                {move || format!("Use the default ({})", current.get().default_kept)}
                            </button>
                        }
                    })
            }}
        </div>
        <p
            id="automatic-kept-now"
            class="text-xs text-stone-500 dark:text-stone-400"
            data-testid="automatic-kept-now"
        >
            {move || kept_words(&current.get())}
        </p>
        {move || {
            error
                .get()
                .map(|m| {
                    view! {
                        <p class="text-xs text-red-600 dark:text-red-400" role="alert">
                            {m}
                        </p>
                    }
                })
        }}
    }
}

/// "keep between …" → "Keep between ….": the API's words as a sentence.
fn sentence(m: &str) -> String {
    let mut c = m.chars();
    match c.next() {
        Some(f) => format!("{}{}.", f.to_uppercase(), c.as_str()),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_number_is_checked_as_the_api_checks_it() {
        assert_eq!(typed_kept(" 3 "), Ok(3));
        assert_eq!(typed_kept("100"), Ok(100));
        for bad in ["", "0", "101", "-1", "2.5", "ten", "70000"] {
            assert_eq!(
                typed_kept(bad),
                Err("keep between 1 and 100 automatic backups".to_string()),
                "{bad}"
            );
        }
        assert_eq!(
            sentence("keep between 1 and 100 automatic backups"),
            "Keep between 1 and 100 automatic backups."
        );
    }

    #[test]
    fn the_line_says_whether_the_number_is_the_default() {
        assert_eq!(
            kept_words(&BackupSettings::from_stored(None)),
            "Keeping the newest 10 (the default)."
        );
        assert_eq!(
            kept_words(&BackupSettings::from_stored(Some(4))),
            "Keeping the newest 4."
        );
    }
}
