use crate::when::{Duration, Timestamp};
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::id::{NodeId, NoteId};
use crate::mention::MentionName;

/// The colour of a note nobody gave one.
pub const DEFAULT_NOTE_COLOR: &str = "default";

fn default_note_color() -> String {
    DEFAULT_NOTE_COLOR.to_string()
}

/// A note on a node (ONTOLOGY §9.2). Every note has one: input that
/// belongs nowhere yet is a capture (`crate::capture`, #234).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Note {
    pub id: NoteId,
    pub node_id: NodeId,
    pub owner_id: String,
    pub body: String,
    /// Named palette key for the card background colour (e.g. "amber", "rose").
    /// "default" means neutral / no colour.
    #[serde(default = "default_note_color")]
    pub color: String,
    /// When the note was written. Never moved, by an edit or by anything
    /// else: a note given another date still says when it was added.
    pub created_at: Timestamp,
    /// The date its author gave it (§9.2; owner request, 2026-12-23):
    /// when what it records took place, for a note written down later.
    /// `None` for a note that stands where it was written. Read a note's
    /// place through [`Note::at`], never from one of the two dates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dated_at: Option<Timestamp>,
    /// When the row was last written, for any reason (an edit, a colour,
    /// a trip through the trash). Nothing a person reads: "edited" is
    /// [`Self::edited_at`].
    pub updated_at: Timestamp,
    /// When the note's words were last changed, if they ever were (S6d;
    /// §9.2: "the note shows that it was edited"). Only a change to the
    /// text sets it: not a colour, not a delete and restore.
    #[serde(default)]
    pub edited_at: Option<Timestamp>,
    /// Added with a personal API token (#412, stage 2), not typed in the
    /// app. Told to every reader: History says who or what wrote it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub via_token: bool,
    /// That token's name when it was used. Its author's own label, so it
    /// is told to the note's author only ([`Note::for_reader`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_token_name: Option<String>,
}

impl Note {
    /// The note's place in the chronology (§9.2): the date its author
    /// gave it, else when it was written. `place` in the API's
    /// `repo/note.rs` is the same rule in SQL.
    #[must_use]
    pub fn at(&self) -> Timestamp {
        self.dated_at.unwrap_or(self.created_at)
    }

    /// How a note added with a token says so on the page: with the
    /// token's name for its author, plainly for anyone else. `None` for a
    /// note typed in the app.
    #[must_use]
    pub fn via_words(&self) -> Option<String> {
        crate::api_token::via_words(self.via_token, self.via_token_name.as_deref())
    }

    /// The note as `reader` may be told it: the token's name only to the
    /// note's author. Every route that answers a note calls it.
    pub fn for_reader(&mut self, reader: &str) {
        if self.owner_id != reader {
            self.via_token_name = None;
        }
    }
}

/// How far ahead of the server's clock a note's date may be: a browser's
/// clock can run a little fast.
const CLOCK_SLACK: Duration = Duration::minutes(5);
/// The oldest year a note can be dated to. A guard against a slip (year
/// 0202), not a statement about history.
const OLDEST_YEAR: i32 = 1900;

/// Why a note can't carry the date `at`, or `None` when it can. A note
/// records what took place (§9.2), so its date is not in the future; what
/// is to come is an Event (§11). Names the rule, never the value.
#[must_use]
pub fn date_refusal(at: Timestamp, now: Timestamp) -> Option<&'static str> {
    if at > now + CLOCK_SLACK {
        return Some("a note's date can't be in the future; add an event for what is to come");
    }
    (at.date().year() < OLDEST_YEAR).then_some("a note's date must be in 1900 or later")
}

/// The token a note is added with (#412, stage 2), recorded on the note.
/// Set by the route from the authenticated token, never read from a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViaToken {
    pub id: uuid::Uuid,
    pub name: String,
}

/// A note as one reader may act on it (S6d): the note, and whether this
/// reader may edit it and remove it. The flags are the write routes' own
/// rules, read for the reader (`repo::note::author_may_write`,
/// `may_remove`), so a button is offered only where the call would pass.
/// They say nothing about anyone else.
///
/// A wrapper, not fields of [`Note`]: a note is also what a backup reads
/// and what the write routes answer with, where there is no reader.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReaderNote {
    #[serde(flatten)]
    pub note: Note,
    /// The reader wrote it and may still edit its node.
    #[serde(default)]
    pub may_edit: bool,
    /// That, or the reader owns the node, or is an admin.
    #[serde(default)]
    pub may_remove: bool,
    /// The people this note mentions, as this reader may know them (S9,
    /// `mention::MentionName`). A mention whose person is not here shows
    /// as unresolved.
    #[serde(default)]
    pub mentions: Vec<MentionName>,
}

/// What a note write answers with: the note, and the people it mentions
/// as the writer may know them, so the page can show the saved note
/// without reading the list again. The note's fields are at the top
/// level, as before: a page that reads only a `Note` still does.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SavedNote {
    #[serde(flatten)]
    pub note: Note,
    #[serde(default)]
    pub mentions: Vec<MentionName>,
}

impl std::ops::Deref for ReaderNote {
    type Target = Note;
    fn deref(&self) -> &Note {
        &self.note
    }
}

/// Note enriched with the parent node's title — used in the central feed.
/// `node_title` is `None` only if the node can't be read back.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FeedNote {
    #[serde(flatten)]
    pub note: ReaderNote,
    pub node_title: Option<String>,
}

/// How many days a deleted note, task or capture stays in the trash. The
/// API's daily sweep then removes it for good.
pub const TRASH_KEPT_DAYS: i64 = 30;

/// How many deleted notes the trash page is given, the last deleted first.
pub const TRASH_SHOWN: usize = 200;

/// A note in the trash, as its author is shown it (`GET /notes/trash`).
///
/// It carries no names for the people it mentions: a note in the trash
/// names nobody (S9).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TrashedNote {
    #[serde(flatten)]
    pub note: Note,
    pub node_title: String,
    pub deleted_at: Timestamp,
}

/// The answer of `GET /notes/trash`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NoteTrash {
    /// The last deleted first, at most [`TRASH_SHOWN`].
    pub notes: Vec<TrashedNote>,
    /// There are more than these.
    pub more: bool,
}

/// How long a note deleted at `deleted_at` can still be restored, in
/// words. Whole days, rounded down: the page must not promise a day the
/// sweep may take.
#[must_use]
pub fn trash_words(deleted_at: Timestamp, now: Timestamp) -> String {
    let left = (deleted_at + Duration::days(TRASH_KEPT_DAYS) - now).whole_days();
    match left {
        ..=0 => "removed for good within a day".to_string(),
        1 => "removed for good in 1 day".to_string(),
        n => format!("removed for good in {n} days"),
    }
}

/// Whether a note written before `edited_at` existed (migration 052)
/// counts as edited, and since when: the mark its page showed then, which
/// was "its row was last written three whole seconds or more after it was
/// created" (owner decision, 2026-11-14: existing marks are kept).
///
/// Some of those marks are wrong (a restore from the trash or a colour
/// change moved `updated_at` too); what really happened is not
/// recoverable. Migration 052 applies this rule in SQL, and a Postgres
/// test holds the two together; restoring an older archive applies it
/// here ([`restored_edited_at`]).
#[must_use]
pub fn legacy_edited_at(created_at: Timestamp, updated_at: Timestamp) -> Option<Timestamp> {
    ((updated_at - created_at).whole_seconds() > 2).then_some(updated_at)
}

/// A restored note's `edited_at`, from what its archive says:
/// - nothing (`None`): an archive from before the field (formats 3 to
///   10), so the legacy rule decides;
/// - null (`Some(None)`): never edited;
/// - a date: that date.
#[must_use]
pub fn restored_edited_at(
    archived: Option<Option<Timestamp>>,
    created_at: Timestamp,
    updated_at: Timestamp,
) -> Option<Timestamp> {
    match archived {
        Some(known) => known,
        None => legacy_edited_at(created_at, updated_at),
    }
}

/// Request body for creating a new note.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, Validate)]
pub struct CreateNoteRequest {
    #[garde(length(min = 1, max = 10000))]
    pub body: String,
    /// Palette key: "default" | "amber" | "rose" | "lime" | "sky" | "violet".
    #[garde(length(min = 1, max = 20))]
    #[serde(default = "default_note_color")]
    pub color: String,
    /// The date to file the note under, when it isn't now
    /// ([`Note::dated_at`]; the routes check [`date_refusal`]).
    #[garde(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dated_at: Option<Timestamp>,
}

/// `POST /notes`: a note on a node, chosen in the request. A note always
/// has a node (§9.2); quick thoughts go to a capture (#234).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, Validate)]
pub struct CreateFeedNoteRequest {
    #[garde(dive)]
    #[serde(flatten)]
    pub note: CreateNoteRequest,
    #[garde(skip)]
    pub node_id: NodeId,
}

/// Sort order for the notes feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum NoteSort {
    /// Newest first (default), by the note's date ([`Note::at`]).
    #[default]
    Newest,
    /// Oldest first, by the same date.
    Oldest,
    /// Most recently edited first: by the date a note's words last
    /// changed, or the date it was written if they never did. The wire
    /// value stays `updated`.
    Updated,
}

impl NoteSort {
    /// Parse the `sort` query value; anything unrecognized falls back to `Newest`.
    #[must_use]
    pub fn from_param(s: Option<&str>) -> Self {
        match s {
            Some("oldest") => Self::Oldest,
            Some("updated") => Self::Updated,
            _ => Self::Newest,
        }
    }
}

/// Query parameters for the notes feed (filter + sort); all optional.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct NoteFeedParams {
    /// Filter to a specific node (UUID string).
    pub node_id: Option<String>,
    /// Lower bound on the note's date, [`Note::at`], included: an instant
    /// (RFC 3339), or a day (`YYYY-MM-DD`, UTC).
    pub from: Option<String>,
    /// Upper bound on the note's date, [`Note::at`]: an instant (RFC 3339),
    /// not included, or a day (`YYYY-MM-DD`, UTC), all of it included.
    pub to: Option<String>,
    /// Case-insensitive substring filter on the note body.
    pub q: Option<String>,
    /// Sort order: `newest` (default) | `oldest` | `updated`.
    pub sort: Option<String>,
    /// 1-based page number (default 1).
    pub page: Option<u32>,
    /// Rows per page (default 200, server-clamped to 1000).
    pub per_page: Option<u32>,
}

/// Request body for editing an existing note.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, Validate)]
pub struct UpdateNoteRequest {
    #[garde(length(min = 1, max = 10000))]
    pub body: String,
    /// Palette key for the note background.
    #[garde(length(min = 1, max = 20))]
    #[serde(default = "default_note_color")]
    pub color: String,
    /// The note's date ([`Note::dated_at`]). Absent = leave it (a tab
    /// from before the field), null = back to when it was written, a
    /// value = that date.
    #[garde(skip)]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::task::deser_double_opt"
    )]
    pub dated_at: Option<Option<Timestamp>>,
}

/// Shown when a note has no text to use as its collapsed title.
pub const UNTITLED_NOTE: &str = "Untitled note";

/// The one-line title shown for a collapsed note: its first non-empty line
/// with Markdown syntax stripped (`## Meeting **notes**` → `Meeting notes`).
/// Truncation is left to CSS so it adapts to the available width.
#[must_use]
pub fn note_title(body: &str) -> String {
    body.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !is_fence_or_rule(line))
        .map(plain_line)
        .find(|text| !text.is_empty())
        .unwrap_or_else(|| UNTITLED_NOTE.to_string())
}

/// One line of Markdown as the text a reader sees: block marks (heading
/// `#`s, `>`, list markers) and inline marks gone, links reduced to what
/// they show. The one stripper for a note's title and a body's plain
/// preview (#281, 3.4).
pub(crate) fn plain_line(line: &str) -> String {
    clean_inline(strip_block_prefix(line))
}

/// Code-fence delimiters (```` ``` ````, `~~~`) and thematic breaks (`---`,
/// `***`, `___`, spaced variants) carry no title text.
pub(crate) fn is_fence_or_rule(line: &str) -> bool {
    if line.starts_with("```") || line.starts_with("~~~") {
        return true;
    }
    let marks: Vec<char> = line.chars().filter(|c| !c.is_whitespace()).collect();
    marks.len() >= 3
        && marks
            .first()
            .is_some_and(|&m| matches!(m, '-' | '*' | '_') && marks.iter().all(|&c| c == m))
}

/// Strip leading block syntax — headings, quotes, list and task markers —
/// repeatedly, so nested forms like `> - [ ] item` reduce to `item`.
fn strip_block_prefix(mut line: &str) -> &str {
    loop {
        let before = line;
        line = line.trim_start();
        if let Some(rest) = line.strip_prefix('#') {
            let rest = rest.trim_start_matches('#');
            // `#tag` is not a heading — only `#`s followed by a space (or nothing).
            if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                line = rest;
            }
        }
        if let Some(rest) = line.strip_prefix('>') {
            line = rest;
        }
        for marker in ["- ", "* ", "+ "] {
            if let Some(rest) = line.strip_prefix(marker) {
                line = rest;
            }
        }
        let digits = line.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 {
            // ASCII digits are one byte each, so `digits` is a char boundary.
            let rest = line.get(digits..).unwrap_or_default();
            if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
                line = rest;
            }
        }
        for task in ["[ ] ", "[x] ", "[X] "] {
            if let Some(rest) = line.strip_prefix(task) {
                line = rest;
            }
        }
        if line == before {
            return line.trim();
        }
    }
}

/// Reduce inline Markdown to its visible text: links/images/wikilinks keep
/// their label, emphasis and code marks go, whitespace collapses.
fn clean_inline(line: &str) -> String {
    let unlinked = strip_links(line);
    let mut text = unlinked;
    for mark in ["**", "__", "~~", "`"] {
        text = text.replace(mark, "");
    }
    let text = strip_lone_emphasis(&text);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `[[target|display]]` → display, `[[target]]` → target,
/// `![alt](url)` → alt, `[text](url)` → text. Anything else is kept verbatim.
fn strip_links(line: &str) -> String {
    // Wiki links first, by the one scanner (#281, 3.1).
    let unlinked = crate::wikilink::replace_wikilinks(line, |link| link.display.to_string());
    let mut out = String::with_capacity(unlinked.len());
    let mut rest = unlinked.as_str();
    while !rest.is_empty() {
        // Images and links both keep their bracketed text.
        let after_open = rest.strip_prefix("![").or_else(|| rest.strip_prefix('['));
        if let Some(after) = after_open
            && let Some(close) = after.find("](")
            && let Some(url_len) = after.get(close + 2..).and_then(|u| u.find(')'))
        {
            out.push_str(after.get(..close).unwrap_or_default());
            rest = after.get(close + 2 + url_len + 1..).unwrap_or_default();
            continue;
        }
        let mut chars = rest.chars();
        if let Some(c) = chars.next() {
            out.push(c);
        }
        rest = chars.as_str();
    }
    out
}

/// Remove single `*` / `_` used as emphasis — i.e. touching a word boundary on
/// one side — while keeping them inside words (`snake_case`, `2*3`).
fn strip_lone_emphasis(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let is_word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric());
    chars
        .iter()
        .enumerate()
        .filter(|&(i, &c)| {
            if c != '*' && c != '_' {
                return true;
            }
            let prev = i.checked_sub(1).and_then(|p| chars.get(p));
            let next = chars.get(i + 1);
            // Keep only when flanked by word characters on both sides.
            is_word(prev) && is_word(next)
        })
        .map(|(_, &c)| c)
        .collect()
}

#[cfg(test)]
mod edited_tests {
    use super::*;

    fn at(secs: i64, millis: i64) -> Timestamp {
        let base = Timestamp::utc(2026, 3, 1, 9, 0, 0).expect("a date");
        base + Duration::seconds(secs) + Duration::milliseconds(millis)
    }

    /// The old page showed "edited" when the whole seconds between the two
    /// dates were more than 2: from 3.000 s, not from 2.001 s.
    #[test]
    fn a_legacy_note_counts_as_edited_from_three_whole_seconds() {
        let created = at(0, 0);
        assert_eq!(legacy_edited_at(created, created), None);
        assert_eq!(legacy_edited_at(created, at(2, 0)), None);
        assert_eq!(legacy_edited_at(created, at(2, 999)), None);
        assert_eq!(legacy_edited_at(created, at(3, 0)), Some(at(3, 0)));
        assert_eq!(legacy_edited_at(created, at(3600, 0)), Some(at(3600, 0)));
        // A clock that ran backwards marks nothing.
        assert_eq!(legacy_edited_at(at(10, 0), created), None);
    }

    #[test]
    fn a_restored_note_takes_what_its_archive_says_about_edits() {
        let (created, later) = (at(0, 0), at(60, 0));
        // An archive from before the field: the legacy rule.
        assert_eq!(restored_edited_at(None, created, later), Some(later));
        assert_eq!(restored_edited_at(None, created, created), None);
        // An archive that says "never edited" is believed, whatever
        // `updated_at` did (a recolour moved it).
        assert_eq!(restored_edited_at(Some(None), created, later), None);
        // And one that names a date keeps it.
        let edited = at(30, 0);
        assert_eq!(
            restored_edited_at(Some(Some(edited)), created, later),
            Some(edited)
        );
    }

    #[test]
    fn a_notes_date_is_never_in_the_future() {
        let now = at(0, 0);
        assert_eq!(date_refusal(now, now), None);
        assert_eq!(date_refusal(at(-86_400 * 400, 0), now), None);
        // A browser's clock may run a little ahead of the server's.
        assert_eq!(date_refusal(at(300, 0), now), None);
        assert!(date_refusal(at(301, 0), now).is_some_and(|why| why.contains("future")));
        // A slip of the keyboard, not a date.
        let slip = Timestamp::utc(202, 1, 1, 0, 0, 0).expect("a date");
        assert!(date_refusal(slip, now).is_some_and(|why| why.contains("1900")));
        let oldest = Timestamp::utc(1900, 1, 1, 0, 0, 0).expect("a date");
        assert_eq!(date_refusal(oldest, now), None);
    }

    /// An edit from a tab that doesn't know the field must not take a
    /// note's date away: absent and null are two different things.
    #[test]
    fn an_edit_says_nothing_about_the_date_or_clears_it_or_sets_it() {
        let read = |date: &str| {
            serde_json::from_str::<UpdateNoteRequest>(&format!(r#"{{"body":"x"{date}}}"#))
                .expect("a request")
                .dated_at
        };
        assert_eq!(read(""), None);
        assert_eq!(read(r#","dated_at":null"#), Some(None));
        assert_eq!(
            read(r#","dated_at":"2026-03-01T09:00:00Z""#),
            Some(Some(at(0, 0)))
        );
        let silent = UpdateNoteRequest {
            body: "x".into(),
            color: "default".into(),
            dated_at: None,
        };
        let sent = serde_json::to_value(&silent).expect("json");
        assert!(sent.get("dated_at").is_none(), "{sent}");
    }

    #[test]
    fn a_tokens_name_is_told_to_the_notes_author_only() {
        let mut note = Note {
            id: NoteId(uuid::Uuid::from_u128(1)),
            node_id: NodeId(uuid::Uuid::from_u128(2)),
            owner_id: "alice".into(),
            body: "hello".into(),
            color: "default".into(),
            created_at: at(0, 0),
            updated_at: at(0, 0),
            edited_at: None,
            dated_at: None,
            via_token: true,
            via_token_name: Some("Muse".into()),
        };
        let mut theirs = note.clone();
        note.for_reader("alice");
        assert_eq!(note.via_token_name.as_deref(), Some("Muse"));
        theirs.for_reader("bob");
        assert!(theirs.via_token && theirs.via_token_name.is_none());
        assert_eq!(
            note.via_words().as_deref(),
            Some("via API token \u{201c}Muse\u{201d}")
        );
        assert_eq!(theirs.via_words().as_deref(), Some("via an API token"));
        let json = serde_json::to_value(&theirs).expect("json");
        assert_eq!(json["via_token"], true);
        assert!(json.get("via_token_name").is_none());
        // A note typed in the app says nothing of tokens.
        theirs.via_token = false;
        let json = serde_json::to_value(&theirs).expect("json");
        assert!(json.get("via_token").is_none());
        assert_eq!(theirs.via_words(), None);
    }

    #[test]
    fn a_readers_note_is_the_note_with_two_flags_beside_it() {
        let note = Note {
            id: NoteId(uuid::Uuid::from_u128(1)),
            node_id: NodeId(uuid::Uuid::from_u128(2)),
            owner_id: "alice".into(),
            body: "hello".into(),
            color: "default".into(),
            created_at: at(0, 0),
            updated_at: at(0, 0),
            edited_at: None,
            dated_at: None,
            via_token: false,
            via_token_name: None,
        };
        let reader = ReaderNote {
            mentions: Vec::new(),
            note: note.clone(),
            may_edit: true,
            may_remove: false,
        };
        let json = serde_json::to_value(&reader).expect("json");
        assert_eq!(
            json["body"], "hello",
            "flat: an older page reads it as a note"
        );
        assert_eq!(json["may_edit"], true);
        assert_eq!(json["may_remove"], false);
        assert_eq!(reader.body, "hello", "and it derefs to the note");
        // A note without the new fields (an answer cached by an older
        // release) reads as unedited, with nothing offered.
        let old = serde_json::json!({
            "id": note.id, "node_id": note.node_id, "owner_id": "alice",
            "body": "hello", "created_at": note.created_at,
            "updated_at": note.updated_at,
        });
        let read: ReaderNote = serde_json::from_value(old).expect("an older answer");
        assert_eq!(read.edited_at, None);
        assert!(!read.may_edit && !read.may_remove);
    }
}

#[cfg(test)]
mod tests {
    use super::{UNTITLED_NOTE, note_title};

    #[test]
    fn a_wiki_link_reads_as_what_it_shows() {
        // One scanner for every reader (#281, 3.1): the shown part is
        // trimmed here too, and an empty one falls back to the title.
        assert_eq!(
            note_title("Ask [[Alice Smith| Alice ]] today"),
            "Ask Alice today"
        );
        assert_eq!(note_title("About [[Project X|]]"), "About Project X");
        assert_eq!(note_title("[[Plain]] link"), "Plain link");
    }

    #[test]
    fn uses_the_first_non_empty_line() {
        assert_eq!(note_title("\n\n  Groceries  \n- milk\n- eggs"), "Groceries");
    }

    #[test]
    fn strips_heading_and_emphasis_marks() {
        assert_eq!(note_title("## Meeting **notes**"), "Meeting notes");
        assert_eq!(
            note_title("# _Ideas_ for ~~v2~~ `graph`"),
            "Ideas for v2 graph"
        );
        assert_eq!(note_title("### __Bold__ and *em*"), "Bold and em");
    }

    #[test]
    fn strips_list_quote_and_task_markers() {
        assert_eq!(note_title("- first item"), "first item");
        assert_eq!(note_title("* starred item"), "starred item");
        assert_eq!(note_title("+ plus item"), "plus item");
        assert_eq!(note_title("1. numbered"), "numbered");
        assert_eq!(note_title("> quoted line"), "quoted line");
        assert_eq!(note_title("- [ ] todo item"), "todo item");
        assert_eq!(note_title("- [x] done item"), "done item");
    }

    #[test]
    fn links_images_and_wikilinks_keep_their_text() {
        assert_eq!(
            note_title("See [the docs](https://x.example/a)"),
            "See the docs"
        );
        assert_eq!(
            note_title("![diagram](img.png) overview"),
            "diagram overview"
        );
        assert_eq!(note_title("Ref [[Graph Layout]]"), "Ref Graph Layout");
        assert_eq!(note_title("Ref [[Graph Layout|layout]]"), "Ref layout");
    }

    #[test]
    fn keeps_underscores_and_asterisks_inside_words() {
        assert_eq!(
            note_title("rename snake_case_name"),
            "rename snake_case_name"
        );
        assert_eq!(note_title("2*3 = 6"), "2*3 = 6");
    }

    #[test]
    fn skips_fences_and_rules_before_real_text() {
        assert_eq!(note_title("```\nlet x = 1;\n```"), "let x = 1;");
        assert_eq!(note_title("---\nAfter the rule"), "After the rule");
    }

    #[test]
    fn collapses_whitespace() {
        assert_eq!(note_title("  lots   of\tspace  "), "lots of space");
    }

    #[test]
    fn empty_or_markup_only_body_gets_a_placeholder() {
        assert_eq!(note_title(""), UNTITLED_NOTE);
        assert_eq!(note_title("   \n\n"), UNTITLED_NOTE);
        assert_eq!(note_title("## \n**  **"), UNTITLED_NOTE);
    }

    #[test]
    fn the_trash_never_promises_a_day_it_may_not_have() {
        let deleted = crate::when::Timestamp::utc(2026, 12, 1, 12, 0, 0).expect("a date");
        let after = |d: crate::when::Duration| super::trash_words(deleted, deleted + d);
        assert_eq!(
            after(crate::when::Duration::ZERO),
            "removed for good in 30 days"
        );
        assert_eq!(
            after(crate::when::Duration::minutes(1)),
            "removed for good in 29 days"
        );
        assert_eq!(
            after(crate::when::Duration::days(29)),
            "removed for good in 1 day"
        );
        assert_eq!(
            after(crate::when::Duration::days(29) + crate::when::Duration::hours(1)),
            "removed for good within a day"
        );
        // Past its day, waiting for the daily sweep.
        assert_eq!(
            after(crate::when::Duration::days(31)),
            "removed for good within a day"
        );
    }
}
