//! The date of a note (ONTOLOGY §9.2): the box that sets it, and the line
//! that shows it.
//!
//! A note stands in the History where it was written, unless its author
//! gave it a date (`Note::dated_at`): something remembered late then takes
//! its place among what occurred around it. Such a note also says when it
//! was added, to every reader: on a shared node nobody can slip a line
//! into the past unseen.

use common::note::{ReaderNote, date_refusal};
use common::when::{Date, Strf, TimeOfDay, Timestamp, parse_date};
use leptos::prelude::*;

use crate::components::format_helpers::{
    format_timestamp, local_date, local_day_and_time, place_in_time,
};

/// A note's date while it is being typed: the day and the time as the two
/// boxes hold them, in the reader's own time.
#[derive(Clone, Copy)]
pub struct NoteDateDraft {
    day: RwSignal<String>,
    time: RwSignal<String>,
    /// What the boxes held when they were filled. Unchanged, nothing is
    /// sent: the boxes keep minutes, and a note its seconds.
    shown: StoredValue<(String, String)>,
    /// Whether the boxes show. A new note starts without them.
    open: RwSignal<bool>,
    /// When the note was written; `None` for one being written now.
    written: Option<Timestamp>,
}

impl NoteDateDraft {
    /// For a note about to be written: it is dated now unless its author
    /// asks for the boxes.
    pub fn for_new() -> Self {
        Self {
            day: RwSignal::new(String::new()),
            time: RwSignal::new(String::new()),
            shown: StoredValue::new((String::new(), String::new())),
            open: RwSignal::new(false),
            written: None,
        }
    }

    /// For the editor of a note: its date as it stands.
    pub fn for_note(note: &ReaderNote) -> Self {
        let (day, time) = local_day_and_time(&note.at());
        Self {
            day: RwSignal::new(day.clone()),
            time: RwSignal::new(time.clone()),
            shown: StoredValue::new((day, time)),
            open: RwSignal::new(true),
            written: Some(note.created_at),
        }
    }

    /// Show the boxes, filled with this moment.
    fn pick(self) {
        let (day, time) = local_day_and_time(&Timestamp::now());
        self.shown.set_value((day.clone(), time.clone()));
        self.day.set(day);
        self.time.set(time);
        self.open.set(true);
    }

    /// Back to a note that is dated now (after it was added, or by the
    /// box's own control).
    pub fn close(self) {
        self.open.try_set(false);
    }

    /// Put the boxes back as they were filled.
    pub fn reset(self) {
        self.put(self.shown.get_value());
    }

    /// What the boxes hold, for an Undo.
    pub fn typed(self) -> (String, String) {
        (self.day.get_untracked(), self.time.get_untracked())
    }

    pub fn put(self, (day, time): (String, String)) {
        self.day.try_set(day);
        self.time.try_set(time);
    }

    pub fn is_changed(self) -> bool {
        self.open.get_untracked() && self.typed() != self.shown.get_value()
    }

    /// What to send of the date: `None` when it was left alone,
    /// `Some(None)` for "when it was written", or the date. The error is a
    /// sentence for the person.
    pub fn change(self) -> Result<Option<Option<Timestamp>>, String> {
        if !self.is_changed() {
            return Ok(None);
        }
        let typed = self.typed();
        if self.written.map(|at| local_day_and_time(&at)).as_ref() == Some(&typed) {
            return Ok(Some(None));
        }
        let (day, time) = read_boxes(&typed.0, &typed.1)?;
        let at = place_in_time(day, Some(time));
        match date_refusal(at, Timestamp::now()) {
            Some(why) => Err(sentence(why)),
            None => Ok(Some(Some(at))),
        }
    }
}

/// The two boxes read together. A day that is missing or half typed (the
/// browser gives an empty value for both) is refused, never taken as "no
/// date". A blank time is the start of the day, as for an event.
fn read_boxes(day: &str, time: &str) -> Result<(Date, TimeOfDay), String> {
    let day = parse_date(day.trim()).ok_or("Pick the note\u{2019}s day.")?;
    // Asked of the day itself too: a browser reads the year 26 as 1926.
    if let Some(why) = date_refusal(Timestamp::start_of(day), Timestamp::start_of(day)) {
        return Err(sentence(why));
    }
    let time = match time.trim() {
        "" => TimeOfDay::MIDNIGHT,
        typed => TimeOfDay::parse(typed).ok_or("That time can\u{2019}t be read.")?,
    };
    Ok((day, time))
}

/// A shared rule's words as a sentence on the page.
fn sentence(words: &str) -> String {
    let mut chars = words.chars();
    let first = chars.next().map(|c| c.to_ascii_uppercase());
    first
        .into_iter()
        .chain(chars)
        .chain(std::iter::once('.'))
        .collect()
}

const BOX_CLASS: &str = "px-1.5 py-1 rounded border border-stone-200 dark:border-stone-700 \
    bg-white/60 dark:bg-stone-900/60 text-xs text-stone-700 dark:text-stone-300 \
    focus:outline-none focus:ring-2 focus:ring-amber-500/40";
const LINK_CLASS: &str = "text-xs underline underline-offset-2 text-stone-500 \
    dark:text-stone-400 hover:text-amber-700 dark:hover:text-amber-400 cursor-pointer";

/// The control that sets a note's date.
#[component]
pub fn NoteDateInput(draft: NoteDateDraft) -> impl IntoView {
    let is_new = draft.written.is_none();
    let off_written = move || {
        draft
            .written
            .is_some_and(|at| (draft.day.get(), draft.time.get()) != local_day_and_time(&at))
    };
    view! {
        <div class="flex flex-wrap items-center gap-1.5" data-testid="note-date">
            {move || if draft.open.get() {
                view! {
                    <input type="date" class=BOX_CLASS aria-label="Note date"
                        max=local_day_and_time(&Timestamp::now()).0
                        data-testid="note-date-day"
                        prop:value=move || draft.day.get()
                        on:input=move |ev| draft.day.set(event_target_value(&ev)) />
                    <input type="time" class=BOX_CLASS aria-label="Note time"
                        data-testid="note-date-time"
                        prop:value=move || draft.time.get()
                        on:input=move |ev| draft.time.set(event_target_value(&ev)) />
                    {is_new.then(|| view! {
                        <button type="button" class=LINK_CLASS on:click=move |_| draft.close()>
                            "Use now"
                        </button>
                    })}
                    {move || off_written().then(|| view! {
                        <button type="button" class=LINK_CLASS
                            on:click=move |_| if let Some(at) = draft.written {
                                draft.put(local_day_and_time(&at));
                            }>
                            "Use the date it was added"
                        </button>
                    })}
                }.into_any()
            } else {
                view! {
                    <button type="button" class=LINK_CLASS on:click=move |_| draft.pick()>
                        "Set an earlier date"
                    </button>
                }.into_any()
            }}
        </div>
    }
}

/// A note's date line: its date, when it was added if that is another
/// moment, "edited" when its words were changed since, and whether a token
/// wrote it. All of it is text.
#[component]
pub fn NoteDateLine(
    note: ReaderNote,
    /// Beside a collapsed note's title, where a phone has no room for
    /// more than the date.
    #[prop(optional)]
    compact: bool,
) -> impl IntoView {
    let added = note.dated_at.map(|_| {
        (
            format!("added {}", local_date(&note.created_at).strf("%b %-d, %Y")),
            format!("Added {}", format_timestamp(&note.created_at)),
        )
    });
    let edited = note
        .edited_at
        .map(|at| format!("Edited {}", format_timestamp(&at)));
    // #412 stage 2: added with an API token.
    let via = note.via_words();
    view! {
        <span class="text-xs text-stone-400 dark:text-stone-500">
            {format_timestamp(&note.at())}
            {added.map(|(words, when)| view! {
                <span class=if compact { "hidden sm:inline" } else { "" }>
                    " \u{b7} "
                    <span title=when data-testid="note-added">{words}</span>
                </span>
            })}
            {edited.map(|when| view! {
                " \u{b7} "
                <span title=when.clone() aria-label=when data-testid="note-edited">"edited"</span>
            })}
            {via.map(|words| view! {
                " \u{b7} "
                <span data-testid="note-via-token">{words}</span>
            })}
        </span>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_half_typed_day_is_refused_and_a_blank_time_is_the_start_of_the_day() {
        let day = common::when::ymd(2026, 11, 3).expect("a day");
        assert_eq!(
            read_boxes("2026-11-03", "14:32"),
            Ok((day, TimeOfDay::from_hms(14, 32, 0).expect("a time")))
        );
        assert_eq!(read_boxes("2026-11-03", ""), Ok((day, TimeOfDay::MIDNIGHT)));
        // Never read as "no date": the note would land at today unsaid.
        assert!(read_boxes("", "14:32").is_err());
        assert!(read_boxes("2026-11-03", "25:99").is_err());
        // A browser would make 1926 of it.
        assert_eq!(
            read_boxes("0026-11-03", "14:32"),
            Err("A note's date must be in 1900 or later.".to_string())
        );
    }
}
