use crate::when::Timestamp;
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::id::{NodeId, NodeLinkId};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NodeLink {
    pub id: NodeLinkId,
    pub node_id: NodeId,
    pub name: String,
    pub url: String,
    pub created_at: Timestamp,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, Validate)]
pub struct CreateNodeLinkRequest {
    #[garde(length(min = 1, max = 500))]
    pub name: String,
    #[garde(length(min = 1, max = 2048), custom(web_url))]
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, Validate)]
pub struct UpdateNodeLinkRequest {
    #[garde(length(min = 1, max = 500))]
    pub name: Option<String>,
    #[garde(length(min = 1, max = 2048), custom(web_url_if_set))]
    pub url: Option<String>,
}

/// Is `url` one the app may put in an `href`: `http://` or `https://`,
/// from its first character, with no control characters.
///
/// SECURITY: a stored link is shown to everyone who can see its node. The
/// UI adds `https://` to a bare address, but the API took anything, so an
/// editor could store `javascript:…` on a shared node; only the page's
/// CSP and `rel="noopener"` stood in the way (2026-11-10). Checked from
/// the first character on purpose: browsers skip leading whitespace, so
/// `" javascript:…"` must not pass.
#[must_use]
pub fn is_web_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    rest.is_some_and(|host| !host.is_empty()) && !url.chars().any(char::is_control)
}

/// A link written as `[label](url)` that reached a title as plain text
/// (#445): pasted from a tool that escapes Markdown (`\[label\](url)`),
/// the parser reads it as words. `range` is the whole of it, `label` and
/// `url` its parts. Only a web address ([`is_web_url`]) counts, and a
/// label holds no `[` or `]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenLink {
    pub range: std::ops::Range<usize>,
    pub label: std::ops::Range<usize>,
    pub url: std::ops::Range<usize>,
}

/// Every [`WrittenLink`] in `text`, in order. One pass: each `[` is
/// looked at once, and a label or an address ends at the first character
/// that can't be in it.
#[must_use]
pub fn written_links(text: &str) -> Vec<WrittenLink> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'[' {
            i += 1;
            continue;
        }
        // The label: up to the first `]`, with no `[` before it.
        let label_start = i + 1;
        let mut j = label_start;
        while j < bytes.len() && !matches!(bytes[j], b'[' | b']') {
            j += 1;
        }
        if j >= bytes.len() || bytes[j] == b'[' || j == label_start {
            i = j.max(i + 1);
            continue;
        }
        let label_end = j;
        // `](`, then the address up to `)`.
        if bytes.get(j + 1) != Some(&b'(') {
            i = j + 1;
            continue;
        }
        let url_start = j + 2;
        let mut k = url_start;
        // A `[` ends it too (an address writes one as `%5B`): each
        // character is then scanned for one address at most.
        while k < bytes.len() && !matches!(bytes[k], b')' | b'[') && !bytes[k].is_ascii_whitespace()
        {
            k += 1;
        }
        if k < bytes.len() && bytes[k] == b')' && is_web_url(&text[url_start..k]) {
            found.push(WrittenLink {
                range: i..k + 1,
                label: label_start..label_end,
                url: url_start..k,
            });
            i = k + 1;
        } else {
            i = j + 1;
        }
    }
    found
}

/// The web addresses written bare in `text` (#445): where an `http://`
/// or `https://` starts a word, up to the next white space or `<`, `>`,
/// `"`, `` ` ``. Punctuation that ends a sentence is left off the end
/// (`.`, `,`, `;`, `:`, `!`, `?`, `'`), and so is a `)` the address did
/// not open (`(see https://a.b/x)`). Each range passes [`is_web_url`].
///
/// One pass, linear in the text: a title is typed by anyone who edits
/// the node, and this runs on every render.
#[must_use]
pub fn bare_web_urls(text: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let starts_word = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        let rest = &bytes[i..];
        let scheme = if rest.len() >= 8 && rest[..8].eq_ignore_ascii_case(b"https://") {
            8
        } else if rest.len() >= 7 && rest[..7].eq_ignore_ascii_case(b"http://") {
            7
        } else {
            0
        };
        if scheme == 0 || !starts_word {
            i += 1;
            continue;
        }
        let mut end = i + scheme;
        while end < bytes.len() {
            let b = bytes[end];
            if b.is_ascii_whitespace() || matches!(b, b'<' | b'>' | b'"' | b'`') {
                break;
            }
            // Other white space (a no-break space) ends it too.
            if let Some(c) = text[end..].chars().next() {
                if c.is_whitespace() || c.is_control() {
                    break;
                }
                end += c.len_utf8();
            } else {
                break;
            }
        }
        // Trim what ends the sentence, and a `)` the address did not open.
        // Counted once and kept up to date: recounting per character
        // would be quadratic on an address followed by many dots.
        let (mut opened, mut closed) = text[i..end].bytes().fold((0usize, 0usize), |(o, c), b| {
            (o + usize::from(b == b'('), c + usize::from(b == b')'))
        });
        while let Some(last) = text[i..end].chars().last() {
            let unopened = last == ')' && closed > opened;
            if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '\'') || unopened {
                end -= last.len_utf8();
                closed -= usize::from(last == ')');
                opened -= usize::from(last == '(');
            } else {
                break;
            }
        }
        if is_web_url(&text[i..end]) && end > i + scheme {
            found.push(i..end);
        }
        i = end.max(i + 1);
    }
    found
}

/// `url` as typed, with `https://` in front when it names no web scheme.
/// What the link forms send, so a bare `example.com` is a link and the
/// API's [`is_web_url`] rule has something to accept.
#[must_use]
pub fn with_web_scheme(url: &str) -> String {
    let url = url.trim();
    if is_web_url(url) {
        url.to_string()
    } else {
        format!("https://{url}")
    }
}

const NOT_A_WEB_URL: &str = "must start with http:// or https://";

/// garde rule: [`is_web_url`].
pub fn web_url(url: &str, (): &()) -> garde::Result {
    if is_web_url(url) {
        Ok(())
    } else {
        Err(garde::Error::new(NOT_A_WEB_URL))
    }
}

/// garde rule for an update: an absent URL is left alone.
#[allow(clippy::ref_option)] // garde hands a custom rule `&Option<T>`
pub fn web_url_if_set(url: &Option<String>, ctx: &()) -> garde::Result {
    url.as_deref().map_or(Ok(()), |u| web_url(u, ctx))
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_written_link_is_found_in_words() {
        let found = |t: &str| -> Vec<(String, String)> {
            super::written_links(t)
                .into_iter()
                .map(|l| (t[l.label].to_string(), t[l.url].to_string()))
                .collect()
        };
        assert_eq!(
            found("Reschedule via [the booking page](https://a.b/x?y=1) today"),
            [(
                "the booking page".to_string(),
                "https://a.b/x?y=1".to_string()
            )]
        );
        // Not a web address, an empty label, a broken shape: words.
        for words in [
            "[x](javascript:alert(1))",
            "[](https://a.b)",
            "[x] (https://a.b)",
            "[x](https://a.b",
            "[a [b](https://a.b)",
            "[x](https://a b)",
        ] {
            let got = found(words);
            assert!(got.iter().all(|(l, _)| l == "b"), "{words}: {got:?}");
        }
        let start = std::time::Instant::now();
        for text in [
            "[".repeat(300_000) + &"](".repeat(300_000),
            "[a](https://a.b/".repeat(100_000),
            "[a]".repeat(200_000),
        ] {
            let _ = super::written_links(&text);
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn bare_addresses_are_found_and_end_where_the_sentence_does() {
        let found = |t: &str| -> Vec<String> {
            super::bare_web_urls(t)
                .into_iter()
                .map(|r| t[r].to_string())
                .collect()
        };
        assert_eq!(
            found("Book via https://example.com/b/abc123."),
            ["https://example.com/b/abc123"]
        );
        assert_eq!(
            found("(see http://a.b/x_(y)) and HTTPS://C.D/?q=1&r=2, then"),
            ["http://a.b/x_(y)", "HTTPS://C.D/?q=1&r=2"]
        );
        assert_eq!(found("go https://a.b/c\u{a0}now"), ["https://a.b/c"]);
        // Not an address: no host, another scheme, inside a word.
        assert!(found("https:// and javascript:alert(1) and xhttps://a.b").is_empty());
        assert!(found("").is_empty());
        assert_eq!(found("<https://a.b>"), ["https://a.b"]);
    }

    #[test]
    fn finding_addresses_is_linear_on_hostile_input() {
        let start = std::time::Instant::now();
        for text in [
            "https://".repeat(200_000),
            format!("https://a.b/{}", ".".repeat(400_000)),
            format!("https://a.b/{}", ")".repeat(400_000)),
        ] {
            let _ = super::bare_web_urls(&text);
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }

    use super::*;

    #[test]
    fn only_http_and_https_links_are_web_urls() {
        for ok in [
            "https://example.com",
            "http://example.com/a?b=c#d",
            "HTTPS://Example.com",
        ] {
            assert!(is_web_url(ok), "{ok}");
        }
        for bad in [
            "javascript:alert(1)",
            " javascript:alert(1)",
            "\tjavascript:alert(1)",
            "data:text/html,<script>1</script>",
            "vbscript:x",
            "file:///etc/passwd",
            "example.com",
            "//example.com",
            "https://",
            "https://exa\nmple.com",
            " https://example.com",
            "",
        ] {
            assert!(!is_web_url(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_bare_address_gets_https_and_a_web_url_is_kept() {
        assert_eq!(with_web_scheme(" example.com/a "), "https://example.com/a");
        assert_eq!(with_web_scheme("http://example.com"), "http://example.com");
        // Another scheme typed in becomes part of an https address: the
        // browser asks a host for it and runs nothing.
        assert_eq!(
            with_web_scheme("javascript:alert(1)"),
            "https://javascript:alert(1)"
        );
        // A control character inside is still refused by the API.
        assert!(!is_web_url(&with_web_scheme("exa\nmple.com")));
    }

    #[test]
    fn link_requests_refuse_other_schemes() {
        let create = |url: &str| CreateNodeLinkRequest {
            name: "n".to_string(),
            url: url.to_string(),
        };
        assert!(create("https://example.com").validate().is_ok());
        assert!(create("javascript:alert(1)").validate().is_err());
        let update = |url: Option<&str>| UpdateNodeLinkRequest {
            name: None,
            url: url.map(str::to_string),
        };
        assert!(update(None).validate().is_ok());
        assert!(update(Some("https://example.com")).validate().is_ok());
        assert!(update(Some("javascript:alert(1)")).validate().is_err());
    }
}
