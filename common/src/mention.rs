//! Mentions of People in text (S9, #360; ONTOLOGY §7.3 and §14).
//!
//! A mention is written `@[Ada Lovelace](person:<id>)`. **The id is the
//! identity.** The label is what the author saw when they picked the
//! person: it keeps the raw text readable, and it is what shows when the
//! mention can't be resolved. It is never used to find anyone.
//!
//! This module is the one reader of that syntax, as [`crate::wikilink`]
//! is for `[[Title]]`: the API's sync, the renderer, the picker and the
//! plain-text views all go through [`mentions`]. Who may make a mention,
//! and to whom a person is named, are the API's rules
//! (`api/src/repo/mention.rs`); nothing here decides that.
//!
//! The page shows a mention only where this scanner **and** the Markdown
//! parser read one (`ui/src/mention.rs`). Where they differ (a token in
//! an image's alt text, or inside raw HTML) a row may exist and the page
//! names nobody there: it can understate, never the other way. (The
//! page takes its mentions from this scanner's reading of the text as
//! written, and finds each again by position once the wiki links are
//! written as HTML. It never scans the rewritten text.)

use crate::when::Timestamp;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::id::{NodeId, NoteId, PersonId, TaskId};
use crate::node::NodeType;
use crate::wikilink::{code_ranges, covered, wikilinks};

/// What opens a mention, and what sits between its label and its id.
const OPEN: &str = "@[";
const MIDDLE: &str = "](person:";
/// A UUID as this app writes one: 36 characters, lower case, hyphenated.
const ID_LEN: usize = 36;

/// One `@[label](person:id)` in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mention<'a> {
    /// Byte range of the whole token in the source, `@` included.
    pub range: Range<usize>,
    pub person_id: PersonId,
    /// The name as it was written, trimmed. Never empty.
    pub label: &'a str,
}

/// Every mention in `text`, in order. The one scanner.
///
/// - `@[label](person:id)`, on one line.
/// - The label is not empty and holds no `[`, `]`, backtick, backslash
///   or `<` ([`mention_token`] never writes one).
/// - The id has one spelling: 36 characters, lower case, hyphenated.
///   An upper-case or braced UUID is plain text. One spelling means two
///   tokens for one person can't look different to the sync and the
///   same to the renderer.
/// - Nothing inside code is a mention, and nothing inside a wiki link
///   (`[[a|@[b](person:…)]]` is the wiki link's display text).
#[must_use]
pub fn mentions(text: &str) -> Vec<Mention<'_>> {
    let mut off_limits = code_ranges(text);
    off_limits.extend(wikilinks(text).into_iter().map(|link| link.range));
    // A binary search, not a look through every range for every `@[`:
    // this runs on every save, on up to a megabyte.
    let skipped = covered(&off_limits);
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(rel) = text.get(from..).and_then(|rest| rest.find(OPEN)) {
        let open = from + rel;
        let label_start = open + OPEN.len();
        from = label_start;
        if skipped(open) {
            continue;
        }
        let Some(token) = token_at(text, open) else {
            continue;
        };
        from = token.range.end;
        found.push(token);
    }
    found
}

/// The mention that starts at byte `open` (an `@[`), if it is one.
fn token_at(text: &str, open: usize) -> Option<Mention<'_>> {
    let label_start = open + OPEN.len();
    let rest = text.get(label_start..)?;
    // The label ends at the first `]`. A `[`, a backtick, a backslash,
    // a `<` or a line break (a lone CR too: a text box makes it a line
    // feed) before it means this is not a mention, and
    // the look stops there: never to the end of a long line for each
    // `@[` on it. (A backslash: Markdown would read `\]` as part of the
    // label. A `<`: Markdown would read a tag there, and a tag's own
    // text can hold a `]`. The page shows a mention only where both
    // readers agree.)
    let label_len = rest.find([']', '[', '`', '\\', '<', '\n', '\r'])?;
    if !rest.get(label_len..)?.starts_with(']') {
        return None;
    }
    let raw_label = rest.get(..label_len)?;
    let label = raw_label.trim();
    if label.is_empty() {
        return None;
    }
    let after_label = rest.get(label_len..)?;
    let id_and_more = after_label.strip_prefix(MIDDLE)?;
    let id = id_and_more.get(..ID_LEN)?;
    if !id_and_more.get(ID_LEN..)?.starts_with(')') {
        return None;
    }
    let person_id = canonical_id(id)?;
    let end = label_start + label_len + MIDDLE.len() + ID_LEN + 1;
    Some(Mention {
        range: open..end,
        person_id,
        label,
    })
}

/// `id` as a person id, if it is spelled the one way this app spells it.
fn canonical_id(id: &str) -> Option<PersonId> {
    let parsed = Uuid::parse_str(id).ok()?;
    (parsed.hyphenated().to_string() == id).then_some(PersonId(parsed))
}

/// `text` with each mention replaced by what `shown` returns for it.
/// Everything else is copied as it is, code included.
pub fn replace_mentions(text: &str, mut shown: impl FnMut(&Mention<'_>) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for mention in mentions(text) {
        out.push_str(text.get(at..mention.range.start).unwrap_or_default());
        out.push_str(&shown(&mention));
        at = mention.range.end;
    }
    out.push_str(text.get(at..).unwrap_or_default());
    out
}

/// One piece of a one-line text (#426): words, or a mention.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece<'a> {
    Text(&'a str),
    Mention(Mention<'a>),
}

/// `text` cut at its mentions, in order, for a place that renders the
/// words itself and puts each mention's name beside them as plain text
/// (a task's title). The pieces put back together are `text`. Words
/// between two mentions are one piece, empty ones are left out.
///
/// SECURITY: a name is never written into the words, so nothing the
/// writer typed around a mention (an open HTML attribute, a link) can
/// take it in. Emphasis that spans a mention is lost: each piece is
/// rendered on its own.
#[must_use]
pub fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    for mention in mentions(text) {
        if let Some(words) = text.get(at..mention.range.start).filter(|w| !w.is_empty()) {
            out.push(Piece::Text(words));
        }
        at = mention.range.end;
        out.push(Piece::Mention(mention));
    }
    if let Some(words) = text.get(at..).filter(|w| !w.is_empty()) {
        out.push(Piece::Text(words));
    }
    out
}

/// The people `text` mentions: each once, in order of first mention.
#[must_use]
pub fn mentioned_ids(text: &str) -> Vec<PersonId> {
    let mut ids = Vec::new();
    for mention in mentions(text) {
        if !ids.contains(&mention.person_id) {
            ids.push(mention.person_id);
        }
    }
    ids
}

/// The people `after` mentions **more often** than `before` did: the
/// mentions a save added, when `before` is the text as it was and
/// `after` the text being saved.
///
/// SECURITY: this is what "the saver made the mention" means. A token
/// that was in the text already was put there by an earlier save,
/// perhaps someone else's: a co-editor can plant a token with the id of
/// another account's person (hidden in a comment, say), and that
/// person's owner saving the body afterwards must not make it real.
/// Counted, not just "new": the owner mentioning that person themself,
/// with a second token, adds one and is counted.
#[must_use]
pub fn added_mentions(before: &str, after: &str) -> Vec<PersonId> {
    use std::collections::HashMap;
    let now = mentions(after);
    if now.is_empty() {
        return Vec::new();
    }
    let mut had: HashMap<PersonId, usize> = HashMap::new();
    for m in mentions(before) {
        *had.entry(m.person_id).or_default() += 1;
    }
    let mut has: HashMap<PersonId, usize> = HashMap::new();
    let mut added = Vec::new();
    for m in now {
        let count = has.entry(m.person_id).or_default();
        *count += 1;
        if *count > had.get(&m.person_id).copied().unwrap_or(0) && !added.contains(&m.person_id) {
            added.push(m.person_id);
        }
    }
    added
}

/// `name` as a label: the characters the token's syntax needs are
/// replaced, line breaks and control characters become spaces, and runs
/// of white space collapse. A name with nothing left is "person".
#[must_use]
pub fn mention_label(name: &str) -> String {
    let swapped: String = name
        .chars()
        .map(|c| match c {
            '[' | '<' => '(',
            ']' | '>' => ')',
            '`' => '\'',
            '\\' | '|' => '/',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let label = swapped.split_whitespace().collect::<Vec<_>>().join(" ");
    if label.is_empty() {
        "person".to_string()
    } else {
        label
    }
}

/// The token for a mention of the person `id`, labelled with `name`.
/// [`mentions`] reads back what this writes, for any name.
#[must_use]
pub fn mention_token(name: &str, id: PersonId) -> String {
    format!(
        "{OPEN}{}{MIDDLE}{})",
        mention_label(name),
        id.0.hyphenated()
    )
}

/// `text` with every mention reduced to `@label`: for a place that
/// shows text as plain words and has no names to resolve (a search
/// snippet, an excerpt).
#[must_use]
pub fn plain(text: &str) -> String {
    replace_mentions(text, |m| format!("@{}", m.label))
}

/// `text` with each mention replaced by the name its reader is told
/// (`names`, as answered with the text), or by `@label` where they are
/// told none: for a place that shows a text as plain words (the bell's
/// line for a task, #426). The result is text, never HTML.
#[must_use]
pub fn with_names(text: &str, names: &[MentionName]) -> String {
    replace_mentions(text, |m| {
        names
            .iter()
            .find(|n| n.person_id == m.person_id)
            .map_or_else(|| format!("@{}", m.label), |n| n.display_name.clone())
    })
}

/// Whether an `input` event of this `inputType` is the person typing:
/// a character put in or taken out at the cursor. A paste, a drop, an
/// undo or a redo changes the text too, and can leave the cursor at the
/// end of an `@bob` nobody just typed: the picker then shows its list
/// with nobody ready, as it does when the cursor is moved there. An
/// event with no type (a script set the value) is not typing.
#[must_use]
pub fn typed_by(input_type: &str) -> bool {
    matches!(
        input_type,
        "insertText" | "insertCompositionText" | "insertFromComposition"
    ) || input_type.starts_with("deleteContent")
        || input_type.starts_with("deleteWord")
}

/// JavaScript counts string positions in UTF-16 code units and Rust in
/// UTF-8 bytes. Slicing by a UTF-16 offset can land inside a character
/// and panic (right after an emoji, a dash, a curly quote); in the
/// browser that panic stops every later keystroke. Every cursor value
/// from `selectionStart` goes through this before it indexes `text`.
#[must_use]
pub fn utf16_to_utf8_offset(text: &str, utf16_offset: usize) -> usize {
    let mut utf16_count = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        if utf16_count >= utf16_offset {
            return byte_idx;
        }
        utf16_count += ch.len_utf16();
    }
    text.len()
}

/// The inverse: a UTF-8 byte offset as a UTF-16 offset, for
/// `setSelectionRange`. An offset inside a character counts up to the
/// start of that character.
#[must_use]
pub fn utf8_to_utf16_offset(text: &str, byte_offset: usize) -> usize {
    let mut cut = byte_offset.min(text.len());
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text.get(..cut).unwrap_or_default().encode_utf16().count()
}

/// The longest thing typed after `@` that the picker still follows.
/// Past it, the `@` was not the start of a mention.
pub const MAX_QUERY_CHARS: usize = 40;

/// A mention being typed: where its `@` is, and what follows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionQuery {
    /// Byte offset of the `@`.
    pub at: usize,
    /// What is typed between the `@` and the cursor. May be empty.
    pub query: String,
}

/// The mention being typed at the cursor, if any. `cursor` is a UTF-16
/// offset, as `selectionStart` gives it.
///
/// - The `@` is on the cursor's line, at the start of the text or after
///   white space or an opening bracket or quote. So an email address
///   typed in text (`ada@example.com`) opens nothing.
/// - What follows may hold spaces (names do), but does not start with
///   one, does not start a token (`@[`), and is at most
///   [`MAX_QUERY_CHARS`] long.
/// - Not inside code.
#[must_use]
pub fn mention_query_at(text: &str, cursor: usize) -> Option<MentionQuery> {
    let cut = utf16_to_utf8_offset(text, cursor);
    let before = text.get(..cut)?;
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let line = before.get(line_start..)?;
    let at = line_start + line.rfind('@')?;
    let query = before.get(at + 1..)?;
    let opens = before.get(..at)?.chars().next_back().is_none_or(|c| {
        c.is_whitespace() || matches!(c, '(' | '[' | '{' | '"' | '\'' | '\u{201c}' | '\u{2018}')
    });
    if !opens
        || query.starts_with(char::is_whitespace)
        || query.starts_with('[')
        || query.chars().count() > MAX_QUERY_CHARS
        || code_ranges(text).iter().any(|r| r.contains(&at))
    {
        return None;
    }
    Some(MentionQuery {
        at,
        query: query.to_string(),
    })
}

/// A pick, as an edit of the text box: replace the UTF-16 range
/// `from..to` (the `@` and what was typed after it) with `insert`.
/// Given to the browser as one edit, it can be undone with Ctrl+Z.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionEdit {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

/// The edit that puts a mention of the person picked where the mention
/// being typed is (`typed`, from [`mention_query_at`] at this `cursor`).
/// A space follows the token unless white space is there already.
#[must_use]
pub fn mention_edit(
    text: &str,
    typed: &MentionQuery,
    cursor: usize,
    name: &str,
    id: PersonId,
) -> MentionEdit {
    let cut = utf16_to_utf8_offset(text, cursor).max(typed.at);
    let tail = text.get(cut..).unwrap_or_default();
    let space = if tail.starts_with(char::is_whitespace) {
        ""
    } else {
        " "
    };
    MentionEdit {
        from: utf8_to_utf16_offset(text, typed.at),
        to: utf8_to_utf16_offset(text, cut),
        insert: format!("{}{space}", mention_token(name, id)),
    }
}

/// `text` after [`mention_edit`], and the UTF-16 cursor position after
/// what was put in.
#[must_use]
pub fn insert_mention(
    text: &str,
    typed: &MentionQuery,
    cursor: usize,
    name: &str,
    id: PersonId,
) -> (String, usize) {
    let edit = mention_edit(text, typed, cursor, name, id);
    let head = text
        .get(..utf16_to_utf8_offset(text, edit.from))
        .unwrap_or_default();
    let tail = text
        .get(utf16_to_utf8_offset(text, edit.to)..)
        .unwrap_or_default();
    let out = format!("{head}{}{tail}", edit.insert);
    let cursor = utf8_to_utf16_offset(&out, head.len() + edit.insert.len());
    (out, cursor)
}

/// How a person matches what is typed after `@`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PickerMatch {
    /// A word of their name starts with it: they are who was meant, and
    /// the first such person is ready for Enter.
    Name,
    /// One of their email addresses starts with it: listed, never ready.
    Email,
}

/// Whether a person is offered for `query`, and how.
///
/// Only the name (from the start of any of its words) and the start of
/// an email address count. Not a company, a phone number or the middle
/// of anything: "lunch @12" must not offer whoever has 12 in a phone
/// number, with Enter then putting them into a text others read. An
/// empty query offers everyone, with nobody ready.
#[must_use]
pub fn picker_match(display_name: &str, emails: &[&str], query: &str) -> Option<PickerMatch> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Some(PickerMatch::Name);
    }
    let name = display_name.to_lowercase();
    let at_a_word = name
        .char_indices()
        .filter(|(i, _)| {
            name.get(..*i)
                .and_then(|before| before.chars().next_back())
                .is_none_or(|c| !c.is_alphanumeric())
        })
        .any(|(i, _)| name.get(i..).is_some_and(|rest| rest.starts_with(&query)));
    if at_a_word {
        return Some(PickerMatch::Name);
    }
    emails
        .iter()
        .any(|e| e.trim().to_lowercase().starts_with(&query))
        .then_some(PickerMatch::Email)
}

/// `byte_offset`, moved to the end of the mention it is inside of, if
/// it is strictly inside one. Text put in at a point inside a token (a
/// pasted image's placeholder) would un-make the mention.
#[must_use]
pub fn outside_a_token(text: &str, byte_offset: usize) -> usize {
    mentions(text)
        .into_iter()
        .find(|m| m.range.start < byte_offset && byte_offset < m.range.end)
        .map_or(byte_offset, |m| m.range.end)
}

// ── What the API answers with ──────────────────────────────────────────

/// A person a text mentions, as its reader may know them: the name, and
/// whether the person is the reader's own (then the mention is a link
/// to their page). Nothing else of the person, for anyone: a reader who
/// is not their owner gets the name and no more (ONTOLOGY §14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MentionName {
    /// The id the text's token holds. After a merge that can be the id
    /// of the person who went (an alias of the one kept, S8c).
    pub person_id: PersonId,
    pub display_name: String,
    pub mine: bool,
    /// The reader's own person this token now stands for, when
    /// `person_id` is an alias: where the mention's link leads. Never
    /// set for anyone but the person's owner, and absent from the answer
    /// when unset: another reader gets the three fields above and no
    /// more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links_to: Option<PersonId>,
}

impl MentionName {
    /// The person's own page, for their owner: where a mention links.
    #[must_use]
    pub fn link_target(&self) -> PersonId {
        self.links_to.unwrap_or(self.person_id)
    }
}

/// "Mentioned in": one node that mentions a person, in its body, in its
/// notes, in its tasks' titles (#426), or several. Only nodes the reader
/// can open are listed; `notes` and `tasks` count only those not in the
/// trash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PersonMention {
    pub node_id: NodeId,
    pub node_title: String,
    pub node_type: NodeType,
    pub in_body: bool,
    pub notes: u32,
    /// Tasks of the node whose title mentions the person (#426). 0 from
    /// an answer of a release before it.
    #[serde(default)]
    pub tasks: u32,
    /// The node's Brief mentions the person (#426, slice 2). False from
    /// an answer of a release before it.
    #[serde(default)]
    pub in_brief: bool,
}

/// One stored mention, as a backup holds it: a person, and the node
/// body, the note, the task title or the Brief that mentions them
/// (exactly one of the four; a task's from format 24, a Brief's from
/// format 25, #426).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BackupMention {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_id: Option<NoteId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    /// The node whose Brief mentions the person (#426, slice 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief_node_id: Option<NodeId>,
    pub person_id: PersonId,
}

/// One alias, as a backup holds it (S8c): the id of a person who was
/// merged into another, and the person kept. A mention token with the
/// old id stands for the kept person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BackupAlias {
    pub old_id: PersonId,
    pub person_id: PersonId,
    pub merged_at: Timestamp,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_line_names_whom_its_reader_is_told_and_no_one_else() {
        let ada = PersonId(uuid::Uuid::from_u128(1));
        let bo = PersonId(uuid::Uuid::from_u128(2));
        let text = format!(
            "Call {} and {}",
            mention_token("Ada (old)", ada),
            mention_token("Bo", bo)
        );
        let told = [MentionName {
            person_id: ada,
            display_name: "Ada Lovelace".into(),
            mine: true,
            links_to: None,
        }];
        assert_eq!(with_names(&text, &told), "Call Ada Lovelace and @Bo");
        assert_eq!(with_names(&text, &[]), "Call @Ada (old) and @Bo");
    }

    #[test]
    fn a_title_is_cut_at_its_mentions_and_put_back_whole() {
        let ada = PersonId(uuid::Uuid::from_u128(1));
        let bo = PersonId(uuid::Uuid::from_u128(2));
        let text = format!(
            "Call {} and {}{} about `{}`",
            mention_token("Ada", ada),
            mention_token("Bo", bo),
            mention_token("Ada", ada),
            mention_token("Code", bo)
        );
        let got = pieces(&text);
        let shape: Vec<String> = got
            .iter()
            .map(|p| match p {
                Piece::Text(t) => format!("T:{t}"),
                Piece::Mention(m) => format!("M:{}", m.label),
            })
            .collect();
        assert_eq!(
            shape,
            [
                "T:Call ",
                "M:Ada",
                "T: and ",
                "M:Bo",
                "M:Ada",
                &format!(" about `{}`", mention_token("Code", bo)).replacen(' ', "T: ", 1),
            ]
        );
        let whole: String = got
            .iter()
            .map(|p| match p {
                Piece::Text(t) => (*t).to_string(),
                Piece::Mention(m) => text[m.range.clone()].to_string(),
            })
            .collect();
        assert_eq!(whole, text);
        assert_eq!(pieces(""), []);
        assert_eq!(pieces("no one"), [Piece::Text("no one")]);
        assert_eq!(pieces(&mention_token("Ada", ada)).len(), 1);
    }

    const ADA: &str = "3f2a6b10-7c1d-4e2f-8a9b-0c1d2e3f4a5b";
    const BEA: &str = "11111111-2222-4333-8444-555555555555";

    fn id(s: &str) -> PersonId {
        PersonId(Uuid::parse_str(s).expect("uuid"))
    }

    fn found(text: &str) -> Vec<(String, PersonId)> {
        mentions(text)
            .into_iter()
            .map(|m| (m.label.to_string(), m.person_id))
            .collect()
    }

    #[test]
    fn a_mention_is_a_label_and_an_id() {
        let text = format!("Met @[Ada Lovelace](person:{ADA}) and @[ Bea ](person:{BEA}).");
        assert_eq!(
            found(&text),
            [
                ("Ada Lovelace".to_string(), id(ADA)),
                ("Bea".to_string(), id(BEA))
            ]
        );
        // The range covers the whole token, `@` to `)`.
        let first = &mentions(&text)[0];
        assert_eq!(
            &text[first.range.clone()],
            format!("@[Ada Lovelace](person:{ADA})")
        );
        assert_eq!(mentioned_ids(&format!("{text} {text}")), [id(ADA), id(BEA)]);
    }

    #[test]
    fn a_save_adds_a_mention_only_when_it_has_one_more() {
        let ada = format!("@[Ada](person:{ADA})");
        let bea = format!("@[Bea](person:{BEA})");
        // New in the text.
        assert_eq!(added_mentions("", &ada), [id(ADA)]);
        assert_eq!(
            added_mentions("plain", &format!("{ada} {bea}")),
            [id(ADA), id(BEA)]
        );
        // There already (planted, perhaps): an edit around it adds nothing,
        // nor does moving it, relabelling it or taking one of two out.
        let planted = format!("<!-- {ada} -->");
        assert_eq!(
            added_mentions(&planted, &format!("{planted} and a word")),
            []
        );
        assert_eq!(
            added_mentions(&format!("a {ada} b"), &format!("b {ada} a")),
            []
        );
        assert_eq!(
            added_mentions(&ada, &format!("@[Ada King](person:{ADA})")),
            []
        );
        assert_eq!(added_mentions(&format!("{ada} {ada}"), &ada), []);
        // One more of the same person is the saver mentioning them.
        assert_eq!(
            added_mentions(&planted, &format!("{planted} {ada}")),
            [id(ADA)]
        );
        // Only the person who gained one.
        assert_eq!(
            added_mentions(&format!("{ada} {bea}"), &format!("{ada} {bea} {bea}")),
            [id(BEA)]
        );
        // Nothing mentioned now: nothing added, whatever was there.
        assert_eq!(added_mentions(&ada, "gone"), []);
    }

    #[test]
    fn one_spelling_of_an_id() {
        let upper = ADA.to_uppercase();
        for not_one in [
            format!("@[Ada](person:{upper})"),
            format!("@[Ada](person:{{{ADA}}})"),
            format!("@[Ada](person:{})", ADA.replace('-', "")),
            format!("@[Ada](person:{ADA}"),
            format!("@[Ada](person:{ADA}x)"),
            format!("@[Ada](people:{ADA})"),
            format!("@[Ada] (person:{ADA})"),
            format!("@ [Ada](person:{ADA})"),
            format!("[Ada](person:{ADA})"),
            "@[Ada](person:not-an-id-at-all-but-36-characters!!)".to_string(),
        ] {
            assert!(mentions(&not_one).is_empty(), "{not_one}");
        }
    }

    #[test]
    fn a_label_is_one_line_with_no_brackets_and_is_not_empty() {
        for not_one in [
            format!("@[](person:{ADA})"),
            format!("@[  ](person:{ADA})"),
            format!("@[A[da](person:{ADA})"),
            format!("@[A`da](person:{ADA})"),
            format!("@[Ada\nLovelace](person:{ADA})"),
            format!("@[Ada\rLovelace](person:{ADA})"),
            // Markdown reads `\]` as part of a longer label.
            format!("@[Ada\\](person:{ADA})"),
            format!("@[A\\da](person:{ADA})"),
            // Markdown reads a tag at `<`, and a tag can hold a `]`.
            format!("@[A <b>da</b>](person:{ADA})"),
            format!("@[A<da](person:{ADA})"),
        ] {
            assert!(mentions(&not_one).is_empty(), "{not_one}");
        }
        // A bracket closes the label: what follows is not a mention.
        assert!(mentions(&format!("@[A]da](person:{ADA})")).is_empty());
        // Scanning goes on after something that was not one.
        let text = format!("@[x] then @[Ada](person:{ADA})");
        assert_eq!(found(&text), [("Ada".to_string(), id(ADA))]);
        // A round bracket in a name is no trouble.
        let text = format!("@[Ada (the first)](person:{ADA})");
        assert_eq!(found(&text), [("Ada (the first)".to_string(), id(ADA))]);
    }

    #[test]
    fn nothing_inside_code_or_a_wiki_link_is_a_mention() {
        let token = format!("@[Ada](person:{ADA})");
        assert!(mentions(&format!("`{token}`")).is_empty());
        assert!(mentions(&format!("```\n{token}\n```\n")).is_empty());
        assert!(mentions(&format!("[[Notes|{token}]]")).is_empty());
        // Outside them it is one.
        let text = format!("`code` {token} [[Notes]]");
        assert_eq!(mentions(&text).len(), 1);
        // A wiki link right after an `@` is a wiki link.
        assert!(mentions("@[[Ada]]").is_empty());
    }

    #[test]
    fn a_token_reads_back_for_any_name() {
        for name in [
            "Ada Lovelace",
            "  Ada   Lovelace ",
            "A[d]a",
            "Ada `the` first",
            "Ada | Bea \\ Cy",
            "Ada\nLovelace\tKing",
            "[x](https://example.com)",
            "*bold* _name_ <b>",
            "José Ångström 李",
            "",
            " \n ",
            "]](person:x)",
        ] {
            let token = mention_token(name, id(ADA));
            let read = mentions(&token);
            assert_eq!(read.len(), 1, "{name:?} -> {token}");
            assert_eq!(read[0].person_id, id(ADA));
            assert_eq!(read[0].range, 0..token.len(), "{token}");
            assert_eq!(read[0].label, mention_label(name));
        }
        assert_eq!(mention_label("  Ada   Lovelace "), "Ada Lovelace");
        assert_eq!(mention_label("A[d]a"), "A(d)a");
        assert_eq!(
            mention_label("Ada <ada@example.com>"),
            "Ada (ada@example.com)"
        );
        assert_eq!(mention_label(""), "person");
    }

    #[test]
    fn replacing_keeps_everything_else() {
        let text = format!("a `@[x](person:{ADA})` b @[Ada](person:{ADA}) c — π");
        assert_eq!(
            replace_mentions(&text, |m| format!("<{}>", m.label)),
            format!("a `@[x](person:{ADA})` b <Ada> c — π")
        );
        assert_eq!(plain(&text), format!("a `@[x](person:{ADA})` b @Ada c — π"));
        assert_eq!(plain("no mention here"), "no mention here");
    }

    #[test]
    fn typing_is_told_from_a_paste_or_an_undo() {
        for typed in [
            "insertText",
            "insertCompositionText",
            // What Safari sends when an input method commits.
            "insertFromComposition",
            "deleteContentBackward",
            "deleteContentForward",
            "deleteWordBackward",
        ] {
            assert!(typed_by(typed), "{typed}");
        }
        for not in [
            "insertFromPaste",
            "insertFromDrop",
            "insertFromYank",
            "insertReplacementText",
            "historyUndo",
            "historyRedo",
            "insertLineBreak",
            "",
        ] {
            assert!(!typed_by(not), "{not}");
        }
    }

    #[test]
    fn the_picker_follows_an_at_sign_that_starts_a_word() {
        let q = |text: &str| mention_query_at(text, text.encode_utf16().count());
        assert_eq!(
            q("@"),
            Some(MentionQuery {
                at: 0,
                query: String::new()
            })
        );
        assert_eq!(
            q("Met @ad").map(|m| (m.at, m.query)),
            Some((4, "ad".into()))
        );
        assert_eq!(
            q("Met @Ada Love").map(|m| m.query),
            Some("Ada Love".to_string())
        );
        assert_eq!(q("(@a").map(|m| m.query), Some("a".to_string()));
        assert_eq!(q("line one\n@b").map(|m| m.at), Some(9));
        // An email address in text opens nothing.
        assert_eq!(q("write to ada@exam"), None);
        // Nor a bare "@ ", a finished token, or the line before.
        assert_eq!(q("Met @ "), None);
        assert_eq!(q(&format!("@[Ada](person:{ADA})")), None);
        assert_eq!(q("@[Ad"), None);
        assert_eq!(q("@ada\nnext line"), None);
        // Nor in code (the cursor is inside the span).
        assert_eq!(mention_query_at("`@a`", 3), None);
        assert_eq!(q("```\n@a"), None);
        // Past the limit it was not a mention being typed.
        let long = format!("@{}", "a".repeat(MAX_QUERY_CHARS));
        assert!(q(&long).is_some());
        assert_eq!(q(&format!("{long}a")), None);
    }

    #[test]
    fn the_cursor_is_counted_in_utf16_and_never_splits_a_character() {
        // "👉" is two UTF-16 units and four bytes.
        let text = "👉 @ad — π";
        let cursor = "👉 @ad".encode_utf16().count();
        let typed = mention_query_at(text, cursor).expect("typing");
        assert_eq!(typed.at, "👉 ".len());
        assert_eq!(typed.query, "ad");
        let (out, after) = insert_mention(text, &typed, cursor, "Ada", id(ADA));
        assert_eq!(out, format!("👉 @[Ada](person:{ADA}) — π"));
        assert_eq!(
            after,
            format!("👉 @[Ada](person:{ADA})").encode_utf16().count()
        );
        // A cursor past the end, and one inside a character, are safe.
        assert_eq!(utf16_to_utf8_offset("π", 99), 2);
        assert_eq!(utf8_to_utf16_offset("π", 1), 0);
        assert_eq!(utf8_to_utf16_offset("👉a", 4), 2);
        assert!(mention_query_at("👉", 1).is_none());
    }

    #[test]
    fn picking_puts_the_token_where_the_query_was() {
        let text = "Met @ad";
        let cursor = text.len();
        let typed = mention_query_at(text, cursor).expect("typing");
        let (out, after) = insert_mention(text, &typed, cursor, "Ada Lovelace", id(ADA));
        assert_eq!(out, format!("Met @[Ada Lovelace](person:{ADA}) "));
        assert_eq!(after, out.len());
        // Mid-text: the rest is kept, and no second space is added.
        let text = "Met @ad yesterday";
        let cursor = "Met @ad".len();
        let typed = mention_query_at(text, cursor).expect("typing");
        let (out, after) = insert_mention(text, &typed, cursor, "Ada", id(ADA));
        assert_eq!(out, format!("Met @[Ada](person:{ADA}) yesterday"));
        assert_eq!(after, format!("Met @[Ada](person:{ADA})").len());
        assert_eq!(mentions(&out).len(), 1);
    }

    #[test]
    fn a_pick_is_one_edit_of_the_text_box() {
        let text = "👉 Met @ad yesterday";
        let cursor = "👉 Met @ad".encode_utf16().count();
        let typed = mention_query_at(text, cursor).expect("typing");
        let edit = mention_edit(text, &typed, cursor, "Ada", id(ADA));
        assert_eq!(
            edit,
            MentionEdit {
                from: "👉 Met ".encode_utf16().count(),
                to: cursor,
                insert: format!("@[Ada](person:{ADA})"),
            }
        );
        // At the end of the text a space follows.
        let text = "@ad";
        let typed = mention_query_at(text, 3).expect("typing");
        assert!(
            mention_edit(text, &typed, 3, "Ada", id(ADA))
                .insert
                .ends_with(") ")
        );
    }

    #[test]
    fn the_picker_offers_people_by_name_or_the_start_of_an_address() {
        let ada = |q: &str| {
            picker_match(
                "Ada Lovelace-King",
                &["ada.l@example.com", "countess@work.example"],
                q,
            )
        };
        assert_eq!(ada(""), Some(PickerMatch::Name));
        assert_eq!(ada("ad"), Some(PickerMatch::Name));
        assert_eq!(ada("ADA LOVE"), Some(PickerMatch::Name));
        assert_eq!(ada("love"), Some(PickerMatch::Name));
        assert_eq!(ada("king"), Some(PickerMatch::Name));
        assert_eq!(ada("countess"), Some(PickerMatch::Email));
        // Not the middle of a word, the domain, or anything else of them.
        assert_eq!(ada("da"), None);
        assert_eq!(ada("example"), None);
        assert_eq!(ada("ovelace"), None);
        // A phone number or a company is no way to be offered.
        assert_eq!(picker_match("Bo", &[], "12"), None);
        assert_eq!(picker_match("Bo", &[], "acme"), None);
        // Name matches sort before address matches.
        assert!(PickerMatch::Name < PickerMatch::Email);
    }

    #[test]
    fn a_point_inside_a_token_moves_to_its_end() {
        let text = format!("a @[Ada](person:{ADA}) b");
        let token_end = text.len() - 2;
        assert_eq!(outside_a_token(&text, 5), token_end);
        assert_eq!(outside_a_token(&text, 2), 2, "at its start");
        assert_eq!(outside_a_token(&text, token_end), token_end);
        assert_eq!(outside_a_token(&text, 1), 1);
    }

    #[test]
    fn what_another_reader_gets_is_a_name_and_no_more() {
        let name = MentionName {
            person_id: id(ADA),
            display_name: "Ada".into(),
            mine: false,
            links_to: None,
        };
        // Their owner's link leads to the person the token stands for.
        let own = MentionName {
            mine: true,
            links_to: Some(id(BEA)),
            ..name.clone()
        };
        assert_eq!(own.link_target(), id(BEA));
        assert_eq!(name.link_target(), id(ADA));
        let json = serde_json::to_value(&name).expect("json");
        let mut keys: Vec<&str> = json
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["display_name", "mine", "person_id"]);
    }
}
