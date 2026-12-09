//! Shared Markdown rendering utilities.
//!
//! All Markdown-to-HTML rendering passes through `ammonia` for sanitisation.
//! The builder allows a curated set of HTML elements and attributes so that
//! users can write rich content (coloured text, highlights, etc.) without
//! exposing the application to XSS.
//!
//! ## Inline styling
//!
//! Users may use raw HTML within Markdown to apply inline styles:
//!
//! ```markdown
//! <span style="color: #e85d04;">Important!</span>
//! Normal text with <span style="background-color: #fef9c3;">highlight</span>.
//! ```
//!
//! The `style` attribute is permitted on a range of block and inline elements,
//! but its VALUE is filtered (see [`sanitize_style`]) down to a safe CSS
//! property allowlist (colour / weight / decoration). Layout properties
//! (`position`, `z-index`, offsets, sizes) and `url()` are stripped so that a
//! crafted note can't build a full-viewport clickjacking/phishing overlay or a
//! tracking-pixel — relevant now that one owner's content may be rendered in
//! another user's (or an admin's) session.

use crate::mention::{Resolved, Token, with_mentions};
use crate::vault::{VaultToken, with_vault_refs};
use crate::wikilink::{Moved, preprocess_wikilinks_moved};
use common::id::NodeId;
use common::mention::MentionName;
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd, html as cmark_html};
use std::borrow::Cow;
use std::collections::HashMap;

/// Markdown extensions enabled for all renderers.
const MD_OPTIONS: Options = Options::ENABLE_STRIKETHROUGH
    .union(Options::ENABLE_TABLES)
    .union(Options::ENABLE_TASKLISTS);

/// Elements on which the `style` attribute is permitted.
const STYLED_ELEMENTS: &[&str] = &[
    "span",
    "div",
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "strong",
    "em",
    "s",
    "u",
    "code",
    "pre",
    "blockquote",
    "ul",
    "ol",
    "li",
    "table",
    "thead",
    "tbody",
    "tr",
    "th",
    "td",
];

/// CSS properties allowed to survive in a sanitised `style` attribute. Chosen
/// to support inline colour / highlight / emphasis while excluding anything
/// that affects layout/positioning (the overlay-clickjacking vector).
const SAFE_STYLE_PROPS: &[&str] = &[
    "color",
    "background-color",
    "font-weight",
    "font-style",
    "font-size",
    "text-decoration",
    "text-align",
];

/// Filter a `style` attribute value to the [`SAFE_STYLE_PROPS`] allowlist,
/// dropping unknown properties and any value containing `url(`, `expression`,
/// `javascript`, or a comment. Returns `None` when nothing safe remains (the
/// attribute is then removed entirely).
fn sanitize_style(value: &str) -> Option<String> {
    let mut kept: Vec<String> = Vec::new();
    for decl in value.split(';') {
        let Some((prop, val)) = decl.split_once(':') else {
            continue;
        };
        let prop = prop.trim().to_ascii_lowercase();
        let val = val.trim();
        if !SAFE_STYLE_PROPS.contains(&prop.as_str()) || val.is_empty() {
            continue;
        }
        let lv = val.to_ascii_lowercase();
        if lv.contains("url(")
            || lv.contains("expression")
            || lv.contains("javascript")
            || lv.contains("/*")
        {
            continue;
        }
        kept.push(format!("{prop}: {val}"));
    }
    if kept.is_empty() {
        None
    } else {
        Some(kept.join("; "))
    }
}

/// Build a pre-configured ammonia sanitiser that:
/// - Preserves the default-allowed tag set (headings, lists, links, etc.)
/// - Adds `<span>`, `<div>`, `<input>` (for task-list checkboxes)
/// - Permits `style` on block/inline elements, with its VALUE filtered to a
///   safe CSS-property allowlist (see [`sanitize_style`])
/// - Permits `data-node-id` on `<a>`, and by name the classes the
///   renderers themselves write: the WikiLink renderer's two and the
///   mention renderer's two (`crate::mention`).
///
/// SECURITY: `class` is never allowed as a free attribute. The app's own
/// stylesheet has classes that cover the screen (the loader's `etl-root`,
/// Tailwind's `fixed inset-0`), so any class a writer could choose is the
/// overlay `sanitize_style` exists to stop (2026-11-10).
fn sanitizer() -> ammonia::Builder<'static> {
    sanitizer_naming(&[])
}

/// [`sanitizer`], for a render that names people or shows vault
/// references: it also allows that render's own classes
/// (`mention::Resolved::mark`, `vault::new_mark`) on an `<a>` and a
/// `<span>`.
///
/// SECURITY: the class is random and made for one render, so no writer
/// can have typed it. The render's check of its result looks for it
/// (`Resolved::intact`). Never allow a class here that a text could
/// know.
fn sanitizer_naming<'m>(marks: &[&'m str]) -> ammonia::Builder<'m> {
    let mut b = ammonia::Builder::new();
    for &mark in marks {
        b.add_allowed_classes("a", std::iter::once(mark));
        b.add_allowed_classes("span", std::iter::once(mark));
    }
    b.add_tags(&["span", "div", "input"]);
    b.add_tag_attributes("a", &["data-node-id"]);
    // By name, and no others: the classes the WikiLink renderer and the
    // mention renderer write. None of them places or sizes anything
    // (`input.css`). A writer can type them too, and so give words of
    // their own the plain look of a name; the look of a link to a person
    // is styled only for an element with a render's own class
    // (`sanitizer_naming`) that leads to `/people/…`.
    //
    // SECURITY: this sanitizer is the LAST thing that touches the HTML.
    // Never change its output afterwards (see `crate::mention`).
    b.add_allowed_classes("a", &["wikilink", "mention"]);
    b.add_allowed_classes(
        "span",
        &["wikilink-unresolved", "mention", "mention-unresolved"],
    );
    // A vault reference's chip (#417). A writer can type these too; the
    // look of a chip and its click need the render's own class
    // (`crate::vault`), and the chip holds no address either way.
    b.add_allowed_classes(
        "span",
        &["vault-ref", "vault-ref-provider", "vault-ref-name"],
    );
    b.add_tag_attributes("span", &["data-vault", "role", "tabindex"]);
    b.add_tag_attributes("input", &["type", "checked", "disabled"]);
    // No `width` or `height` (security review, 2026-12-03): a co-editor
    // could make one empty or transparent image thousands of pixels wide and
    // tall inside a link, and the whole body one click to their page. The
    // stylesheet caps an image at the column's width.
    b.add_tag_attributes("img", &["src", "alt", "style"]);
    // ammonia allows both on `img` by default: take them off.
    b.rm_tag_attributes("img", &["width", "height"]);
    for &tag in STYLED_ELEMENTS {
        b.add_tag_attributes(tag, &["style"]);
    }
    b.add_tag_attributes("h2", &["id"]);
    b.add_tag_attributes("h3", &["id"]);
    // SECURITY: sanitise the value of every surviving `style` attribute so it
    // can carry colour/emphasis but not layout/positioning (overlay) CSS.
    // Heading ids survive only in the generated `ember-h-N` form (#185), so a
    // body can't name an id the app looks up or clobber a `window` global.
    b.attribute_filter(|_element, attribute, value| match attribute {
        "style" => sanitize_style(value).map(Cow::Owned),
        "id" => is_outline_id(value).then_some(Cow::Borrowed(value)),
        // Only what a chip writes: a writer's span can't take itself out
        // of the tab order of the page or claim another role.
        "role" => (value == "button").then_some(Cow::Borrowed(value)),
        "tabindex" => (value == "0").then_some(Cow::Borrowed(value)),
        _ => Some(Cow::Borrowed(value)),
    });
    b
}

/// Render Markdown with WikiLink resolution.
///
/// `[[title]]` and `[[title|display]]` are first expanded by
/// [`preprocess_wikilinks_moved`], then rendered with pulldown-cmark, and
/// finally sanitised by ammonia.
///
/// Mentions of people (S9) are shown for the people in `people`: those
/// the reader may be told the name of ([`crate::mention`]).
pub fn render_markdown(
    source: &str,
    title_map: &HashMap<String, NodeId>,
    people: &[MentionName],
) -> String {
    render_with_mentions(source, Some(title_map), people)
}

/// `html` as the sanitizer leaves it, for tests. (Cleaning a renderer's
/// output again changes nothing a writer could use: the mention tests
/// hold their texts to that. It is not true of every text: the HTML
/// parser can shape a tree differently the second time.)
#[cfg(test)]
pub(crate) fn sanitized(html: &str) -> String {
    sanitizer().clean(html).to_string()
}

/// [`sanitized`] by a sanitizer that allows `mark`, for tests.
#[cfg(test)]
pub(crate) fn sanitized_naming(html: &str, mark: &str) -> String {
    sanitizer_naming(&[mark]).clean(html).to_string()
}

/// How a text's own raw HTML is written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RawHtml {
    /// As HTML, for the sanitizer to judge. The usual way.
    AsWritten,
    /// As the characters it is made of. For a text whose HTML does not
    /// leave a mention whole: with nothing of the writer's parsed as
    /// HTML, there is no attribute for one to fall into.
    ///
    /// SECURITY: the text given to the Markdown parser is the same in
    /// both ways, wiki links written and all; only what is done with the
    /// parser's HTML events differs. So Markdown reads the same links in
    /// both, and a mention in the one is a mention in the other. (Were
    /// the wiki links left as typed here, `[[T]]` in a link's address
    /// would make an address of what was none, with a token in it.)
    AsText,
}

/// A text ready for the Markdown parser: its wiki links written as HTML
/// (where it has any), and where each mention of a person in the text
/// **as written** is in it.
struct Prepared {
    text: String,
    tokens: Vec<Token>,
    moved: Moved,
    /// The vault references of the text as written (#417), where each is
    /// in `text`, and the class this render gives their chips.
    vault: Vec<VaultToken>,
    vault_mark: String,
}

fn prepare(source: &str, title_map: Option<&HashMap<String, NodeId>>) -> Prepared {
    let (text, moved) = match title_map {
        Some(titles) => preprocess_wikilinks_moved(source, titles),
        None => (source.to_string(), Moved::nowhere()),
    };
    Prepared {
        tokens: Token::all(source, &moved),
        vault: VaultToken::all(source, &moved),
        vault_mark: crate::vault::new_mark(),
        text,
        moved,
    }
}

/// The parsed events of a prepared text, with each mention of a person
/// replaced by what `people` lets the reader see ([`with_mentions`]),
/// and what was written for them.
fn events_with_mentions<'a>(
    prepared: &'a Prepared,
    people: &[MentionName],
    raw: RawHtml,
) -> (Vec<Event<'a>>, Resolved) {
    let events = Parser::new_ext(&prepared.text, MD_OPTIONS)
        .into_offset_iter()
        .map(|(event, range)| {
            let event = match event {
                // The tags of a wiki link are the app's own, and stay.
                Event::InlineHtml(html)
                    if raw == RawHtml::AsText && !prepared.moved.wrote(&range) =>
                {
                    Event::Text(html)
                }
                Event::Html(html) if raw == RawHtml::AsText => Event::Text(html),
                Event::Start(Tag::HtmlBlock) if raw == RawHtml::AsText => {
                    Event::Start(Tag::Paragraph)
                }
                Event::End(TagEnd::HtmlBlock) if raw == RawHtml::AsText => {
                    Event::End(TagEnd::Paragraph)
                }
                event => event,
            };
            (event, range)
        })
        .collect();
    let events = with_vault_refs(events, &prepared.vault, &prepared.vault_mark);
    with_mentions(events, &prepared.tokens, &prepared.moved, people)
}

/// A rendering whose mentions are whole.
///
/// `render` writes and sanitizes one attempt. The text is tried as
/// written; if that leaves a mention not whole (`Resolved::intact`), with
/// its raw HTML as text. SECURITY: never return an attempt that failed
/// the check. Should every attempt fail (none has), nothing of the text
/// is rendered.
fn checked<T>(
    source: &str,
    title_map: Option<&HashMap<String, NodeId>>,
    people: &[MentionName],
    render: impl Fn(&Prepared, &[MentionName], RawHtml) -> (T, Resolved),
    html_of: impl Fn(&T) -> &str,
) -> T {
    let prepared = prepare(source, title_map);
    for (raw, people) in [
        (RawHtml::AsWritten, people),
        (RawHtml::AsText, people),
        // Not reached by any text found: with no raw HTML, Markdown
        // writes each mention where the HTML parser reads an element.
        (RawHtml::AsText, &[]),
    ] {
        let (out, resolved) = render(&prepared, people, raw);
        let sanitizer = sanitizer_naming(&[resolved.mark(), &prepared.vault_mark]);
        if resolved.intact(html_of(&out), |h| sanitizer.clean(h).to_string()) {
            return out;
        }
    }
    // Nothing held. Show no text of it at all rather than one unchecked.
    let nothing = Prepared {
        text: String::new(),
        tokens: Vec::new(),
        moved: Moved::nowhere(),
        vault: Vec::new(),
        vault_mark: String::new(),
    };
    render(&nothing, &[], RawHtml::AsText).0
}

/// One attempt at [`render_markdown`] / [`render_note`]: parse, replace
/// the mentions among the events, write the HTML, and sanitize it last.
fn html_of(prepared: &Prepared, people: &[MentionName], raw: RawHtml) -> (String, Resolved) {
    html_with_breaks(prepared, people, raw, false)
}

/// [`html_of`], with every single newline kept as a line break when
/// `hard_breaks` (a capture, [`render_capture_named`]).
fn html_with_breaks(
    prepared: &Prepared,
    people: &[MentionName],
    raw: RawHtml,
    hard_breaks: bool,
) -> (String, Resolved) {
    let (events, resolved) = events_with_mentions(prepared, people, raw);
    let mut html_out = String::new();
    cmark_html::push_html(
        &mut html_out,
        events.into_iter().map(|e| match e {
            Event::SoftBreak if hard_breaks => Event::HardBreak,
            e => e,
        }),
    );
    let html = sanitizer_naming(&[resolved.mark(), &prepared.vault_mark])
        .clean(&html_out)
        .to_string();
    (html, resolved)
}

/// The shared path of [`render_markdown`] and [`render_note`].
fn render_with_mentions(
    source: &str,
    title_map: Option<&HashMap<String, NodeId>>,
    people: &[MentionName],
) -> String {
    checked(source, title_map, people, html_of, String::as_str)
}

// ── Body outline (#185) ─────────────────────────────────────────────────────

/// Prefix of the ids [`render_body`] puts on h2/h3 headings.
const OUTLINE_ID_PREFIX: &str = "ember-h-";

/// The outline shows only from this many entries; below it, it is noise.
pub const OUTLINE_MIN_HEADINGS: usize = 3;

/// `ember-h-<digits>`: the only id form the sanitiser keeps.
fn is_outline_id(value: &str) -> bool {
    value
        .strip_prefix(OUTLINE_ID_PREFIX)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// One `##` / `###` heading of a node body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineEntry {
    /// 2 or 3.
    pub level: u8,
    /// The heading's plain text (markup and link targets dropped).
    pub text: String,
    /// The `id` of the heading in the rendered body.
    pub id: String,
}

/// A node body rendered for the node page: the HTML and the outline of its
/// headings, taken from the same parse so they can't disagree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderedBody {
    pub html: String,
    pub outline: Vec<OutlineEntry>,
}

impl RenderedBody {
    /// The outline to show: `None` below [`OUTLINE_MIN_HEADINGS`] entries.
    pub fn visible_outline(&self) -> Option<&[OutlineEntry]> {
        (self.outline.len() >= OUTLINE_MIN_HEADINGS).then_some(self.outline.as_slice())
    }
}

/// [`render_markdown`] for the node page (#185): the same HTML, except that
/// every h2/h3 carries an `ember-h-N` id, plus the outline of those headings.
/// Headings with no text get an id but no outline entry.
pub fn render_body(
    source: &str,
    title_map: &HashMap<String, NodeId>,
    people: &[MentionName],
) -> RenderedBody {
    // As `render_with_mentions`: every mention must have come out whole.
    // The outline is made with each attempt: it reads the names.
    checked(source, Some(title_map), people, body_of, |body| {
        body.html.as_str()
    })
}

/// One attempt at [`render_body`].
fn body_of(prepared: &Prepared, people: &[MentionName], raw: RawHtml) -> (RenderedBody, Resolved) {
    // A mention in a heading is a `Text` event by now, so the outline
    // reads it as its name.
    let (parsed, resolved) = events_with_mentions(prepared, people, raw);
    let mut outline = Vec::new();
    let mut next_id = 0usize;
    // The open h2/h3: (level, id, text so far).
    let mut current: Option<(u8, String, String)> = None;
    let events = parsed.into_iter().map(|ev| match ev {
        Event::Start(Tag::Heading {
            level: level @ (HeadingLevel::H2 | HeadingLevel::H3),
            classes,
            attrs,
            ..
        }) => {
            let id = format!("{OUTLINE_ID_PREFIX}{next_id}");
            next_id += 1;
            let n = if level == HeadingLevel::H2 { 2 } else { 3 };
            current = Some((n, id.clone(), String::new()));
            Event::Start(Tag::Heading {
                level,
                id: Some(id.into()),
                classes,
                attrs,
            })
        }
        Event::End(TagEnd::Heading(_)) => {
            if let Some((level, id, text)) = current.take() {
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                if !text.is_empty() {
                    outline.push(OutlineEntry { level, text, id });
                }
            }
            ev
        }
        Event::Text(ref t) | Event::Code(ref t) => {
            if let Some((_, _, text)) = current.as_mut() {
                text.push_str(t);
            }
            ev
        }
        Event::SoftBreak | Event::HardBreak => {
            if let Some((_, _, text)) = current.as_mut() {
                text.push(' ');
            }
            ev
        }
        _ => ev,
    });
    let mut html_out = String::new();
    cmark_html::push_html(&mut html_out, events);
    let html = sanitizer_naming(&[resolved.mark(), &prepared.vault_mark])
        .clean(&html_out)
        .to_string();
    (RenderedBody { html, outline }, resolved)
}

/// Render a note: Markdown with its mentions of people (S9), for the
/// people in `people`. Notes have no wiki links (`[[x]]` is text there).
pub fn render_note(source: &str, people: &[MentionName]) -> String {
    render_with_mentions(source, None, people)
}

/// Render Markdown with nothing resolved (a Brief, a template preview).
/// A mention of a person reads "@name" there, linked to nothing. A vault
/// reference is its chip (#417): it names nobody and nothing of the
/// reader's.
pub fn render_markdown_plain(source: &str) -> String {
    let tokens = VaultToken::all(source, &Moved::nowhere());
    let mark = crate::vault::new_mark();
    let events: Vec<_> = Parser::new_ext(source, MD_OPTIONS)
        .into_offset_iter()
        .collect();
    let events = with_vault_refs(events, &tokens, &mark);
    let mut html_out = String::new();
    cmark_html::push_html(&mut html_out, events.into_iter().map(|(e, _)| e));
    sanitizer_naming(&[&mark]).clean(&html_out).to_string()
}

/// Render a capture's text with its mentions of people (#426, slice 3),
/// through the checked path that [`render_note`] takes. `people` are the
/// capture owner's own (`Capture::mentions`).
///
/// Unlike [`render_markdown_plain`], a single newline stays a line break.
/// A capture is typed line by line in a plain textarea and was shown that
/// way before it rendered Markdown, and a shared page arrives as its title
/// and link on two lines (`common::inbox::coalesce_capture`).
pub fn render_capture_named(source: &str, people: &[MentionName]) -> String {
    checked(
        source,
        None,
        people,
        |prepared, people, raw| html_with_breaks(prepared, people, raw, true),
        String::as_str,
    )
}

/// Render Markdown **inline only** — emphasis, strong, strikethrough, inline
/// code, and links — flattening every block wrapper (paragraphs, headings,
/// lists, blockquotes, tables) and line breaks into spaces so the result stays
/// on a single line. Used for task titles, which display as one-line truncated
/// labels in rows; full block rendering would break that layout.
///
/// A link that reached the title as words is a link too (#445): one
/// written `[label](url)` but escaped on the way in (pasted from a tool
/// that writes `\[label\](url)`), and a web address written bare
/// (`common::node_link::written_links`, `bare_web_urls`). Only outside a
/// link the text already has, and never in code. Every link opens in a
/// new tab: a title's link leads away from the app, and the row around
/// it is the app's.
pub fn render_markdown_inline(source: &str) -> String {
    let mut in_link = 0usize;
    let mut events: Vec<Event<'_>> = Vec::new();
    // Words outside a link, gathered until something else comes: the
    // parser splits them at each escape, and a link may span the pieces.
    let mut words = String::new();
    for ev in Parser::new_ext(source, MD_OPTIONS) {
        if let Event::Text(text) = &ev
            && in_link == 0
        {
            words.push_str(text);
            continue;
        }
        push_words(&mut events, &mut words);
        match ev {
            Event::Start(tag) => match tag {
                Tag::Link { .. } => {
                    in_link += 1;
                    events.push(Event::Start(tag));
                }
                Tag::Emphasis | Tag::Strong | Tag::Strikethrough => events.push(Event::Start(tag)),
                // Any block wrapper (or image) → a space at the boundary.
                _ => words.push(' '),
            },
            Event::End(end) => match end {
                TagEnd::Link => {
                    in_link = in_link.saturating_sub(1);
                    events.push(Event::End(end));
                }
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                    events.push(Event::End(end));
                }
                _ => words.push(' '),
            },
            // Inside a link, code and inline HTML: as they are.
            e @ (Event::Text(_) | Event::Code(_) | Event::InlineHtml(_)) => events.push(e),
            // Collapse breaks/rules to a single space (stay one line).
            Event::SoftBreak | Event::HardBreak | Event::Rule => words.push(' '),
            // Drop block HTML, footnote refs, task-list checkboxes, etc.
            _ => {}
        }
    }
    push_words(&mut events, &mut words);
    let mut html_out = String::new();
    cmark_html::push_html(&mut html_out, events.into_iter());
    let mut clean = sanitizer();
    clean.set_tag_attribute_value("a", "target", "_blank");
    clean.clean(html_out.trim()).to_string()
}

/// The gathered `words` as events, with each link written in them a
/// link (#445), and `words` emptied.
fn push_words(events: &mut Vec<Event<'_>>, words: &mut String) {
    if words.is_empty() {
        return;
    }
    let text = std::mem::take(words);
    let mut at = 0;
    for link in common::node_link::written_links(&text) {
        push_with_bare_links(events, &text[at..link.range.start]);
        push_link(events, &text[link.url.clone()], &text[link.label.clone()]);
        at = link.range.end;
    }
    push_with_bare_links(events, &text[at..]);
}

fn push_link(events: &mut Vec<Event<'_>>, url: &str, label: &str) {
    events.push(Event::Start(Tag::Link {
        link_type: pulldown_cmark::LinkType::Inline,
        dest_url: url.to_string().into(),
        title: "".into(),
        id: "".into(),
    }));
    events.push(Event::Text(label.to_string().into()));
    events.push(Event::End(TagEnd::Link));
}

/// `text` as events, with each bare web address in it a link (#445). The
/// address is the link's text as written.
fn push_with_bare_links(events: &mut Vec<Event<'_>>, text: &str) {
    let mut at = 0;
    for range in common::node_link::bare_web_urls(text) {
        if range.start > at {
            events.push(Event::Text(text[at..range.start].to_string().into()));
        }
        push_link(events, &text[range.clone()], &text[range.clone()]);
        at = range.end;
    }
    if at < text.len() {
        events.push(Event::Text(text[at..].to_string().into()));
    }
}

/// The **visible text** of an inline-Markdown string, as the row shows it:
/// emphasis, code ticks and link URLs dropped, raw inline HTML tags dropped
/// (their text kept), entities decoded, whitespace collapsed to single
/// spaces. Used by the task row's Copy button (#269), so what lands on the
/// clipboard is what the user reads, not the stored Markdown source.
pub fn markdown_inline_plain_text(source: &str) -> String {
    let mut out = String::new();
    for ev in Parser::new_ext(source, MD_OPTIONS) {
        match ev {
            Event::Text(t) | Event::Code(t) => out.push_str(&t),
            Event::SoftBreak | Event::HardBreak | Event::Rule => out.push(' '),
            // Inline markup sits inside words ("un**break**able"): no space.
            Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. })
            | Event::End(
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link,
            ) => {}
            // Block boundaries become spaces so words don't run together.
            Event::Start(_) | Event::End(_) => out.push(' '),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ── List-card excerpts (#175) ──────────────────────────────────────────────────

/// Visible-text budget for a card excerpt. Rendering stops at the first block
/// boundary past it; the card's CSS line clamp makes the visual cut, so this
/// only keeps the DOM small for long bodies.
const EXCERPT_BUDGET: usize = 400;

/// The one class an excerpt may carry: inert link / wiki-link text.
const EXCERPT_LINK_CLASS: &str = "excerpt-link";

/// Rewrite `[[target]]` / `[[target|display]]` as a Markdown link with the
/// display text, so the excerpt renderer styles it like any other link.
/// Brackets and backslashes in the display text are escaped so they can't
/// close the link early. What counts as a link is `common::wikilink`'s rule.
fn excerpt_wikilinks(source: &str) -> String {
    common::wikilink::replace_wikilinks(source, |link| {
        let mut out = String::with_capacity(link.display.len() + 6);
        out.push('[');
        for c in link.display.chars() {
            if matches!(c, '[' | ']' | '\\') {
                out.push('\\');
            }
            out.push(c);
        }
        out.push_str("](#)");
        out
    })
}

/// Strict sanitiser for excerpts: text-level markup and lists only. No
/// `<a>`, `<img>`, `<input>`, `style` or raw user HTML can survive, so an
/// excerpt is never interactive inside its (clickable) card.
fn excerpt_sanitizer() -> ammonia::Builder<'static> {
    let mut b = ammonia::Builder::default();
    b.tags(
        [
            "p", "strong", "em", "del", "code", "ul", "ol", "li", "span", "br",
        ]
        .into_iter()
        .collect(),
    );
    b.add_allowed_classes("span", &[EXCERPT_LINK_CLASS]);
    b
}

/// Render the top of a node body as a card-safe HTML excerpt (#175), or
/// `None` when the body has no visible text.
///
/// Paragraphs, lists, emphasis, inline code and links render; headings are
/// demoted to bold paragraphs (no heading levels or heading scale in a card);
/// links and wiki-links become inert styled text; task-list markers become
/// ☐ / ☑; a table collapses to its header cells joined by " · ". Images, code
/// blocks, rules, footnotes and raw HTML are dropped. Rendering stops at the
/// first top-level block boundary or list item past [`EXCERPT_BUDGET`]
/// characters, so a body that is one long list is cut short too.
pub fn render_excerpt(source: &str) -> Option<String> {
    let prepared = excerpt_wikilinks(source);
    let mut out: Vec<Event> = Vec::new();
    let mut depth = 0usize;
    // Depth at which a dropped region started; everything inside is skipped.
    let mut skip_from: Option<usize> = None;
    let mut in_table_head = false;
    let mut head_cells = 0usize;
    let mut text_len = 0usize;
    // Closers of the tags emitted and still open, innermost last, so a cut
    // inside a list can close everything it opened.
    let mut open: Vec<Event> = Vec::new();

    for ev in Parser::new_ext(&prepared, MD_OPTIONS) {
        match &ev {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
        if let Some(from) = skip_from {
            if matches!(ev, Event::End(_)) && depth < from {
                skip_from = None;
            }
            continue;
        }
        let mapped: Option<Event> = match ev {
            Event::Start(tag) => match tag {
                Tag::Paragraph
                | Tag::List(_)
                | Tag::Item
                | Tag::Emphasis
                | Tag::Strong
                | Tag::Strikethrough => {
                    open.push(Event::End(tag.to_end()));
                    Some(Event::Start(tag))
                }
                Tag::Heading { .. } => {
                    open.push(Event::Html("</strong></p>".into()));
                    Some(Event::Html("<p><strong>".into()))
                }
                Tag::Link { .. } => {
                    open.push(Event::Html("</span>".into()));
                    Some(Event::Html(
                        format!(r#"<span class="{EXCERPT_LINK_CLASS}">"#).into(),
                    ))
                }
                Tag::Table(_) => {
                    open.push(Event::Html("</p>".into()));
                    Some(Event::Html("<p>".into()))
                }
                Tag::TableHead => {
                    in_table_head = true;
                    head_cells = 0;
                    None
                }
                Tag::TableCell if in_table_head => {
                    head_cells += 1;
                    (head_cells > 1).then(|| Event::Text(" \u{b7} ".into()))
                }
                // Blockquote wrappers vanish; their paragraphs stay.
                Tag::BlockQuote(_) => None,
                // Body rows, images, code, raw HTML, footnotes, metadata, …
                _ => {
                    skip_from = Some(depth);
                    None
                }
            },
            Event::End(end) => match end {
                TagEnd::Paragraph
                | TagEnd::List(_)
                | TagEnd::Item
                | TagEnd::Emphasis
                | TagEnd::Strong
                | TagEnd::Strikethrough
                | TagEnd::Heading(_)
                | TagEnd::Link
                | TagEnd::Table => open.pop(),
                TagEnd::TableHead => {
                    in_table_head = false;
                    None
                }
                _ => None,
            },
            Event::Text(t) => {
                text_len += t.trim().chars().count();
                Some(Event::Text(t))
            }
            Event::Code(c) => {
                text_len += c.chars().count();
                Some(Event::Code(c))
            }
            Event::TaskListMarker(done) => Some(Event::Text(
                if done { "\u{2611} " } else { "\u{2610} " }.into(),
            )),
            e @ (Event::SoftBreak | Event::HardBreak) => Some(e),
            // Raw HTML, rules, footnote refs, math: not in a card.
            _ => None,
        };
        let item_done = matches!(mapped, Some(Event::End(TagEnd::Item)));
        out.extend(mapped);
        if text_len >= EXCERPT_BUDGET && (depth == 0 || item_done) {
            out.extend(open.drain(..).rev());
            break;
        }
    }

    if text_len == 0 {
        return None;
    }
    let mut html_out = String::new();
    cmark_html::push_html(&mut html_out, out.into_iter());
    Some(excerpt_sanitizer().clean(&html_out).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── Links in a task title (#445) ─────────────────────────────────────

    #[test]
    fn a_bare_address_in_a_title_is_a_link_that_opens_in_a_new_tab() {
        let html = render_markdown_inline("Book the call via https://example.com/b/abc123.");
        assert_eq!(
            html,
            "Book the call via <a href=\"https://example.com/b/abc123\" target=\"_blank\" \
             rel=\"noopener noreferrer\">https://example.com/b/abc123</a>."
        );
        // Written links open in a new tab too, and are not linked twice.
        for written in ["[the link](https://a.b/c)", "<https://a.b/c>"] {
            let html = render_markdown_inline(written);
            assert_eq!(html.matches("<a ").count(), 1, "{html}");
            assert!(html.contains("target=\"_blank\""), "{html}");
        }
        // A link escaped on its way in (pasted from a tool that writes
        // Markdown that way) is still the link that was meant.
        let html = render_markdown_inline("Reschedule via \\[the page\\](https://a.b/x) now");
        assert_eq!(
            html,
            "Reschedule via <a href=\"https://a.b/x\" target=\"_blank\" \
             rel=\"noopener noreferrer\">the page</a> now"
        );
        // Code stays code.
        assert_eq!(
            render_markdown_inline("run `curl https://a.b`"),
            "run <code>curl https://a.b</code>"
        );
    }

    #[test]
    fn a_title_link_carries_nothing_a_writer_chose_but_the_address() {
        // Another scheme is never made a link from bare text, and a
        // written one keeps the sanitizer's rules.
        for title in [
            "javascript:alert(1)",
            "[x](javascript:alert(1))",
            "see https://a.b/\"onmouseover=alert(1)",
            "<a href=\"https://a.b\" onclick=\"x()\" target=\"_self\">a</a>",
        ] {
            let html = render_markdown_inline(title);
            // Every link leads to a web address, and the only attributes
            // on it are the ones the renderer writes.
            for link in html.split("<a ").skip(1) {
                let attrs = &link[..link.find('>').unwrap_or(link.len())];
                // No address at all (the sanitizer dropped one), or a web one.
                assert!(
                    !attrs.contains("href") || attrs.starts_with("href=\"http"),
                    "{title} -> {html}"
                );
                assert!(
                    !attrs.contains("onclick") && !attrs.contains("onmouse"),
                    "{html}"
                );
                assert!(
                    attrs.ends_with("target=\"_blank\" rel=\"noopener noreferrer\""),
                    "{html}"
                );
            }
            assert!(!html.contains("href=\"javascript"), "{title} -> {html}");
            assert!(!html.contains("_self"), "{html}");
        }
    }

    // ── Task title → clipboard text (#269) ────────────────────────────────

    #[test]
    fn plain_title_drops_inline_markup() {
        assert_eq!(
            markdown_inline_plain_text("Ship **v3** with *care* and `cargo test`"),
            "Ship v3 with care and cargo test"
        );
    }

    #[test]
    fn plain_title_does_not_split_words_at_inline_markup() {
        assert_eq!(markdown_inline_plain_text("un**break**able"), "unbreakable");
    }

    #[test]
    fn plain_title_keeps_link_text_not_url() {
        assert_eq!(
            markdown_inline_plain_text("Read [the spec](https://example.com/spec)"),
            "Read the spec"
        );
    }

    #[test]
    fn plain_title_drops_inline_html_tags_but_keeps_their_text() {
        assert_eq!(
            markdown_inline_plain_text("<span style=\"color: red;\">Urgent</span> call back"),
            "Urgent call back"
        );
    }

    #[test]
    fn plain_title_decodes_entities_and_collapses_whitespace() {
        assert_eq!(
            markdown_inline_plain_text("  Tom &amp; Jerry\n\nsecond   line  "),
            "Tom & Jerry second line"
        );
    }

    #[test]
    fn plain_title_of_plain_text_is_unchanged() {
        assert_eq!(markdown_inline_plain_text("Example task"), "Example task");
        assert_eq!(markdown_inline_plain_text(""), "");
    }

    #[test]
    fn capture_keeps_each_line_and_renders_markup() {
        let html = render_capture_named("Call **Ann**\nabout the `deck`\n\n- one\n- [x] two", &[]);
        assert!(html.contains("<strong>Ann</strong>"), "{html}");
        assert!(html.contains("<code>deck</code>"), "{html}");
        assert!(html.contains("<li>one</li>"), "{html}");
        // A single newline stays a line break, as the textarea showed it:
        // a shared page's title and its link stay on two lines.
        assert!(html.contains("Ann</strong><br"), "{html}");
        assert!(!render_markdown_plain("a\nb").contains("<br"));
    }

    /// SECURITY: a render whose mentions are not whole is never shown.
    /// No text is known to fail every attempt; if one did, nothing of it
    /// is rendered, rather than something unchecked.
    #[test]
    fn a_text_that_no_attempt_holds_is_rendered_as_nothing() {
        let attempts = std::cell::Cell::new(0);
        let out = checked(
            "words of the text",
            None,
            &[],
            |prepared, _, _| {
                attempts.set(attempts.get() + 1);
                // What a render that ignored the check would have shown.
                (
                    format!("<p>{}</p>", prepared.text),
                    if prepared.text.is_empty() {
                        crate::mention::with_mentions(Vec::new(), &[], &Moved::nowhere(), &[]).1
                    } else {
                        Resolved::never_intact()
                    },
                )
            },
            String::as_str,
        );
        // As written, as text, as text with nobody named; then nothing.
        assert_eq!(attempts.get(), 4);
        assert_eq!(out, "<p></p>");
    }

    /// SECURITY: `class` is as good as `style` for an overlay. The app's own
    /// stylesheet has classes that cover the whole screen (the loader's
    /// `etl-root`, Tailwind's `fixed inset-0`), so a shared note carrying
    /// `<a class="etl-root" href="https://evil.example">` would put a
    /// clickable page over the reader's app. Only the classes the
    /// renderer itself writes survive.
    #[test]
    fn user_written_classes_are_stripped_from_every_renderer() {
        let hostile = concat!(
            r#"<a class="etl-root fixed inset-0 z-50" href="https://example.com">sign in</a> "#,
            r#"<span class="etl-root fixed inset-0">x</span> "#,
            r#"<a class="wikilink etl-root" data-node-id="n">w</a> "#,
            r#"<span class="wikilink-unresolved fixed">u</span>"#,
        );
        let outputs = [
            render_markdown(hostile, &HashMap::new(), &[]),
            render_markdown_plain(hostile),
            render_capture_named(hostile, &[]),
            render_markdown_inline(hostile),
        ];
        for html in outputs {
            for bad in ["etl-root", "fixed", "inset-0", "z-50"] {
                assert!(!html.contains(bad), "{bad} survived: {html}");
            }
            // The text and the link itself stay.
            assert!(html.contains("sign in"), "{html}");
            assert!(html.contains(r#"href="https://example.com""#), "{html}");
            // The WikiLink renderer's own two classes are among the few
            // allowed.
            assert!(html.contains(r#"class="wikilink""#), "{html}");
            assert!(html.contains(r#"class="wikilink-unresolved""#), "{html}");
        }
    }

    #[test]
    fn wikilinks_keep_their_classes_through_the_sanitiser() {
        let id = NodeId(uuid::Uuid::new_v4());
        // Keys are lower case: links match without regard to case.
        let map = HashMap::from([("rust".to_string(), id)]);
        let html = render_markdown("[[Rust]] and [[Nowhere]]", &map, &[]);
        assert!(html.contains(r#"class="wikilink""#), "{html}");
        assert!(
            html.contains(&format!(r#"data-node-id="{}""#, id.0)),
            "{html}"
        );
        assert!(html.contains(r#"class="wikilink-unresolved""#), "{html}");
    }

    /// A capture names its owner's own people (#426, slice 3), keeps its
    /// line breaks, and a token nobody is named for reads "@label".
    #[test]
    fn a_capture_names_its_owners_people_and_keeps_its_lines() {
        let ada = common::id::PersonId(uuid::Uuid::new_v4());
        let bob = common::id::PersonId(uuid::Uuid::new_v4());
        let text = format!(
            "Call @[Ada](person:{})\nthen @[Bob](person:{})",
            ada.0, bob.0
        );
        let names = [MentionName {
            person_id: ada,
            display_name: "Ada Lovelace".into(),
            mine: true,
            links_to: None,
        }];
        let html = render_capture_named(&text, &names);
        assert!(html.contains("Ada Lovelace</a>"), "{html}");
        assert!(
            html.contains(&format!(r#"href="/people/{}""#, ada.0)),
            "{html}"
        );
        assert!(html.contains("<br"), "{html}");
        assert!(html.contains("mention-unresolved"), "{html}");
        assert!(html.contains("@Bob"), "{html}");
        assert!(!html.contains("person:"), "{html}");
    }

    #[test]
    fn capture_is_sanitised() {
        let html = render_capture_named(
            "<script>alert(1)</script><img src=x onerror=alert(2)>\n\n[x](javascript:alert(3))",
            &[],
        );
        assert!(!html.contains("<script"), "{html}");
        assert!(!html.contains("onerror"), "{html}");
        assert!(!html.contains("javascript:"), "{html}");
        assert!(
            html.contains("<a"),
            "the link is parsed, and defanged: {html}"
        );
    }

    #[test]
    fn excerpt_renders_inline_markup_and_lists() {
        let html = render_excerpt("Some **bold** and *em* and `code`.\n\n- one\n- two").unwrap();
        assert!(html.contains("<strong>bold</strong>"), "{html}");
        assert!(html.contains("<em>em</em>"), "{html}");
        assert!(html.contains("<code>code</code>"), "{html}");
        assert!(html.contains("<ul>"), "{html}");
        assert!(html.contains("<li>one</li>"), "{html}");
    }

    #[test]
    fn excerpt_demotes_headings_to_bold_paragraphs() {
        let html = render_excerpt("## Status\n\nOn track.").unwrap();
        assert!(html.contains("<p><strong>Status</strong></p>"), "{html}");
        assert!(!html.contains("<h"), "{html}");
        assert!(!html.contains('#'), "{html}");
    }

    #[test]
    fn excerpt_links_are_inert_text() {
        let html = render_excerpt("See [the docs](https://example.com) now.").unwrap();
        assert!(!html.contains("<a"), "{html}");
        assert!(!html.contains("example.com"), "{html}");
        assert!(
            html.contains(r#"<span class="excerpt-link">the docs</span>"#),
            "{html}"
        );
    }

    #[test]
    fn excerpt_wikilinks_show_display_text() {
        let html = render_excerpt("Ask [[Alice Smith]] about [[Project X|the project]].").unwrap();
        assert!(!html.contains("[["), "{html}");
        assert!(html.contains(">Alice Smith</span>"), "{html}");
        assert!(html.contains(">the project</span>"), "{html}");
        assert!(!html.contains("Project X"), "{html}");
    }

    #[test]
    fn excerpt_wikilink_brackets_cannot_break_out() {
        let html = render_excerpt("x [[a|b] (c)]] y").unwrap();
        assert!(!html.contains("<a"), "{html}");
        assert!(html.contains("b] (c)"), "{html}");
    }

    #[test]
    fn excerpt_task_markers_become_glyphs() {
        let html = render_excerpt("- [ ] open\n- [x] done").unwrap();
        assert!(html.contains("\u{2610} open"), "{html}");
        assert!(html.contains("\u{2611} done"), "{html}");
        assert!(!html.contains("<input"), "{html}");
    }

    #[test]
    fn excerpt_table_collapses_to_header_cells() {
        let html = render_excerpt("| Name | Role |\n|---|---|\n| Bob | Lead |").unwrap();
        assert!(html.contains("Name \u{b7} Role"), "{html}");
        assert!(!html.contains("Bob"), "{html}");
        assert!(!html.contains('|'), "{html}");
    }

    #[test]
    fn excerpt_drops_images_code_blocks_and_rules() {
        let html =
            render_excerpt("![alt](https://x/y.png)\n\n```\nfn main() {}\n```\n\n---\n\nText.")
                .unwrap();
        assert!(!html.contains("img"), "{html}");
        assert!(!html.contains("main"), "{html}");
        assert!(!html.contains("<hr"), "{html}");
        assert!(html.contains("<p>Text.</p>"), "{html}");
    }

    #[test]
    fn an_image_keeps_no_size_a_writer_gives_it() {
        // Review of 2026-12-03: a huge transparent image inside a link made
        // the whole page one click to the writer's address.
        let html = render_markdown_plain(
            "<a href=\"https://evil.example/\"><img src=\"data:image/gif;base64,R0lGODlhAQABAAAAACw=\" width=\"4000\" height=\"4000\" alt=\"x\"></a>",
        );
        assert!(html.contains("<img"), "the image itself stays: {html}");
        assert!(!html.contains("width"), "{html}");
        assert!(!html.contains("height"), "{html}");
    }

    #[test]
    fn excerpt_strips_raw_html() {
        let html = render_excerpt(
            "<script>alert(1)</script>\n\nHi <img src=x onerror=alert(1)> <span style=\"position:fixed\">there</span>",
        )
        .unwrap();
        assert!(!html.contains("script"), "{html}");
        assert!(!html.contains("onerror"), "{html}");
        assert!(!html.contains("style"), "{html}");
        assert!(!html.contains("<img"), "{html}");
        assert!(html.contains("there"), "{html}");
    }

    #[test]
    fn excerpt_of_empty_or_markup_only_body_is_none() {
        assert_eq!(render_excerpt(""), None);
        assert_eq!(render_excerpt("  \n\n---\n"), None);
        assert_eq!(render_excerpt("![](https://x/y.png)"), None);
    }

    #[test]
    fn excerpt_stops_at_a_block_boundary_past_the_budget() {
        let para = "word ".repeat(100);
        let body = format!("{para}\n\nSECOND\n\nTHIRD");
        let html = render_excerpt(&body).unwrap();
        assert!(html.trim_end().ends_with("</p>"), "{html}");
        assert!(!html.contains("SECOND"), "{html}");
        // A short body is rendered whole.
        let short = render_excerpt("one\n\ntwo").unwrap();
        assert!(short.contains("two"), "{short}");
    }

    #[test]
    fn excerpt_of_one_long_list_stops_at_an_item_past_the_budget() {
        // A body that is a single long list (a big task list) has no
        // top-level boundary until its end; it must still be cut short.
        let items: String = (0..500).map(|i| format!("- [ ] task {i}\n")).collect();
        let html = render_excerpt(&format!("{items}- LAST")).unwrap();
        assert!(!html.contains("LAST"), "the whole list was rendered");
        assert!(html.len() < 4_000, "{} bytes", html.len());
        // Cut at an item boundary, with every open tag closed.
        assert!(html.trim_end().ends_with("</li>\n</ul>"), "{html}");
        // The same inside a nested list: both lists are closed.
        let nested: String = (0..500).map(|i| format!("  - sub {i}\n")).collect();
        let html = render_excerpt(&format!("- top\n{nested}- LAST")).unwrap();
        assert!(!html.contains("LAST"), "the whole list was rendered");
        assert_eq!(
            html.matches("<ul>").count(),
            html.matches("</ul>").count(),
            "{html}"
        );
        assert_eq!(
            html.matches("<li>").count(),
            html.matches("</li>").count(),
            "{html}"
        );
    }

    // ── Body outline (#185) ──

    fn body(src: &str) -> RenderedBody {
        render_body(src, &HashMap::new(), &[])
    }

    #[test]
    fn outline_lists_h2_and_h3_in_order_with_matching_ids() {
        let r = body("# Title\n\n## Status\n\ntext\n\n### Detail\n\n## Goals\n\n#### Deep\n");
        let got: Vec<_> = r
            .outline
            .iter()
            .map(|e| (e.level, e.text.as_str(), e.id.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                (2, "Status", "ember-h-0"),
                (3, "Detail", "ember-h-1"),
                (2, "Goals", "ember-h-2"),
            ]
        );
        // Every outline id is on the matching heading in the rendered body.
        assert!(
            r.html.contains(r#"<h2 id="ember-h-0">Status</h2>"#),
            "{}",
            r.html
        );
        assert!(
            r.html.contains(r#"<h3 id="ember-h-1">Detail</h3>"#),
            "{}",
            r.html
        );
        assert!(
            r.html.contains(r#"<h2 id="ember-h-2">Goals</h2>"#),
            "{}",
            r.html
        );
        // h1 and h4 are not in the outline and get no id.
        assert!(r.html.contains("<h1>Title</h1>"), "{}", r.html);
        assert!(r.html.contains("<h4>Deep</h4>"), "{}", r.html);
    }

    #[test]
    fn outline_text_is_plain_text_of_the_heading() {
        let mut map = HashMap::new();
        map.insert("alice".to_string(), NodeId(uuid::Uuid::nil()));
        let r = render_body(
            "## Ask **[[Alice|her]]** about `code` & [docs](https://x)\n",
            &map,
            &[],
        );
        assert_eq!(r.outline[0].text, "Ask her about code & docs");
    }

    #[test]
    fn setext_headings_count_too() {
        let r = body("Status\n------\n\ntext\n");
        assert_eq!(r.outline.len(), 1);
        assert_eq!(r.outline[0].text, "Status");
        assert!(r.html.contains(r#"<h2 id="ember-h-0">"#), "{}", r.html);
    }

    #[test]
    fn empty_headings_get_no_outline_entry() {
        let r = body("##\n\n## Real\n");
        let texts: Vec<_> = r.outline.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(texts, ["Real"]);
    }

    #[test]
    fn outline_shows_from_three_entries() {
        assert_eq!(body("## a\n## b\n").visible_outline(), None);
        assert_eq!(
            body("## a\n## b\n### c\n")
                .visible_outline()
                .map(<[_]>::len),
            Some(OUTLINE_MIN_HEADINGS)
        );
        assert_eq!(body("").visible_outline(), None);
    }

    #[test]
    fn body_html_matches_render_markdown_apart_from_heading_ids() {
        let src = "## A\n\nSome *text* with [[x]].\n\n- [ ] t\n";
        let map = HashMap::new();
        let plain = render_markdown(src, &map, &[]);
        let with_ids = render_body(src, &map, &[])
            .html
            .replace(r#" id="ember-h-0""#, "");
        assert_eq!(plain, with_ids);
    }

    /// SECURITY: only the generated `ember-h-N` ids on h2/h3 survive the
    /// sanitiser. A user-written id could otherwise shadow an app element
    /// (`getElementById`) or a `window` global (DOM clobbering).
    #[test]
    fn user_written_ids_are_stripped() {
        let r = body(
            "<h2 id=\"node-tasks-heading\">x</h2>\n\n<div id=\"ember-h-0\">y</div>\n\n<h3 id=\"ember-h-9x\">z</h3>\n\n<a id=\"ember-h-1\">w</a>\n",
        );
        assert!(!r.html.contains("node-tasks-heading"), "{}", r.html);
        assert!(!r.html.contains("id="), "{}", r.html);
        // The plain renderers keep no ids at all.
        assert!(!render_markdown("## A\n", &HashMap::new(), &[]).contains("id="));
        assert!(!render_markdown_plain("## A\n").contains("id="));
    }
}
