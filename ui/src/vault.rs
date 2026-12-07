//! Vault references on the page (#417). `common::vault` reads the
//! `[name](vault:slug)` syntax; this module shows each one as a chip and
//! acts on a click.
//!
//! **A chip holds no address.** It is a `span` with the provider's slug, the
//! provider's name and the secret's name. A click (or Enter or Space) copies
//! the name and opens the provider's web UI, looked up **then** in the
//! reader's registry (`common::vault::Provider::open_url`). So a text can
//! say which vault, never where a click goes: a co-editor can't make a chip
//! that opens a look-alike sign-in page (review of #417).
//!
//! As for mentions (`crate::mention`), a chip is written **as events,
//! before the HTML is written**, and the sanitizer runs last. The names are
//! `Text` events, which the HTML writer escapes; the tags are fixed strings
//! holding only the slug (`a-z 0-9 -`). Each render gives its chips a class
//! of its own from random bits ([`new_mark`]), which only that render's
//! sanitizer allows. The page's look of a chip, and [`activate`], need it:
//! a writer who types the markup gets words that do nothing.
//!
//! A chip that falls into a writer's attribute leaks nothing: everything in
//! it is in the text already. So, unlike a mention, it is not checked.
//!
//! **The registry is the reader's** (part B of #417): the presets and the
//! reader's own vaults ([`own`]), read once when they sign in. A render
//! reads them tracked, so a page drawn before they arrive is drawn again
//! with their names; a click reads them as they are then.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use common::vault::{Registry, UserVault};
use leptos::prelude::*;
use pulldown_cmark::{CowStr, Event, Tag, TagEnd};
use uuid::Uuid;

thread_local! {
    /// The page's one copy of the reader's own vaults: made by the app
    /// ([`install`]), filled by [`load`] and by the Vaults page.
    static OWN: RefCell<Option<RwSignal<Vec<UserVault>>>> = const { RefCell::new(None) };
}

/// Makes the page's copy of the reader's vaults. Called once, by the app.
pub fn install() {
    OWN.with(|own| {
        own.borrow_mut()
            .get_or_insert_with(|| RwSignal::new(Vec::new()));
    });
}

fn own_signal() -> Option<RwSignal<Vec<UserVault>>> {
    OWN.with(|own| *own.borrow())
}

/// The reader's own vaults, read **tracked**: a view or a render that
/// calls it runs again when they change. None before [`install`] (a test).
pub fn own() -> Vec<UserVault> {
    own_signal().and_then(|s| s.try_get()).unwrap_or_default()
}

/// [`own`], untracked: for an event handler.
pub fn own_untracked() -> Vec<UserVault> {
    own_signal()
        .and_then(|s| s.try_get_untracked())
        .unwrap_or_default()
}

/// Replaces the page's copy (the Vaults page, after a change).
pub fn set_own(vaults: Vec<UserVault>) {
    if let Some(s) = own_signal() {
        s.try_set(vaults);
    }
}

/// Reads the reader's vaults from the server. A failure keeps the presets
/// alone: a chip of their own vault then says its slug and only copies.
pub fn load() {
    wasm_bindgen_futures::spawn_local(async {
        if let Ok(vaults) = crate::api::list_vaults().await {
            set_own(vaults);
        }
    });
}

/// One reference in a text, as `common::vault::references` reads it in the
/// text **as written**, and where it is in the text the parser is given.
pub struct VaultToken {
    pub start: usize,
    pub end: usize,
    pub slug: String,
    pub name: String,
}

impl VaultToken {
    /// The references of `source`, each where `moved` puts it.
    pub fn all(source: &str, moved: &crate::wikilink::Moved) -> Vec<VaultToken> {
        common::vault::references(source)
            .into_iter()
            .map(|r| VaultToken {
                start: moved.at(r.range.start),
                end: moved.at(r.range.end),
                slug: r.slug.to_string(),
                name: r.name.to_string(),
            })
            .collect()
    }
}

/// A class for one render's chips: `m-` and 32 hex digits, like a
/// mention's (`mention::Resolved::mark`), and never the same one.
pub fn new_mark() -> String {
    format!("m-{}", Uuid::new_v4().simple())
}

/// The events one reference becomes, in the words of `registry`.
fn chip<'a>(token: &VaultToken, mark: &str, registry: &Registry<'_>) -> [Event<'a>; 7] {
    let provider = registry.display_name(&token.slug).to_string();
    let action = match registry.provider(&token.slug).and_then(|p| p.url) {
        Some(_) => "copy the name and open the vault",
        None => "copy the name",
    };
    // Only the slug goes into a tag: `a-z 0-9 -`, from the scanner.
    let open = format!(
        r#"<span class="vault-ref {mark}" data-vault="{slug}" role="button" tabindex="0" title="Vault reference: {action}"><span class="vault-ref-provider">"#,
        slug = token.slug,
    );
    [
        Event::InlineHtml(CowStr::from(open)),
        Event::Text(CowStr::from(provider)),
        Event::InlineHtml(CowStr::from("</span>")),
        Event::Text(CowStr::from(": ")),
        Event::InlineHtml(CowStr::from(r#"<span class="vault-ref-name">"#)),
        Event::Text(CowStr::from(token.name.clone())),
        Event::InlineHtml(CowStr::from("</span></span>")),
    ]
}

/// `events` with every one of `tokens` that the parser read as a link (not
/// in an image) replaced by its chip. The chip's events keep the link's
/// range, so a later pass reads them as written by the app.
pub fn with_vault_refs<'a>(
    events: Vec<(Event<'a>, Range<usize>)>,
    tokens: &[VaultToken],
    mark: &str,
) -> Vec<(Event<'a>, Range<usize>)> {
    if tokens.is_empty() {
        return events;
    }
    let own = own();
    let registry = Registry::new(&own);
    let tokens: HashMap<usize, &VaultToken> = tokens.iter().map(|t| (t.start, t)).collect();
    let mut out = Vec::with_capacity(events.len());
    let mut in_image = 0usize;
    let mut events = events.into_iter();
    while let Some((event, range)) = events.next() {
        match &event {
            Event::Start(Tag::Image { .. }) => in_image += 1,
            Event::End(TagEnd::Image) => in_image = in_image.saturating_sub(1),
            _ => {}
        }
        let token = match &event {
            Event::Start(Tag::Link { dest_url, .. })
                if in_image == 0 && dest_url.starts_with("vault:") =>
            {
                tokens
                    .get(&range.start)
                    .filter(|t| t.end == range.end)
                    .copied()
            }
            _ => None,
        };
        let Some(token) = token else {
            out.push((event, range));
            continue;
        };
        // The link's own events are the name, which the scanner has read.
        // (A name holds no `[`: no link inside this one to end first.)
        for (inner, _) in events.by_ref() {
            if matches!(inner, Event::End(TagEnd::Link)) {
                break;
            }
        }
        out.extend(
            chip(token, mark, &registry)
                .into_iter()
                .map(|e| (e, range.clone())),
        );
    }
    out
}

/// The chip `target` is in, if it is one a render wrote: it carries a
/// render's own class, which no text can hold (the sanitizer keeps only its
/// render's).
fn chip_of(target: Option<web_sys::EventTarget>) -> Option<web_sys::Element> {
    use wasm_bindgen::JsCast;
    let element = target?.dyn_into::<web_sys::Element>().ok()?;
    let chip = element.closest("span.vault-ref").ok()??;
    let class = chip.get_attribute("class")?;
    class
        .split_whitespace()
        .any(|c| {
            c.strip_prefix("m-")
                .is_some_and(|hex| hex.len() == 32 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        })
        .then_some(chip)
}

/// Act on a click or a key on the page: on a chip, copy its secret's name
/// and open the provider's web UI in a new tab. Returns whether it acted
/// (the event was a chip's, and its default is prevented: a chip inside a
/// writer's own link must not follow that link).
pub fn activate(ev: &web_sys::Event) -> bool {
    let Some(chip) = chip_of(ev.target()) else {
        return false;
    };
    ev.prevent_default();
    ev.stop_propagation();
    let slug = chip.get_attribute("data-vault").unwrap_or_default();
    let name = chip
        .query_selector(".vault-ref-name")
        .ok()
        .flatten()
        .and_then(|n| n.text_content())
        .unwrap_or_default();
    let own = own_untracked();
    let registry = Registry::new(&own);
    let provider = registry.provider(&slug);
    let Some(window) = web_sys::window() else {
        return true;
    };
    // The copy starts while this page has the focus; the tab opens after.
    // `navigator.clipboard` is only there in a secure context: calling it
    // where it is missing would throw.
    let navigator = window.navigator();
    let copied = js_sys::Reflect::get(&navigator, &"clipboard".into())
        .ok()
        .filter(|c| !c.is_undefined() && !c.is_null())
        .map(|_| navigator.clipboard().write_text(&name));
    let url = provider.and_then(|p| p.open_url(&name));
    let opened = url.as_deref().is_some_and(|url| {
        window
            .open_with_url_and_target_and_features(url, "_blank", "noopener,noreferrer")
            .is_ok()
    });
    let vault = registry.display_name(&slug).to_string();
    wasm_bindgen_futures::spawn_local(async move {
        use crate::components::toast::{ToastLevel, push_toast};
        let copied = match copied {
            Some(promise) => wasm_bindgen_futures::JsFuture::from(promise).await.is_ok(),
            None => false,
        };
        let message = match (copied, opened) {
            (true, true) => format!("Copied the name. Opening {vault}\u{2026}"),
            (true, false) => "Copied the secret's name.".to_string(),
            (false, true) => format!("Opening {vault}. Couldn't copy the name: copy it yourself."),
            (false, false) => "Couldn't copy the name. Select it and copy it yourself.".to_string(),
        };
        push_toast(ToastLevel::Info, message);
    });
    true
}

/// [`activate`] for a key: Enter or Space on a chip that has the focus.
pub fn activate_by_key(ev: &web_sys::KeyboardEvent) -> bool {
    if ev.ctrl_key() || ev.meta_key() || ev.alt_key() {
        return false;
    }
    match ev.key().as_str() {
        "Enter" | " " => activate(ev),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use crate::markdown::{render_markdown, render_markdown_plain, render_note};
    use std::collections::HashMap;

    /// The class a render makes for its chips, taken off.
    fn unmarked(html: &str) -> String {
        let mut out = String::new();
        let mut rest = html;
        while let Some(at) = rest.find(" m-") {
            out.push_str(&rest[..at]);
            rest = &rest[at + 35..];
        }
        out.push_str(rest);
        out
    }

    const CHIP: &str = r#"<span class="vault-ref" data-vault="zoho-vault" role="button" tabindex="0" title="Vault reference: copy the name and open the vault"><span class="vault-ref-provider">Zoho Vault</span>: <span class="vault-ref-name">Example &amp; Admin</span></span>"#;

    #[test]
    fn a_reference_is_a_chip_with_no_address_in_every_renderer() {
        let text = "Password: [Example & Admin](vault:zoho-vault)";
        let titles = HashMap::new();
        for html in [
            render_markdown(text, &titles, &[]),
            render_note(text, &[]),
            render_markdown_plain(text),
        ] {
            assert_eq!(unmarked(&html), format!("<p>Password: {CHIP}</p>\n"));
            assert!(!html.contains("href"), "{html}");
            assert!(html.contains("vault-ref m-"), "{html}");
        }
    }

    #[test]
    fn a_typed_chip_has_no_mark_and_no_way_out() {
        let typed = r#"<span class="vault-ref m-0123456789abcdef0123456789abcdef" data-vault="x" role="link" tabindex="5">n</span>"#;
        let html = render_note(typed, &[]);
        assert!(!html.contains(" m-"), "{html}");
        assert!(!html.contains("role="), "{html}");
        assert!(!html.contains("tabindex"), "{html}");
    }

    #[test]
    fn code_and_images_hold_no_chip() {
        for text in ["`[a](vault:zoho-vault)`", "![a](vault:zoho-vault)"] {
            assert!(!render_note(text, &[]).contains("vault-ref"), "{text}");
        }
    }

    #[test]
    fn a_chip_beside_wiki_links_and_mentions_is_found_where_it_moved() {
        let mut titles = HashMap::new();
        titles.insert(
            "home".to_string(),
            common::id::NodeId(uuid::Uuid::from_u128(1)),
        );
        let html = render_markdown("[[Home]] and [k](vault:keepass)", &titles, &[]);
        assert!(html.contains(r#"data-vault="keepass""#), "{html}");
        assert!(
            html.contains(r#"title="Vault reference: copy the name""#),
            "{html}"
        );
    }

    #[test]
    fn an_unknown_provider_shows_its_slug_and_only_copies() {
        let html = unmarked(&render_note("[n](vault:my-own)", &[]));
        assert!(
            html.contains(r#"<span class="vault-ref-provider">my-own</span>"#),
            "{html}"
        );
        assert!(html.contains("copy the name\""), "{html}");
    }
}
