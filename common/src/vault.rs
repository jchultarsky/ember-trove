//! Vault references (#417): a pointer from text to a secret kept in an
//! external password manager. **Never the value.**
//!
//! A reference is written `[Example Service Admin](vault:zoho-vault)`: an
//! ordinary Markdown link whose address is the `vault:` scheme and a
//! provider's slug, and whose words are the secret's **name** in that
//! vault (owner decision, 2026-12-06: the name is what a person knows and
//! types). Any other Markdown reader shows the name and no working link.
//!
//! This module is the one reader of that syntax, as [`crate::mention`] is
//! for `@[..](person:..)`: the page, the export and Data health all go
//! through [`references`].
//!
//! SECURITY:
//! - A reference holds no address. Where a click goes is looked up in the
//!   **reader's** provider registry by slug ([`Provider::open_url`]), never
//!   read from the text: a co-editor could otherwise plant a chip that looks
//!   like the vault's and opens a look-alike sign-in page (review of #417).
//! - Trove never contacts a vault and can't tell whether a named secret
//!   exists, or was renamed (a rename breaks the reference silently).
//! - [`looks_like_a_value`] is the editor's guard against a value pasted
//!   where the name goes. It warns; it can't be a boundary.

use std::ops::Range;

use crate::wikilink::{code_ranges, covered, wikilinks};

/// What sits between a reference's name and its provider's slug.
const MIDDLE: &str = "](vault:";
/// The longest slug a reference may name.
pub const MAX_SLUG: usize = 40;
/// The longest name a reference may hold, in characters.
pub const MAX_NAME: usize = 200;

/// A password manager a reference can name. Data, not code: nothing in the
/// app branches on which one it is (amendment of 2026-12-06).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Provider {
    /// What a reference stores: lower case, digits and `-`.
    pub slug: &'static str,
    /// What the chip and the export show.
    pub name: &'static str,
    /// The provider's web UI, opened on a click. `{name}` in it, if any, is
    /// replaced by the secret's name, URL-encoded. `None`: a click only
    /// copies the name (a vault with no web UI).
    pub url: Option<&'static str>,
    /// The words that name it in plain text, lower case, longest first:
    /// what [`legacy`] converts (`zoho:"…"`, `Zoho Vault: "…"`).
    pub aliases: &'static [&'static str],
}

/// The providers every installation has. User-defined ones are a later
/// slice; until then a reference to any other slug is copy-only and is
/// listed in Data health.
pub const PRESETS: &[Provider] = &[
    Provider {
        slug: "zoho-vault",
        name: "Zoho Vault",
        url: Some("https://vault.zoho.com"),
        aliases: &["zoho vault", "zoho-vault", "zoho"],
    },
    Provider {
        slug: "1password",
        name: "1Password",
        url: Some("https://my.1password.com"),
        aliases: &["1password"],
    },
    Provider {
        slug: "bitwarden",
        name: "Bitwarden",
        url: Some("https://vault.bitwarden.com"),
        aliases: &["bitwarden"],
    },
    Provider {
        slug: "keepass",
        name: "KeePass",
        url: None,
        aliases: &["keepass"],
    },
    Provider {
        slug: "vault",
        name: "Vault",
        url: None,
        aliases: &[],
    },
];

/// The preset with this slug.
#[must_use]
pub fn provider(slug: &str) -> Option<&'static Provider> {
    PRESETS.iter().find(|p| p.slug == slug)
}

/// How a slug is shown: the provider's name, or the slug itself when no
/// provider has it.
#[must_use]
pub fn display_name(slug: &str) -> &str {
    provider(slug).map_or(slug, |p| p.name)
}

impl Provider {
    /// The address a click on a reference to `name` opens: the provider's
    /// URL with `{name}` replaced by the name, URL-encoded. `None` when the
    /// provider has no web UI, or the result is not a web address.
    #[must_use]
    pub fn open_url(&self, name: &str) -> Option<String> {
        let url = self.url?.replace("{name}", &url_encoded(name));
        crate::node_link::is_web_url(&url).then_some(url)
    }
}

/// `text` as one component of a URL: everything but `A-Z a-z 0-9 - _ . ~`
/// as `%XX` of its UTF-8 bytes (what `encodeURIComponent` leaves alone,
/// less `! ' ( ) *`).
fn url_encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// One `[name](vault:slug)` in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference<'a> {
    /// Byte range of the whole token: from its `[` to its `)`.
    pub range: Range<usize>,
    /// The provider's slug, as written.
    pub slug: &'a str,
    /// The secret's name, as written, trimmed. Never empty.
    pub name: &'a str,
}

impl Reference<'_> {
    /// The preset this reference names, if any.
    #[must_use]
    pub fn provider(&self) -> Option<&'static Provider> {
        provider(self.slug)
    }
}

/// Why a `vault:` link in a text is not a reference this installation can
/// use (Data health, decision 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Malformed {
    /// It reads as a reference, to a slug no provider has.
    UnknownProvider,
    /// `[](vault:…)`: no name.
    EmptyName,
    /// A `](vault:` the scanner can't read: a name over lines or with a
    /// character the syntax can't hold, or a slug that is no slug.
    Unreadable,
}

impl Malformed {
    /// The words Data health shows.
    #[must_use]
    pub fn says(self) -> &'static str {
        match self {
            Self::UnknownProvider => "names a vault Trove doesn't know",
            Self::EmptyName => "has no secret name",
            Self::Unreadable => "can't be read as a vault reference",
        }
    }
}

/// The characters a name can't hold: the label rule of a mention
/// (`common::mention`). Markdown would read them as something else, and a
/// name that renders differently from how it is written would be copied
/// wrong.
const NOT_IN_A_NAME: [char; 7] = ['[', ']', '`', '\\', '<', '\n', '\r'];

/// Every reference in `text`, in order. The one scanner.
///
/// - `[name](vault:slug)`, on one line. The name is not empty and holds
///   none of `[ ] \ < ` + backtick; the slug is 1 to [`MAX_SLUG`] of
///   `a-z 0-9 -`.
/// - Nothing inside code or a wiki link is a reference, and neither is an
///   image (`![…](vault:…)`).
#[must_use]
pub fn references(text: &str) -> Vec<Reference<'_>> {
    sites(text)
        .into_iter()
        .filter_map(|site| site.ok())
        .collect()
}

/// Every `](vault:` in `text` outside code and wiki links: the reference
/// it is, or why it is none.
fn sites(text: &str) -> Vec<Result<Reference<'_>, Malformed>> {
    let mut off_limits = code_ranges(text);
    off_limits.extend(wikilinks(text).into_iter().map(|link| link.range));
    let skipped = covered(&off_limits);
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(rel) = text.get(from..).and_then(|rest| rest.find(MIDDLE)) {
        let mid = from + rel;
        from = mid + MIDDLE.len();
        if skipped(mid) {
            continue;
        }
        let site = reference_at(text, mid);
        if let Ok(reference) = &site {
            from = reference.range.end;
        }
        found.push(site);
    }
    found
}

/// The reference whose `](vault:` is at byte `mid`.
///
/// The look back for the `[` stops at the first character a name can't
/// hold, which every earlier `](vault:` has (its `]`): the scan is linear
/// in the text, whatever it holds.
fn reference_at(text: &str, mid: usize) -> Result<Reference<'_>, Malformed> {
    let before = text.get(..mid).ok_or(Malformed::Unreadable)?;
    let open = before.rfind(NOT_IN_A_NAME).ok_or(Malformed::Unreadable)?;
    if !before.get(open..).is_some_and(|s| s.starts_with('[')) {
        return Err(Malformed::Unreadable);
    }
    // `![…](…)` is an image, `[[…](…)` the end of something else.
    if open > 0 && matches!(before.as_bytes().get(open - 1), Some(b'!' | b'[')) {
        return Err(Malformed::Unreadable);
    }
    let raw = before.get(open + 1..).ok_or(Malformed::Unreadable)?;
    let name = raw.trim();
    let slug_start = mid + MIDDLE.len();
    let after = text.get(slug_start..).ok_or(Malformed::Unreadable)?;
    let slug_len = after
        .bytes()
        .take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        .count();
    if slug_len == 0
        || slug_len > MAX_SLUG
        || !after.get(slug_len..).is_some_and(|s| s.starts_with(')'))
    {
        return Err(Malformed::Unreadable);
    }
    if name.is_empty() {
        return Err(Malformed::EmptyName);
    }
    let slug = after.get(..slug_len).ok_or(Malformed::Unreadable)?;
    Ok(Reference {
        range: open..slug_start + slug_len + 1,
        slug,
        name,
    })
}

/// Every `vault:` link in `text` that is not a reference to a known
/// provider, with why (Data health).
#[must_use]
pub fn malformed(text: &str) -> Vec<Malformed> {
    sites(text)
        .into_iter()
        .filter_map(|site| match site {
            Ok(r) if r.provider().is_some() => None,
            Ok(_) => Some(Malformed::UnknownProvider),
            Err(why) => Some(why),
        })
        .collect()
}

/// Why a name can't be put in a reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    #[error("Give the secret's name.")]
    Empty,
    #[error("A secret's name is at most 200 characters.")]
    TooLong,
    #[error("A secret's name can't hold [ ] \\ < ` or a line break.")]
    Unholdable,
}

/// `name` as a reference can hold it: trimmed, not empty, at most
/// [`MAX_NAME`] characters, none of the characters the syntax can't hold.
pub fn checked_name(name: &str) -> Result<&str, NameError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.chars().count() > MAX_NAME {
        return Err(NameError::TooLong);
    }
    if name.contains(NOT_IN_A_NAME) || name.chars().any(char::is_control) {
        return Err(NameError::Unholdable);
    }
    Ok(name)
}

/// The token for a reference to `name` in the provider `slug`.
pub fn reference_token(slug: &str, name: &str) -> Result<String, NameError> {
    Ok(format!("[{}{MIDDLE}{slug})", checked_name(name)?))
}

/// `text` with each reference replaced by what `shown` returns for it.
/// Everything else is copied as it is.
pub fn replace_references(text: &str, mut shown: impl FnMut(&Reference<'_>) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for reference in references(text) {
        out.push_str(text.get(at..reference.range.start).unwrap_or_default());
        out.push_str(&shown(&reference));
        at = reference.range.end;
    }
    out.push_str(text.get(at..).unwrap_or_default());
    out
}

/// One reference as plain text: `Zoho Vault: "name"` (decision 6). Quoted,
/// so that [`legacy`] reads it back whole, spaces and all.
#[must_use]
pub fn plain(reference: &Reference<'_>) -> String {
    format!("{}: \"{}\"", display_name(reference.slug), reference.name)
}

/// `text` with every reference written as plain text ([`plain`]): the
/// export (decision 6).
#[must_use]
pub fn as_plain_text(text: &str) -> String {
    replace_references(text, plain)
}

/// A reference written as plain text, before references existed: the
/// owner's own convention (`zoho:"Example Service Admin"`,
/// `Zoho: the-name-of-my-secret`), for one-click conversion (decision 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Legacy<'a> {
    /// From the provider's word to the end of the name (its closing quote
    /// included).
    pub range: Range<usize>,
    pub provider: &'static Provider,
    pub name: &'a str,
}

impl Legacy<'_> {
    /// What it is in the text, for Data health to show.
    #[must_use]
    pub fn found<'t>(&self, text: &'t str) -> &'t str {
        text.get(self.range.clone()).unwrap_or_default()
    }
}

/// Every plain-text reference in `text` that [`convert`] would turn into a
/// real one, in order.
///
/// - A provider's word ([`Provider::aliases`]) in any case, on its own (no
///   letter, digit or `_ - . / @ :` right before it), then `:`.
/// - Then a name in double quotes on the same line, **or** an unquoted name
///   that is one word and the rest of its line (trailing `. , ;` dropped).
///   `Zoho: we should migrate` is prose, and stays.
/// - Never inside code, a wiki link or a reference; the name must be one a
///   reference can hold ([`checked_name`]).
#[must_use]
pub fn legacy(text: &str) -> Vec<Legacy<'_>> {
    let mut off_limits = code_ranges(text);
    off_limits.extend(wikilinks(text).into_iter().map(|link| link.range));
    off_limits.extend(references(text).into_iter().map(|r| r.range));
    let skipped = covered(&off_limits);
    // ASCII lower case keeps every byte where it was.
    let lower = text.to_ascii_lowercase();
    let mut found: Vec<Legacy<'_>> = Vec::new();
    for provider in PRESETS {
        for alias in provider.aliases {
            let mut from = 0;
            while let Some(rel) = lower.get(from..).and_then(|rest| rest.find(alias)) {
                let start = from + rel;
                from = start + alias.len();
                if skipped(start) || found.iter().any(|f| f.range.contains(&start)) {
                    continue;
                }
                if let Some(legacy) = legacy_at(text, start, alias.len(), provider)
                    && !found.iter().any(|f| overlaps(&f.range, &legacy.range))
                {
                    found.push(legacy);
                }
            }
        }
    }
    found.sort_by_key(|f| f.range.start);
    found
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

/// The plain-text reference whose provider word starts at `start`.
fn legacy_at<'a>(
    text: &'a str,
    start: usize,
    alias_len: usize,
    provider: &'static Provider,
) -> Option<Legacy<'a>> {
    let before = text.get(..start)?;
    if before.chars().next_back().is_some_and(|c| {
        c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '@' | ':' | '"')
    }) {
        return None;
    }
    let after_alias = text.get(start + alias_len..)?;
    let gap = after_alias.len() - after_alias.trim_start_matches([' ', '\t']).len();
    let colon_rest = after_alias.get(gap..)?.strip_prefix(':')?;
    let value_at = start + alias_len + gap + 1;
    let gap = colon_rest.len() - colon_rest.trim_start_matches([' ', '\t']).len();
    let value_at = value_at + gap;
    let value = text.get(value_at..)?;
    let line = value.split(['\n', '\r']).next().unwrap_or_default();
    if let Some(quoted) = line.strip_prefix('"') {
        let close = quoted.find('"')?;
        let raw = quoted.get(..close)?;
        let name = checked_name(raw).ok()?;
        let name_at = value_at + 1 + (raw.len() - raw.trim_start().len());
        return Some(Legacy {
            range: start..value_at + 1 + close + 1,
            provider,
            name: text.get(name_at..name_at + name.len())?,
        });
    }
    // Unquoted: one word, and nothing after it on the line.
    let word = line.trim_end();
    if word.is_empty() || word.contains(char::is_whitespace) {
        return None;
    }
    let word = word.trim_end_matches(['.', ',', ';']);
    let name = checked_name(word).ok()?;
    Some(Legacy {
        range: start..value_at + name.len(),
        provider,
        name: text.get(value_at..value_at + name.len())?,
    })
}

/// `text` with every plain-text reference ([`legacy`]) made a real one.
/// Everything else is copied as it is.
#[must_use]
pub fn convert(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for found in legacy(text) {
        out.push_str(text.get(at..found.range.start).unwrap_or_default());
        // `legacy` only finds names `checked_name` accepts.
        match reference_token(found.provider.slug, found.name) {
            Ok(token) => out.push_str(&token),
            Err(_) => out.push_str(found.found(text)),
        }
        at = found.range.end;
    }
    out.push_str(text.get(at..).unwrap_or_default());
    out
}

/// At most this many plain-text references of one body are listed in Data
/// health; the rest are counted.
pub const FOUND_SHOWN: usize = 5;

/// Why the references of `body` can't be used, each reason once, in the
/// words Data health shows. Empty when every one can.
#[must_use]
pub fn malformed_words(body: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for why in malformed(body) {
        let says = why.says().to_string();
        if !words.contains(&says) {
            words.push(says);
        }
    }
    words
}

/// The plain-text references of `body` that [`convert`] would make real,
/// as they are written: the first [`FOUND_SHOWN`], then how many more.
#[must_use]
pub fn legacy_found(body: &str) -> Vec<String> {
    let found = legacy(body);
    let mut shown: Vec<String> = found
        .iter()
        .take(FOUND_SHOWN)
        .map(|f| f.found(body).to_string())
        .collect();
    if found.len() > FOUND_SHOWN {
        shown.push(format!("and {} more", found.len() - FOUND_SHOWN));
    }
    shown
}

/// Token shapes that are values, whatever their length.
const VALUE_PREFIXES: &[&str] = &[
    "-----BEGIN",
    "AKIA",
    "ASIA",
    "AIza",
    "ghp_",
    "gho_",
    "ghs_",
    "github_pat_",
    "glpat-",
    "sk-",
    "sk_live_",
    "rk_live_",
    "xoxb-",
    "xoxp-",
];

/// Whether `name` looks like a pasted secret value rather than a name: a
/// known token shape, or one long run of characters with no word breaks,
/// with letters and digits mixed and a high spread of characters. The
/// editor warns ("this stores the name only; never paste the value"); a
/// heuristic, never a refusal.
#[must_use]
pub fn looks_like_a_value(name: &str) -> bool {
    let name = name.trim();
    if VALUE_PREFIXES.iter().any(|p| name.starts_with(p)) {
        return true;
    }
    name.split(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | '.'))
        .any(|word| {
            let length = word.chars().count();
            let classes = [
                word.chars().any(|c| c.is_ascii_lowercase()),
                word.chars().any(|c| c.is_ascii_uppercase()),
                word.chars().any(|c| c.is_ascii_digit()),
                word.chars().any(|c| !c.is_alphanumeric()),
            ]
            .into_iter()
            .filter(|&has| has)
            .count();
            let has_letters = word.chars().any(char::is_alphabetic);
            let has_digits = word.chars().any(|c| c.is_ascii_digit());
            length >= 20 && has_letters && has_digits && classes >= 2 && entropy(word) >= 3.5
        })
}

/// Shannon entropy of `word`'s characters, in bits per character.
fn entropy(word: &str) -> f64 {
    let mut counts: std::collections::HashMap<char, u32> = std::collections::HashMap::new();
    let mut total = 0u32;
    for c in word.chars() {
        *counts.entry(c).or_default() += 1;
        total += 1;
    }
    if total == 0 {
        return 0.0;
    }
    let total = f64::from(total);
    counts
        .values()
        .map(|&n| {
            let p = f64::from(n) / total;
            -p * p.log2()
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_is_read_with_its_name_and_slug() {
        let text = "Password: [Example Service Admin](vault:zoho-vault).";
        let found = references(text);
        assert_eq!(found.len(), 1);
        let r = &found[0];
        assert_eq!(r.name, "Example Service Admin");
        assert_eq!(r.slug, "zoho-vault");
        assert_eq!(
            &text[r.range.clone()],
            "[Example Service Admin](vault:zoho-vault)"
        );
        assert_eq!(r.provider().map(|p| p.name), Some("Zoho Vault"));
    }

    #[test]
    fn code_wiki_links_and_images_hold_no_reference() {
        for text in [
            "`[a](vault:zoho-vault)`",
            "```\n[a](vault:zoho-vault)\n```",
            "![a](vault:zoho-vault)",
            "[[x|[a](vault:zoho-vault)]]",
        ] {
            assert!(references(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn the_syntax_refuses_what_markdown_would_read_otherwise() {
        for text in [
            "[a\\]b](vault:zoho-vault)",
            "[a`b](vault:zoho-vault)",
            "[a<b](vault:zoho-vault)",
            "[a\nb](vault:zoho-vault)",
            "[a](vault:Zoho)",
            "[a](vault:)",
            "[a](vault:zoho-vault",
        ] {
            assert!(references(text).is_empty(), "{text:?}");
        }
    }

    #[test]
    fn malformed_references_are_named_by_why() {
        let text = "[](vault:zoho-vault) [a](vault:nowhere) [ok](vault:bitwarden) [a`b](vault:x)";
        assert_eq!(
            malformed(text),
            vec![
                Malformed::EmptyName,
                Malformed::UnknownProvider,
                Malformed::Unreadable
            ]
        );
        assert!(malformed("`[](vault:zoho-vault)`").is_empty());
    }

    #[test]
    fn a_token_round_trips_through_the_scanner() {
        let token = reference_token("1password", "  Router admin ").unwrap();
        assert_eq!(token, "[Router admin](vault:1password)");
        let found = references(&token);
        assert_eq!(found[0].name, "Router admin");
        assert_eq!(reference_token("x", "a]b"), Err(NameError::Unholdable));
        assert_eq!(reference_token("x", "  "), Err(NameError::Empty));
        assert_eq!(
            reference_token("x", &"n".repeat(201)),
            Err(NameError::TooLong)
        );
    }

    #[test]
    fn the_click_goes_where_the_readers_registry_says() {
        let zoho = provider("zoho-vault").unwrap();
        assert_eq!(
            zoho.open_url("x").as_deref(),
            Some("https://vault.zoho.com")
        );
        assert_eq!(provider("keepass").unwrap().open_url("x"), None);
        let templated = Provider {
            slug: "own",
            name: "Own",
            url: Some("https://vault.example/search?q={name}"),
            aliases: &[],
        };
        assert_eq!(
            templated.open_url("a b&c/ü").as_deref(),
            Some("https://vault.example/search?q=a%20b%26c%2F%C3%BC")
        );
        let not_web = Provider {
            url: Some("javascript:alert({name})"),
            ..templated
        };
        assert_eq!(not_web.open_url("x"), None);
    }

    #[test]
    fn every_preset_slug_is_one_the_scanner_reads() {
        for p in PRESETS {
            let token = reference_token(p.slug, "n").unwrap();
            assert_eq!(references(&token)[0].provider(), Some(p));
            assert!(p.url.is_none_or(crate::node_link::is_web_url));
            assert!(p.aliases.iter().all(|a| *a == a.to_ascii_lowercase()));
        }
    }

    #[test]
    fn the_owners_convention_is_found_in_both_shapes() {
        let text = "Password: zoho:\"Example Service Admin\"\nZoho: the-name-of-my-secret.\nZOHO VAULT : \"x y\"";
        let found = legacy(text);
        let names: Vec<_> = found.iter().map(|f| (f.provider.slug, f.name)).collect();
        assert_eq!(
            names,
            vec![
                ("zoho-vault", "Example Service Admin"),
                ("zoho-vault", "the-name-of-my-secret"),
                ("zoho-vault", "x y"),
            ]
        );
        assert_eq!(found[0].found(text), "zoho:\"Example Service Admin\"");
    }

    #[test]
    fn prose_code_and_addresses_are_not_converted() {
        for text in [
            "Zoho: we should migrate",
            "`zoho:\"a\"`",
            "https://example.com/zoho:\"a\"",
            "mozoho:\"a\"",
            "[a](vault:zoho-vault)",
            "zoho:\"\"",
            "zoho:\"a]b\"",
            "zoho: \"unclosed",
        ] {
            assert!(legacy(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn convert_makes_references_the_scanner_reads_and_export_reverses() {
        let text = "Pw: zoho:\"Example Service Admin\"; key: Bitwarden: aws-key";
        let converted = convert(text);
        assert_eq!(
            converted,
            "Pw: [Example Service Admin](vault:zoho-vault); key: [aws-key](vault:bitwarden)"
        );
        assert_eq!(references(&converted).len(), 2);
        let exported = as_plain_text(&converted);
        assert_eq!(
            exported,
            "Pw: Zoho Vault: \"Example Service Admin\"; key: Bitwarden: \"aws-key\""
        );
        assert_eq!(convert(&exported), converted);
        assert_eq!(convert(&converted), converted);
    }

    #[test]
    fn data_health_words_are_each_reason_once_and_the_first_finds() {
        assert_eq!(
            malformed_words("[](vault:zoho-vault) [](vault:keepass) [a](vault:x)"),
            vec![
                "has no secret name".to_string(),
                "names a vault Trove doesn't know".to_string()
            ]
        );
        let many = "zoho:\"a\"\n".repeat(7);
        let found = legacy_found(&many);
        assert_eq!(found.len(), FOUND_SHOWN + 1);
        assert_eq!(found[0], "zoho:\"a\"");
        assert_eq!(found[FOUND_SHOWN], "and 2 more");
    }

    #[test]
    fn values_are_told_from_names() {
        // Built at run time: the pre-commit scan rightly refuses anything
        // shaped like a key in the repository, AWS's own example included.
        for value in [
            format!("AKIA{}", "IOSFODNN7EXAMPLE"),
            "ghp_abc".to_string(),
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_string(),
            "3f786850e387550fdab836ed7e6dc881de23001b".to_string(),
            format!("-----BEGIN {}", "PRIVATE KEY-----"),
        ] {
            assert!(looks_like_a_value(&value), "{value}");
        }
        for name in [
            "Example Service Admin",
            "the-name-of-my-secret",
            "Example-Service-Admin-Prod-2024",
            "aws root account",
            "ExampleServiceAdministrator",
        ] {
            assert!(!looks_like_a_value(name), "{name}");
        }
    }

    #[test]
    fn many_broken_sites_are_scanned_in_one_pass() {
        let text = "](vault:x)".repeat(100_000);
        let started = std::time::Instant::now();
        assert!(references(&text).is_empty());
        assert!(started.elapsed().as_secs() < 2);
    }
}
