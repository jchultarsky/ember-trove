//! Companies (S10a, #368; ONTOLOGY §8): a registry of organisations.
//!
//! A company is an entity like a [`Person`](crate::person::Person): a
//! record about the world, not a node and not free text on a person. It
//! is deliberately not a CRM record (no revenue, stage, deal or ticker).
//!
//! **Privacy:** a company is visible only to its owner, the admin
//! included (there is no admin bypass, §14). Its contact details and key
//! links are never logged, indexed for search, sent in a webhook or
//! written to an export.
//!
//! **The domain is a warning, never an identity rule** (§8.1):
//! subsidiaries share a domain and one company has several. Two of an
//! account's companies with the same [`domain_key`] are said to their
//! owner, and a save is never refused for it.
//!
//! This slice carries the core record (owner decision, 2026-11-28). The
//! relationship-to-me labels, a parent company, a logo, links to people
//! and account numbers come later.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::id::CompanyId;
use crate::node_link::is_web_url;
use crate::person::{
    ContactPoint, MAX_ADDRESS, MAX_CONTACT_POINTS, MAX_EMAIL, MAX_PHONE, PersonError,
    contact_points, storable, takes_no_space, valid_email, valid_phone,
};

/// Field limits, in characters. Mirrored by the CHECKs in migration 059.
pub const MAX_NAME: usize = 200;
pub const MAX_LEGAL_NAME: usize = 200;
pub const MAX_ALTERNATE_NAMES: usize = 10;
pub const MAX_WEBSITE: usize = 2048;
pub const MAX_INDUSTRY: usize = 100;
pub const MAX_DESCRIPTION: usize = 500;
pub const MAX_TIME_ZONE: usize = 64;
pub const MAX_KEY_LINKS: usize = 20;
pub const MAX_KEY_LINK_LABEL: usize = 100;
pub const MAX_BODY: usize = 100_000;
/// The longest host name there is.
pub const MAX_DOMAIN: usize = 255;

/// How many companies one account may hold. The list route answers all of
/// an account's companies (it takes no search text, so nothing typed
/// travels in a query string), so the number must have a bound.
pub const MAX_COMPANIES: i64 = 2000;

/// What a create is told at the bound.
pub const TOO_MANY_COMPANIES: &str = "this account has as many companies as it can hold";

/// One of a company's key links: a payroll portal, an expense system, a
/// help desk (§8.1; the entity analogue of a node's External Links).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct KeyLink {
    #[serde(default)]
    pub label: String,
    /// `http://` or `https://` ([`is_web_url`]).
    pub url: String,
}

/// A company in the registry. Only its owner ever receives this.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Company {
    pub id: CompanyId,
    pub owner_id: String,
    pub name: String,
    #[serde(default)]
    pub legal_name: Option<String>,
    #[serde(default)]
    pub alternate_names: Vec<String>,
    #[serde(default)]
    pub website: Option<String>,
    /// A single open label ("logistics", "public sector").
    #[serde(default)]
    pub industry: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// Generic mailboxes (support@, a team inbox): an individual's
    /// address belongs on a Person (§7.1).
    #[serde(default)]
    pub emails: Vec<ContactPoint>,
    #[serde(default)]
    pub phones: Vec<ContactPoint>,
    #[serde(default)]
    pub addresses: Vec<ContactPoint>,
    #[serde(default)]
    pub time_zone: Option<String>,
    #[serde(default)]
    pub key_links: Vec<KeyLink>,
    /// Free Markdown: the narrative (§8.1).
    #[serde(default)]
    pub body: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A company as the list shows it: enough for a card, and no contact
/// detail, key link or body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CompanySummary {
    pub id: CompanyId,
    pub name: String,
    /// With the alternate names: the other names the list's filter finds
    /// a company by.
    #[serde(default)]
    pub legal_name: Option<String>,
    #[serde(default)]
    pub alternate_names: Vec<String>,
    #[serde(default)]
    pub industry: Option<String>,
    #[serde(default)]
    pub website: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    pub updated_at: DateTime<Utc>,
}

/// Another of the caller's own companies, by name: who else is at a
/// domain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CompanyRef {
    pub id: CompanyId,
    pub name: String,
}

/// What `GET /companies/{id}` answers: the company, and the caller's
/// other companies whose website has the same domain (a warning only).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ViewedCompany {
    pub company: Company,
    #[serde(default)]
    pub same_domain: Vec<CompanyRef>,
    /// The caller's people linked to it, by name (S10b): the reverse view
    /// of a person's links. Also what a delete's confirmation counts.
    #[serde(default)]
    pub people: Vec<crate::company_link::CompanyPerson>,
    /// How many account numbers it holds (S10c): a count for the delete's
    /// confirmation, never a label or a number.
    #[serde(default)]
    pub account_numbers: usize,
}

/// Create a company, or the fields of a replace (PUT). Only the name is
/// required.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CompanyInput {
    pub name: String,
    #[serde(default)]
    pub legal_name: Option<String>,
    #[serde(default)]
    pub alternate_names: Vec<String>,
    #[serde(default)]
    pub website: Option<String>,
    #[serde(default)]
    pub industry: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub emails: Vec<ContactPoint>,
    #[serde(default)]
    pub phones: Vec<ContactPoint>,
    #[serde(default)]
    pub addresses: Vec<ContactPoint>,
    #[serde(default)]
    pub time_zone: Option<String>,
    #[serde(default)]
    pub key_links: Vec<KeyLink>,
    #[serde(default)]
    pub body: Option<String>,
}

/// The body of `PUT /companies/{id}`: every field, and the version the
/// sender read. The version is **required**: a save from a page that is
/// out of date is a 412 and writes nothing. (People learned this late and
/// must still accept a save without one, from tabs older than the rule.)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CompanyUpdate {
    #[serde(flatten)]
    pub company: CompanyInput,
    pub expected_updated_at: DateTime<Utc>,
}

/// The body of `POST /companies/same-domain`: a website as typed, and the
/// company being edited (left out of the answer). In the body, not the
/// query string: a query string reaches logs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SameDomainQuery {
    pub website: String,
    #[serde(default)]
    pub exclude: Option<CompanyId>,
}

/// A saved company as the editor's starting values.
impl From<&Company> for CompanyInput {
    fn from(c: &Company) -> Self {
        CompanyInput {
            name: c.name.clone(),
            legal_name: c.legal_name.clone(),
            alternate_names: c.alternate_names.clone(),
            website: c.website.clone(),
            industry: c.industry.clone(),
            description: c.description.clone(),
            emails: c.emails.clone(),
            phones: c.phones.clone(),
            addresses: c.addresses.clone(),
            time_zone: c.time_zone.clone(),
            key_links: c.key_links.clone(),
            body: c.body.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompanyError {
    /// The name is blank.
    NameRequired,
    /// `field` is longer than `max` characters.
    TooLong { field: &'static str, max: usize },
    /// More entries in `field` than `max`.
    TooMany { field: &'static str, max: usize },
    /// A one-line field contains a line break or control character.
    ControlChar { field: &'static str },
    /// The website is not an `http(s)` address with a host.
    InvalidWebsite,
    /// A key link's address is missing or is not an `http(s)` address.
    InvalidKeyLink,
    /// The time zone holds characters a zone's name does not.
    InvalidTimeZone,
    /// A contact list broke one of a person's contact-list rules.
    Contact(PersonError),
}

impl std::fmt::Display for CompanyError {
    // SECURITY: no message quotes a value. These reach a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CompanyError::NameRequired => write!(f, "a name is required"),
            CompanyError::TooLong { field, max } => {
                write!(f, "{field} must be at most {max} characters")
            }
            CompanyError::TooMany { field, max } => {
                write!(f, "at most {max} {field} per company")
            }
            CompanyError::ControlChar { field } => write!(f, "{field} must be a single line"),
            CompanyError::InvalidWebsite => write!(
                f,
                "the website must be a web address starting with http:// or https://"
            ),
            CompanyError::InvalidKeyLink => write!(
                f,
                "a key link needs a web address starting with http:// or https://"
            ),
            CompanyError::InvalidTimeZone => {
                write!(
                    f,
                    "that doesn't look like a time zone (Europe/Berlin, UTC+2)"
                )
            }
            CompanyError::Contact(PersonError::TooMany { field }) => {
                write!(f, "at most {MAX_CONTACT_POINTS} {field} per company")
            }
            CompanyError::Contact(e) => e.fmt(f),
        }
    }
}

impl From<PersonError> for CompanyError {
    fn from(e: PersonError) -> Self {
        CompanyError::Contact(e)
    }
}

fn too_long(field: &'static str, value: &str, max: usize) -> Result<(), CompanyError> {
    if value.chars().count() > max {
        return Err(CompanyError::TooLong { field, max });
    }
    Ok(())
}

/// A one-line field: no line breaks or other control characters.
fn check_line(field: &'static str, value: &str, max: usize) -> Result<(), CompanyError> {
    if value.chars().any(char::is_control) {
        return Err(CompanyError::ControlChar { field });
    }
    too_long(field, value, max)
}

fn trimmed(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn optional_line(
    field: &'static str,
    value: Option<String>,
    max: usize,
) -> Result<Option<String>, CompanyError> {
    match trimmed(value) {
        Some(v) => check_line(field, &v, max).map(|()| Some(v)),
        None => Ok(None),
    }
}

/// A web address the app may put in an `href`, with a host to take a
/// domain from, no white space, and no character that takes no space on
/// screen or turns the text round (the page shows the address as the
/// link's words, and `…/\u{202e}gpj.exe` reads as something else).
fn valid_web_address(url: &str) -> bool {
    is_web_url(url)
        && !url.chars().any(|c| c.is_whitespace() || takes_no_space(c))
        && domain_key(url).is_some()
}

/// A zone's name as people write one: `Europe/Berlin`, `UTC+2`, `CET`,
/// `GMT-05:30`. An open label, not checked against a list: the app only
/// shows it.
fn valid_time_zone(v: &str) -> bool {
    v.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/_+-:".contains(c))
}

/// Validate and tidy a company's fields: trim everything, blank optional
/// fields become `None`, and list rows left untouched are dropped.
///
/// SECURITY: a website and every key link must be `http(s)` from the
/// first character ([`is_web_url`]). The page puts them in an `href`, and
/// `javascript:…` there runs on a click.
pub fn normalize(input: CompanyInput) -> Result<CompanyInput, CompanyError> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err(CompanyError::NameRequired);
    }
    check_line("name", &name, MAX_NAME)?;

    let mut alternate_names = Vec::new();
    for alt in input.alternate_names {
        let alt = alt.trim().to_string();
        if alt.is_empty() {
            continue; // an untouched "add" row
        }
        check_line("alternate names", &alt, MAX_NAME)?;
        if !alternate_names.contains(&alt) {
            alternate_names.push(alt);
        }
    }
    if alternate_names.len() > MAX_ALTERNATE_NAMES {
        return Err(CompanyError::TooMany {
            field: "alternate names",
            max: MAX_ALTERNATE_NAMES,
        });
    }

    let website = match trimmed(input.website) {
        Some(w) => {
            check_line("website", &w, MAX_WEBSITE)?;
            if !valid_web_address(&w) {
                return Err(CompanyError::InvalidWebsite);
            }
            Some(w)
        }
        None => None,
    };

    let time_zone = optional_line("time zone", input.time_zone, MAX_TIME_ZONE)?;
    if time_zone.as_deref().is_some_and(|z| !valid_time_zone(z)) {
        return Err(CompanyError::InvalidTimeZone);
    }

    let mut key_links = Vec::new();
    for link in input.key_links {
        let label = link.label.trim().to_string();
        let url = link.url.trim().to_string();
        if label.is_empty() && url.is_empty() {
            continue; // an untouched "add" row
        }
        check_line("key links", &label, MAX_KEY_LINK_LABEL)?;
        check_line("key links", &url, MAX_WEBSITE)?;
        if !valid_web_address(&url) {
            return Err(CompanyError::InvalidKeyLink);
        }
        key_links.push(KeyLink { label, url });
    }
    if key_links.len() > MAX_KEY_LINKS {
        return Err(CompanyError::TooMany {
            field: "key links",
            max: MAX_KEY_LINKS,
        });
    }

    let body = match trimmed(input.body) {
        Some(b) => {
            storable("the text", &b)?;
            too_long("the text", &b, MAX_BODY)?;
            Some(b)
        }
        None => None,
    };

    Ok(CompanyInput {
        name,
        legal_name: optional_line("legal name", input.legal_name, MAX_LEGAL_NAME)?,
        alternate_names,
        website,
        industry: optional_line("industry", input.industry, MAX_INDUSTRY)?,
        description: optional_line("description", input.description, MAX_DESCRIPTION)?,
        // A Person's list rules (labels, one preferred, an address's
        // shape), and none of the identity rule: a company's mailboxes
        // are generic, and two records may list one (§7.1, §8.1).
        emails: contact_points("emails", input.emails, MAX_EMAIL, valid_email)?,
        phones: contact_points("phones", input.phones, MAX_PHONE, valid_phone)?,
        addresses: contact_points("addresses", input.addresses, MAX_ADDRESS, |_| true)?,
        time_zone,
        key_links,
        body,
    })
}

/// What makes two websites **the same domain** for the duplicate warning
/// (§8.1; owner decision 2026-11-28: the website only, never an email
/// address): the address's host, without a leading `www.`, a port, or a
/// trailing dot, ASCII letters compared without case.
///
/// Nothing more: no public-suffix list (`shop.example.com` and
/// `example.com` differ), and letters outside ASCII are compared as
/// typed. It only ever warns, so a miss costs a missed hint.
///
/// `None` when there is no host to speak of. The only reader: the API
/// stores the key beside the website, so "same domain" is one comparison
/// and there is no second parser in SQL to keep in step.
#[must_use]
pub fn domain_key(website: &str) -> Option<String> {
    let lower = website.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .unwrap_or(&lower);
    // A browser reads `\` as `/` in a web address.
    let authority = rest.split(['/', '\\', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    let host = if host_port.starts_with('[') {
        // An IPv6 literal: its colons are not a port's.
        let end = host_port.find(']')?;
        &host_port[..=end]
    } else {
        match host_port.rsplit_once(':') {
            Some((host, port)) if port.chars().all(|c| c.is_ascii_digit()) => host,
            _ => host_port,
        }
    };
    let host = host.trim_end_matches('.');
    let host = host.strip_prefix("www.").unwrap_or(host);
    let sound = !host.is_empty()
        && host.chars().count() <= MAX_DOMAIN
        && !host
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == ':' && !host.starts_with('['));
    sound.then(|| host.to_string())
}

impl CompanySummary {
    /// Whether the list's filter box shows this company for `typed`: every
    /// word typed is found, without regard to case, in one of its names,
    /// its industry, its website or its description. Nothing typed shows
    /// everything.
    ///
    /// The page filters the list it already holds, so that no typed text
    /// travels in a query string (a query string reaches logs).
    #[must_use]
    pub fn matches(&self, typed: &str) -> bool {
        let hay = [
            Some(self.name.as_str()),
            self.legal_name.as_deref(),
            self.industry.as_deref(),
            self.website.as_deref(),
            self.description.as_deref(),
        ]
        .into_iter()
        .flatten()
        .chain(self.alternate_names.iter().map(String::as_str))
        .map(str::to_lowercase)
        .collect::<Vec<_>>();
        typed
            .split_whitespace()
            .map(str::to_lowercase)
            .all(|word| hay.iter().any(|field| field.contains(&word)))
    }

    /// The website's host, for the line under the name: shorter than the
    /// address, and never a path that may hold something private.
    #[must_use]
    pub fn host(&self) -> Option<String> {
        self.website.as_deref().and_then(domain_key)
    }
}

impl Company {
    /// The company as a restore lands it: a website or a key link that is
    /// not a web address is left out.
    ///
    /// SECURITY: an archive is a file someone can edit, and the page puts
    /// these in an `href`. The API refuses such a value on a save
    /// ([`normalize`]); a restore must not be the way round that.
    #[must_use]
    pub fn restorable(mut self) -> Self {
        self.website = self.website.filter(|w| valid_web_address(w));
        self.key_links.retain(|l| valid_web_address(&l.url));
        self
    }

    /// The list's card for this company.
    #[must_use]
    pub fn summary(&self) -> CompanySummary {
        CompanySummary {
            id: self.id,
            name: self.name.clone(),
            legal_name: self.legal_name.clone(),
            alternate_names: self.alternate_names.clone(),
            industry: self.industry.clone(),
            website: self.website.clone(),
            description: self.description.clone(),
            updated_at: self.updated_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> CompanyInput {
        CompanyInput {
            name: name.to_string(),
            ..CompanyInput::default()
        }
    }

    fn point(label: &str, value: &str) -> ContactPoint {
        ContactPoint {
            label: label.to_string(),
            value: value.to_string(),
            preferred: false,
        }
    }

    fn link(label: &str, url: &str) -> KeyLink {
        KeyLink {
            label: label.to_string(),
            url: url.to_string(),
        }
    }

    #[test]
    fn only_the_name_is_required() {
        let out = normalize(named("  Acme  ")).expect("a name is enough");
        assert_eq!(out, named("Acme"));
        assert_eq!(normalize(named("   ")), Err(CompanyError::NameRequired));
    }

    #[test]
    fn everything_is_trimmed_and_blanks_become_nothing() {
        let out = normalize(CompanyInput {
            name: "Acme".into(),
            legal_name: Some("  Acme Corp.  ".into()),
            alternate_names: vec![" ACME ".into(), "".into(), "ACME".into(), "Acme Co".into()],
            website: Some("  https://acme.example  ".into()),
            industry: Some("   ".into()),
            description: Some(" Makes anvils. ".into()),
            emails: vec![point(" support ", " help@acme.example "), point("", "")],
            phones: vec![point("front desk", "+1 555 0100")],
            addresses: vec![point("hq", "1 Main St\nSpringfield")],
            time_zone: Some(" Europe/Berlin ".into()),
            key_links: vec![
                link(" Payroll ", " https://pay.acme.example/me "),
                link("", ""),
            ],
            body: Some("\n# Sites\n\nTwo.\n".into()),
        })
        .expect("valid");
        assert_eq!(out.legal_name.as_deref(), Some("Acme Corp."));
        assert_eq!(out.alternate_names, vec!["ACME", "Acme Co"]);
        assert_eq!(out.website.as_deref(), Some("https://acme.example"));
        assert_eq!(out.industry, None);
        assert_eq!(out.description.as_deref(), Some("Makes anvils."));
        assert_eq!(out.emails, vec![point("support", "help@acme.example")]);
        assert_eq!(out.time_zone.as_deref(), Some("Europe/Berlin"));
        assert_eq!(
            out.key_links,
            vec![link("Payroll", "https://pay.acme.example/me")]
        );
        assert_eq!(out.body.as_deref(), Some("# Sites\n\nTwo."));
    }

    /// SECURITY: the page puts a website and a key link in an `href`.
    #[test]
    fn a_website_or_key_link_that_is_not_a_web_address_is_refused() {
        for bad in [
            "javascript:alert(1)",
            " javascript:alert(1)",
            "JaVaScript:alert(1)",
            "data:text/html,<script>1</script>",
            "acme.example",
            "ftp://acme.example",
            "https://",
            "https:///path",
            "https://acme .example",
            "https://acme.example/a b",
            "//acme.example",
            "https://:80",
            "https://@",
            "https://?x",
            "https://...",
            "https://acme.example\u{200b}",
            "https://acme.example/\u{202e}gpj.exe",
            "https://acme.example/\u{2066}x",
            "https://acme.example/\u{a0}x",
            "https://acme.example/a\tb",
        ] {
            let mut c = named("Acme");
            c.website = Some(bad.to_string());
            assert!(normalize(c).is_err(), "website {bad:?}");
            let mut c = named("Acme");
            c.key_links = vec![link("Portal", bad)];
            assert!(normalize(c).is_err(), "key link {bad:?}");
        }
        let mut c = named("Acme");
        c.website = Some("javascript:alert(1)".into());
        assert_eq!(normalize(c), Err(CompanyError::InvalidWebsite));
        let mut c = named("Acme");
        c.key_links = vec![link("Portal", "javascript:alert(1)")];
        assert_eq!(normalize(c), Err(CompanyError::InvalidKeyLink));
        // A label alone is not a link.
        let mut c = named("Acme");
        c.key_links = vec![link("Portal", "")];
        assert_eq!(normalize(c), Err(CompanyError::InvalidKeyLink));
    }

    #[test]
    fn the_limits_are_counted_in_characters_and_named() {
        let long = |n: usize| "é".repeat(n);
        assert!(normalize(named(&long(MAX_NAME))).is_ok());
        assert_eq!(
            normalize(named(&long(MAX_NAME + 1))),
            Err(CompanyError::TooLong {
                field: "name",
                max: MAX_NAME
            })
        );
        let mut c = named("Acme");
        c.description = Some(long(MAX_DESCRIPTION + 1));
        assert!(matches!(
            normalize(c),
            Err(CompanyError::TooLong {
                field: "description",
                ..
            })
        ));
        let mut c = named("Acme");
        c.body = Some(long(MAX_BODY + 1));
        assert!(matches!(normalize(c), Err(CompanyError::TooLong { .. })));
        let mut c = named("Acme");
        c.alternate_names = (0..=MAX_ALTERNATE_NAMES).map(|i| format!("A{i}")).collect();
        assert!(matches!(normalize(c), Err(CompanyError::TooMany { .. })));
        let mut c = named("Acme");
        c.key_links = (0..=MAX_KEY_LINKS)
            .map(|i| link("", &format!("https://acme.example/{i}")))
            .collect();
        assert!(matches!(normalize(c), Err(CompanyError::TooMany { .. })));
        let mut c = named("Acme");
        c.emails = (0..=MAX_CONTACT_POINTS)
            .map(|i| point("", &format!("box{i}@acme.example")))
            .collect();
        let err = normalize(c).expect_err("too many");
        assert_eq!(err.to_string(), "at most 10 emails per company");
    }

    #[test]
    fn one_line_fields_take_no_line_break() {
        assert_eq!(
            normalize(named("Ac\nme")),
            Err(CompanyError::ControlChar { field: "name" })
        );
        let mut c = named("Acme");
        c.industry = Some("a\tb".into());
        assert!(matches!(
            normalize(c),
            Err(CompanyError::ControlChar { .. })
        ));
        // The body is Markdown: it spans lines.
        let mut c = named("Acme");
        c.body = Some("one\ntwo".into());
        assert!(normalize(c).is_ok());
    }

    #[test]
    fn a_companys_mailboxes_follow_the_shape_rules_of_a_persons() {
        let mut c = named("Acme");
        c.emails = vec![point("", "mailto:help@acme.example")];
        assert_eq!(
            normalize(c),
            Err(CompanyError::Contact(PersonError::InvalidEmail))
        );
        let mut c = named("Acme");
        c.phones = vec![point("", "call us")];
        assert_eq!(
            normalize(c),
            Err(CompanyError::Contact(PersonError::InvalidPhone))
        );
    }

    /// Postgres stores no NUL: without the check a save answered 500.
    #[test]
    fn a_nul_is_refused_wherever_text_spans_lines() {
        let mut c = named("Acme");
        c.body = Some("a\0b".into());
        assert_eq!(
            normalize(c),
            Err(CompanyError::Contact(PersonError::Unstorable {
                field: "the text"
            }))
        );
        let mut c = named("Acme");
        c.addresses = vec![point("hq", "1 Main\0St")];
        assert!(matches!(
            normalize(c),
            Err(CompanyError::Contact(PersonError::Unstorable { .. }))
        ));
        // One-line fields refuse it as any control character.
        assert!(normalize(named("Ac\0me")).is_err());
    }

    /// `domain_key` reads whatever was typed: it must answer, never
    /// panic, and never answer a host with white space or a slash in it.
    #[test]
    fn the_domain_reader_answers_for_any_text() {
        let pieces = [
            "https://",
            "http://",
            "www.",
            "é",
            "ü",
            "[",
            "]",
            ":",
            "@",
            "/",
            "\\",
            "?",
            "#",
            ".",
            "a",
            "80",
            " ",
            "\u{200b}",
            "\u{1f600}",
            "\0",
            "%2F",
        ];
        // A fixed sequence, so a failure can be run again.
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize
        };
        for _ in 0..20_000 {
            let text: String = (0..next() % 9)
                .map(|_| pieces[next() % pieces.len()])
                .collect();
            if let Some(key) = domain_key(&text) {
                assert!(
                    !key.is_empty()
                        && !key
                            .chars()
                            .any(|c| c.is_whitespace() || c.is_control() || "/\\?#@".contains(c)),
                    "{text:?} gave {key:?}"
                );
            }
        }
    }

    #[test]
    fn a_time_zone_is_an_open_label_of_zone_like_characters() {
        for ok in [
            "Europe/Berlin",
            "UTC+2",
            "CET",
            "GMT-05:30",
            "America/New_York",
        ] {
            let mut c = named("Acme");
            c.time_zone = Some(ok.into());
            assert!(normalize(c).is_ok(), "{ok}");
        }
        for bad in ["Berlin time", "<b>", "UTC;"] {
            let mut c = named("Acme");
            c.time_zone = Some(bad.into());
            assert_eq!(normalize(c), Err(CompanyError::InvalidTimeZone), "{bad}");
        }
    }

    #[test]
    fn the_domain_is_the_websites_host_without_www_port_or_case() {
        for (website, key) in [
            ("https://acme.example", Some("acme.example")),
            ("http://acme.example", Some("acme.example")),
            ("https://www.acme.example/", Some("acme.example")),
            (
                "https://WWW.Acme.Example/About?x=1#top",
                Some("acme.example"),
            ),
            ("https://acme.example:8443/path", Some("acme.example")),
            ("https://acme.example.", Some("acme.example")),
            ("https://user:secret@acme.example/", Some("acme.example")),
            ("https://acme.example\\@other.example", Some("acme.example")),
            ("  https://acme.example  ", Some("acme.example")),
            // No public-suffix list: a subdomain is its own domain.
            ("https://shop.acme.example", Some("shop.acme.example")),
            ("https://www2.acme.example", Some("www2.acme.example")),
            // Typed without a scheme (the form adds one before it sends).
            ("acme.example/about", Some("acme.example")),
            // Letters outside ASCII are compared as typed.
            ("https://BÜCHER.example", Some("bÜcher.example")),
            ("https://[2001:db8::1]:8080/", Some("[2001:db8::1]")),
            ("https://", None),
            ("https:///path", None),
            // A host of its own, odd as it is: only a leading `www.` goes.
            ("https://www.", Some("www")),
            ("https://[2001:db8::1", None),
            ("", None),
            ("   ", None),
        ] {
            assert_eq!(domain_key(website).as_deref(), key, "{website:?}");
        }
        let long = format!("https://{}.example", "a".repeat(MAX_DOMAIN));
        assert_eq!(domain_key(&long), None);
    }

    #[test]
    fn a_restore_leaves_out_an_address_the_page_must_not_link() {
        let c = Company {
            id: CompanyId(uuid::Uuid::from_u128(1)),
            owner_id: "a".into(),
            name: "Acme".into(),
            legal_name: None,
            alternate_names: vec![],
            website: Some("javascript:alert(1)".into()),
            industry: None,
            description: None,
            emails: vec![],
            phones: vec![],
            addresses: vec![],
            time_zone: None,
            key_links: vec![
                link("Payroll", "https://pay.acme.example"),
                link("Bad", "javascript:alert(1)"),
            ],
            body: None,
            created_at: DateTime::<Utc>::UNIX_EPOCH,
            updated_at: DateTime::<Utc>::UNIX_EPOCH,
        };
        let out = c.restorable();
        assert_eq!(out.website, None);
        assert_eq!(
            out.key_links,
            vec![link("Payroll", "https://pay.acme.example")]
        );
    }

    #[test]
    fn an_update_needs_the_version_it_was_made_from() {
        let without = serde_json::json!({ "name": "Acme" });
        assert!(serde_json::from_value::<CompanyUpdate>(without).is_err());
        let with = serde_json::json!({
            "name": "Acme",
            "expected_updated_at": "2026-11-28T10:00:00Z",
        });
        let update: CompanyUpdate = serde_json::from_value(with).expect("reads");
        assert_eq!(update.company, named("Acme"));
    }

    /// The list's card carries no contact detail, key link or body.
    #[test]
    fn a_summary_holds_only_what_a_card_shows() {
        let json = serde_json::to_value(CompanySummary {
            id: CompanyId(uuid::Uuid::from_u128(1)),
            name: "Acme".into(),
            legal_name: None,
            alternate_names: Vec::new(),
            industry: None,
            website: None,
            description: None,
            updated_at: DateTime::<Utc>::UNIX_EPOCH,
        })
        .expect("json");
        let mut keys: Vec<_> = json.as_object().expect("object").keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "alternate_names",
                "description",
                "id",
                "industry",
                "legal_name",
                "name",
                "updated_at",
                "website"
            ]
        );
    }

    fn card(name: &str) -> CompanySummary {
        CompanySummary {
            id: CompanyId(uuid::Uuid::from_u128(1)),
            name: name.into(),
            legal_name: None,
            alternate_names: Vec::new(),
            industry: None,
            website: None,
            description: None,
            updated_at: DateTime::<Utc>::UNIX_EPOCH,
        }
    }

    /// The filter box: every word typed, in any of the card's fields.
    #[test]
    fn the_list_filter_finds_a_company_by_any_of_its_names_and_lines() {
        let acme = CompanySummary {
            legal_name: Some("Acme Holdings GmbH".into()),
            alternate_names: vec!["Roadrunner Supplies".into()],
            industry: Some("Logistics".into()),
            website: Some("https://www.acme.example/about".into()),
            description: Some("Ships anvils.".into()),
            ..card("Acme")
        };
        for typed in [
            "",
            "   ",
            "acme",
            "ACME",
            "holdings",
            "roadrunner",
            "logist",
            "acme.example",
            "anvils",
            // Words may sit in different fields.
            "acme logistics",
            "gmbh  anvils",
        ] {
            assert!(acme.matches(typed), "{typed:?} should show it");
        }
        for typed in ["zenith", "acme zenith", "acmee"] {
            assert!(!acme.matches(typed), "{typed:?} should hide it");
        }
        // Case folding is not ASCII only.
        assert!(card("\u{c9}clair").matches("\u{e9}clair"));
    }

    /// The line under a name shows the host, never the address's path.
    #[test]
    fn a_card_shows_the_host_of_a_website() {
        let c = CompanySummary {
            website: Some("https://www.acme.example/private/path?x=1".into()),
            ..card("Acme")
        };
        assert_eq!(c.host().as_deref(), Some("acme.example"));
        assert_eq!(card("Acme").host(), None);
    }
}
