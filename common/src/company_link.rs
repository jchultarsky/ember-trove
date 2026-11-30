//! Links between People and Companies (S10b, #373; ONTOLOGY §8.1).
//!
//! "People are links, never a field": a person is linked to any number of
//! the same account's companies, each link with the title they have
//! there. The free-text company line on a person stays for a person who
//! is not linked, and is what the suggestions are made from.
//!
//! Owner decisions (2026-11-29):
//! - several companies per person, a title per link;
//! - a link replaces the text line: linking from a line clears it and
//!   moves the position onto the link;
//! - deleting a company puts its name back as text on the people linked
//!   to it;
//! - nothing is ever created from a line without its owner's click.
//!
//! Everything here is pure. Who may link whom is the API's rule: both
//! ends are the caller's own (owner only, no admin bypass; §14), and the
//! database refuses a link whose ends belong to two accounts.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::company::{CompanyRef, CompanySummary};
use crate::id::{CompanyId, PersonId};

/// A person is linked to at most this many companies.
pub const MAX_LINKS_PER_PERSON: usize = 20;
/// The title on a link: as long as a person's position may be.
pub const MAX_TITLE: usize = crate::person::MAX_POSITION;
/// A company line is at most this long (a person's `company`).
pub const MAX_LINE: usize = crate::person::MAX_COMPANY;

/// What a link write is told when the person already has
/// [`MAX_LINKS_PER_PERSON`].
pub const TOO_MANY_LINKS: &str = "this person is linked to as many companies as one person can be";

/// One of a person's companies, as their page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PersonCompany {
    pub company: CompanyRef,
    /// What they are there: "CTO", "Account manager".
    #[serde(default)]
    pub title: Option<String>,
}

/// One of the caller's own people, by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PersonName {
    pub id: PersonId,
    pub display_name: String,
}

/// One of a company's people, as its page shows them (the reverse view).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CompanyPerson {
    pub person: PersonName,
    #[serde(default)]
    pub title: Option<String>,
}

/// One link among all of the caller's, for a list of people that shows
/// where each one is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CompanyLink {
    pub person_id: PersonId,
    pub company: CompanyRef,
    #[serde(default)]
    pub title: Option<String>,
}

/// `PUT /people/{id}/companies/{company_id}`: link them, or change the
/// title of the link they have.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LinkInput {
    #[serde(default)]
    pub title: Option<String>,
}

/// A link as a backup holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LinkRecord {
    pub person_id: PersonId,
    pub company_id: CompanyId,
    pub owner_id: String,
    #[serde(default)]
    pub title: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Why a link is not accepted. The message names a field and a limit,
/// never a value: it reaches a log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkError {
    TitleTooLong,
    TitleNotOneLine,
    LineRequired,
    LineTooLong,
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TitleTooLong => write!(f, "title must be at most {MAX_TITLE} characters"),
            Self::TitleNotOneLine => write!(f, "title must be one line of plain text"),
            Self::LineRequired => write!(f, "the company line is required"),
            Self::LineTooLong => {
                write!(f, "the company line must be at most {MAX_LINE} characters")
            }
        }
    }
}

impl std::error::Error for LinkError {}

/// A title as it is stored: trimmed, `None` when blank, one line.
///
/// # Errors
/// When it is too long or holds a control character (a line break, a NUL:
/// the database stores no NUL, and the save would be a 500).
pub fn normalize_title(title: Option<String>) -> Result<Option<String>, LinkError> {
    let Some(title) = title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
    else {
        return Ok(None);
    };
    if title.chars().any(char::is_control) {
        return Err(LinkError::TitleNotOneLine);
    }
    if title.chars().count() > MAX_TITLE {
        return Err(LinkError::TitleTooLong);
    }
    Ok(Some(title))
}

/// What two spellings of a company's name are compared by: the white
/// space around it off, runs of white space inside it as one space, and
/// ASCII letters without case. Nothing more: no punctuation rule, no
/// "Inc." rule, and a letter outside ASCII is compared as typed. A near
/// miss is not a match; its owner picks the company themself.
///
/// This is the only reader of "the same line". Nothing in SQL compares
/// lines: the API reads an account's lines and decides here.
#[must_use]
pub fn name_key(name: &str) -> String {
    name.split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether `line` is one of the company's names (its name, its legal
/// name or an alternate name), by [`name_key`].
#[must_use]
pub fn names_company(line: &str, company: &CompanySummary) -> bool {
    let key = name_key(line);
    !key.is_empty()
        && std::iter::once(company.name.as_str())
            .chain(company.legal_name.as_deref())
            .chain(company.alternate_names.iter().map(String::as_str))
            .any(|name| name_key(name) == key)
}

/// A person who has a free-text company line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineHolder {
    pub id: PersonId,
    pub display_name: String,
    pub line: String,
}

/// A company line some of the caller's people carry, and the caller's
/// companies it names. A suggestion: nothing is made or linked until its
/// owner says so (`POST /companies/link-line`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LineSuggestion {
    /// The line, in the spelling most of them use.
    pub line: String,
    /// Who carries it, by name.
    pub people: Vec<PersonName>,
    /// The caller's companies with that name. Empty: none yet.
    #[serde(default)]
    pub matches: Vec<CompanyRef>,
}

/// The lines `holders` carry, each once, with who carries it and which
/// of `companies` it names. Most people first, then by the line.
#[must_use]
pub fn suggestions(holders: &[LineHolder], companies: &[CompanySummary]) -> Vec<LineSuggestion> {
    let mut by_key: BTreeMap<String, Vec<&LineHolder>> = BTreeMap::new();
    for h in holders {
        let key = name_key(&h.line);
        if !key.is_empty() {
            by_key.entry(key).or_default().push(h);
        }
    }
    let mut out: Vec<LineSuggestion> = by_key
        .into_values()
        .map(|group| {
            // The spelling most of them use, with runs of white space as
            // one (a company may be named as it). Of two used equally:
            // one with both capitals and small letters before one typed
            // all in either, then the last in order, so the answer does
            // not change between reads.
            let mut spellings: BTreeMap<String, usize> = BTreeMap::new();
            for h in &group {
                let spelt = h.line.split_whitespace().collect::<Vec<_>>().join(" ");
                *spellings.entry(spelt).or_default() += 1;
            }
            let mixed =
                |s: &str| s.chars().any(char::is_uppercase) && s.chars().any(char::is_lowercase);
            let line = spellings
                .iter()
                .max_by(|a, b| {
                    a.1.cmp(b.1)
                        .then_with(|| mixed(a.0).cmp(&mixed(b.0)))
                        .then_with(|| a.0.cmp(b.0))
                })
                .map(|(s, _)| s.clone())
                .unwrap_or_default();
            let mut people: Vec<PersonName> = group
                .iter()
                .map(|h| PersonName {
                    id: h.id,
                    display_name: h.display_name.clone(),
                })
                .collect();
            people.sort_by(|a, b| {
                a.display_name
                    .to_lowercase()
                    .cmp(&b.display_name.to_lowercase())
                    .then_with(|| a.id.0.cmp(&b.id.0))
            });
            let mut matches: Vec<CompanyRef> = companies
                .iter()
                .filter(|c| names_company(&line, c))
                .map(|c| CompanyRef {
                    id: c.id,
                    name: c.name.clone(),
                })
                .collect();
            matches.sort_by(|a, b| {
                a.name
                    .to_lowercase()
                    .cmp(&b.name.to_lowercase())
                    .then_with(|| a.id.0.cmp(&b.id.0))
            });
            LineSuggestion {
                line,
                people,
                matches,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.people
            .len()
            .cmp(&a.people.len())
            .then_with(|| name_key(&a.line).cmp(&name_key(&b.line)))
    });
    out
}

/// `POST /companies/link-line`: link everyone who carries `line` to one
/// company, and take the line off them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LinkLineRequest {
    /// The line, as a suggestion gave it. In the body: a line is a name
    /// someone typed, and a query string reaches logs.
    pub line: String,
    /// The company to link them to. Absent: a new company is made, named
    /// as the line.
    #[serde(default)]
    pub company: Option<CompanyId>,
}

impl LinkLineRequest {
    /// The line as it is compared and, for a new company, used as a name.
    ///
    /// # Errors
    /// When it is blank or longer than a company line can be. Decided
    /// from the request alone.
    pub fn line(&self) -> Result<&str, LinkError> {
        let line = self.line.trim();
        if name_key(line).is_empty() {
            return Err(LinkError::LineRequired);
        }
        if line.chars().count() > MAX_LINE {
            return Err(LinkError::LineTooLong);
        }
        Ok(line)
    }
}

/// What linking a line did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LinkedLine {
    pub company: CompanyRef,
    /// How many people were linked and had the line taken off.
    pub linked: u32,
}

/// Whether a link to `company` stands for the person's own `line`: then
/// the line is taken off (the link is the one record of it), and the
/// position goes onto the link when the link has no title of its own.
/// A line that names something else stays as it is.
#[must_use]
pub fn replaces_line(line: Option<&str>, company: &CompanySummary) -> bool {
    line.is_some_and(|l| names_company(l, company))
}

// ── Words the pages share ───────────────────────────────────────────────────

/// Who carries a line, in a few words: up to three names, then how many
/// more.
#[must_use]
pub fn who(people: &[PersonName]) -> String {
    const SHOWN: usize = 3;
    let names: Vec<&str> = people
        .iter()
        .take(SHOWN)
        .map(|p| p.display_name.as_str())
        .collect();
    match people.len().saturating_sub(SHOWN) {
        0 => names.join(", "),
        more => format!("{} and {more} more", names.join(", ")),
    }
}

/// What deleting a company with `people` linked to it takes with it, for
/// the confirmation: the links. Empty when nobody is linked.
#[must_use]
pub fn delete_losses(people: usize) -> Vec<String> {
    match people {
        0 => Vec::new(),
        1 => vec!["its link to 1 person".to_string()],
        n => vec![format!("its links to {n} people")],
    }
}

/// What the delete does besides (owner decision, 2026-11-29): the name
/// goes back as text. Said apart from the losses: it is not one.
#[must_use]
pub fn delete_note(people: usize) -> Option<String> {
    match people {
        0 => None,
        1 => Some(
            "That person keeps the company\u{2019}s name as their company line, if they have none."
                .to_string(),
        ),
        _ => Some(
            "Those people keep the company\u{2019}s name as their company line, where they have none."
                .to_string(),
        ),
    }
}

// ── Merging two people (S8c) ────────────────────────────────────────────────

/// One of a person's links, as the merge reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkIn {
    pub company_id: CompanyId,
    pub company_name: String,
    pub title: Option<String>,
}

/// A company both people are linked to: what the kept person's link
/// holds after the merge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct JoinedLink {
    pub company_id: CompanyId,
    pub company_name: String,
    #[serde(default)]
    pub title: Option<String>,
    /// The title the one who goes had there, when the kept person has
    /// another: said in the plan, not kept (as a role is).
    #[serde(default)]
    pub title_not_kept: Option<String>,
}

/// What a merge does with the two people's links.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergedLinks {
    /// Links of the one who goes that move to the kept person as they are.
    pub moved: Vec<CompanyId>,
    pub joined: Vec<JoinedLink>,
    /// Together they are linked to more companies than one person can be.
    pub too_many: bool,
}

fn filled(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

/// What merging `gone` into `kept` does with their links: the kept
/// person's stand, a blank title is filled, the other's links move.
#[must_use]
pub fn merge_links(kept: &[LinkIn], gone: &[LinkIn]) -> MergedLinks {
    let mut out = MergedLinks::default();
    for theirs in gone {
        match kept.iter().find(|k| k.company_id == theirs.company_id) {
            None => out.moved.push(theirs.company_id),
            Some(k) => {
                let (mine, other) = (filled(k.title.as_deref()), filled(theirs.title.as_deref()));
                let title_not_kept = match (mine, other) {
                    (Some(m), Some(o)) if m.to_lowercase() != o.to_lowercase() => {
                        Some(o.to_string())
                    }
                    _ => None,
                };
                out.joined.push(JoinedLink {
                    company_id: k.company_id,
                    company_name: k.company_name.clone(),
                    title: mine.or(other).map(str::to_string),
                    title_not_kept,
                });
            }
        }
    }
    out.too_many = kept.len() + out.moved.len() > MAX_LINKS_PER_PERSON;
    out
}

/// What a merge plan's token holds of the links: every link of either,
/// with its title. A link added, removed or retitled since the plan was
/// shown changes it.
#[must_use]
pub fn links_fingerprint(kept: &[LinkIn], gone: &[LinkIn]) -> String {
    let row = |who: &str, l: &LinkIn| format!("c:{who}:{}:{:?}", l.company_id, l.title);
    let mut rows: Vec<String> = kept
        .iter()
        .map(|l| row("k", l))
        .chain(gone.iter().map(|l| row("g", l)))
        .collect();
    rows.sort();
    rows.join("\n")
}

// ── Restore ─────────────────────────────────────────────────────────────────

/// The links of an archive that a restore takes back: both ends are in
/// what is restored, **each owned by the link's own account**, and a
/// pair comes back once. An archive is a file someone can edit: a link
/// that would tie one account's person to another's company is left out
/// here, and the database would refuse it besides. A title that is not
/// one the API accepts comes back as none.
#[must_use]
pub fn restorable(
    links: &[LinkRecord],
    people: &HashMap<PersonId, String>,
    companies: &HashMap<CompanyId, String>,
) -> Vec<LinkRecord> {
    let mut seen = HashSet::new();
    links
        .iter()
        .filter(|l| {
            people.get(&l.person_id) == Some(&l.owner_id)
                && companies.get(&l.company_id) == Some(&l.owner_id)
        })
        .filter(|l| seen.insert((l.person_id, l.company_id)))
        .map(|l| LinkRecord {
            title: normalize_title(l.title.clone()).unwrap_or(None),
            ..l.clone()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use uuid::Uuid;

    fn pid(n: u128) -> PersonId {
        PersonId(Uuid::from_u128(n))
    }

    fn cid(n: u128) -> CompanyId {
        CompanyId(Uuid::from_u128(n))
    }

    fn company(n: u128, name: &str) -> CompanySummary {
        CompanySummary {
            id: cid(n),
            name: name.to_string(),
            legal_name: None,
            alternate_names: Vec::new(),
            industry: None,
            website: None,
            description: None,
            updated_at: Utc.timestamp_opt(0, 0).single().unwrap(),
        }
    }

    fn holder(n: u128, name: &str, line: &str) -> LineHolder {
        LineHolder {
            id: pid(n),
            display_name: name.to_string(),
            line: line.to_string(),
        }
    }

    #[test]
    fn the_same_line_is_the_same_text_without_case_or_extra_space() {
        assert_eq!(name_key("  Analytical   Engines "), "analytical engines");
        assert_eq!(name_key("ANALYTICAL\tENGINES"), "analytical engines");
        assert_eq!(name_key("   "), "");
        // Nothing cleverer: punctuation and legal forms are part of it.
        assert_ne!(name_key("Acme Inc."), name_key("Acme Inc"));
        assert_ne!(name_key("Acme"), name_key("Acme Ltd"));
        // ASCII only: a letter of another script is compared as typed.
        assert_ne!(name_key("ÉCOLE"), name_key("école"));
    }

    #[test]
    fn a_line_names_a_company_by_any_of_its_names() {
        let mut c = company(1, "Analytical Engines");
        c.legal_name = Some("Analytical Engines Ltd".into());
        c.alternate_names = vec!["AE".into()];
        assert!(names_company(" analytical  engines", &c));
        assert!(names_company("ANALYTICAL ENGINES LTD", &c));
        assert!(names_company("ae", &c));
        assert!(!names_company("Analytical", &c));
        assert!(!names_company("", &c));
        // A company with a blank alternate name is not named by a blank.
        c.alternate_names = vec!["  ".into()];
        assert!(!names_company("   ", &c));
    }

    #[test]
    fn suggestions_group_lines_and_name_the_companies_they_match() {
        let holders = [
            holder(1, "Charles", "Analytical Engines"),
            holder(2, "ada", "analytical  engines"),
            holder(3, "Bob", "Analytical Engines"),
            holder(4, "Dora", "Initech"),
            holder(5, "Blank", "   "),
        ];
        let companies = [company(9, "Initech"), company(8, "Other")];
        let got = suggestions(&holders, &companies);
        assert_eq!(got.len(), 2, "a blank line is no suggestion");
        // Most people first, in the spelling most of them use.
        assert_eq!(got[0].line, "Analytical Engines");
        assert_eq!(
            got[0]
                .people
                .iter()
                .map(|p| p.display_name.as_str())
                .collect::<Vec<_>>(),
            ["ada", "Bob", "Charles"],
            "by name, without case"
        );
        assert!(got[0].matches.is_empty());
        assert_eq!(got[1].line, "Initech");
        assert_eq!(
            got[1].matches,
            vec![CompanyRef {
                id: cid(9),
                name: "Initech".into()
            }]
        );
    }

    #[test]
    fn two_spellings_used_equally_give_one_answer_every_time() {
        let a = [holder(1, "A", "acme"), holder(2, "B", "Acme")];
        let b = [holder(2, "B", "Acme"), holder(1, "A", "acme")];
        assert_eq!(suggestions(&a, &[])[0].line, suggestions(&b, &[])[0].line);
        // And not the one typed all in capitals.
        let shouted = [holder(1, "A", "ACME CO"), holder(2, "B", "Acme Co")];
        assert_eq!(suggestions(&shouted, &[])[0].line, "Acme Co");
        // Nor the one typed all small, and never with a run of spaces.
        let small = [holder(1, "A", "acme  co"), holder(2, "B", "Acme Co")];
        assert_eq!(suggestions(&small, &[])[0].line, "Acme Co");
        let spaced = [holder(1, "A", "Acme   Co")];
        assert_eq!(suggestions(&spaced, &[])[0].line, "Acme Co");
    }

    #[test]
    fn a_title_is_one_trimmed_line_or_nothing() {
        assert_eq!(normalize_title(None), Ok(None));
        assert_eq!(normalize_title(Some("  ".into())), Ok(None));
        assert_eq!(
            normalize_title(Some(" CTO ".into())),
            Ok(Some("CTO".into()))
        );
        assert_eq!(
            normalize_title(Some("a\nb".into())),
            Err(LinkError::TitleNotOneLine)
        );
        assert_eq!(
            normalize_title(Some("a\0b".into())),
            Err(LinkError::TitleNotOneLine)
        );
        assert_eq!(
            normalize_title(Some("x".repeat(MAX_TITLE + 1))),
            Err(LinkError::TitleTooLong)
        );
        assert!(normalize_title(Some("x".repeat(MAX_TITLE))).is_ok());
    }

    #[test]
    fn a_refusal_names_no_value() {
        for e in [
            LinkError::TitleTooLong,
            LinkError::TitleNotOneLine,
            LinkError::LineRequired,
            LinkError::LineTooLong,
        ] {
            assert!(!e.to_string().contains("CTO"));
            assert!(!e.to_string().is_empty());
        }
    }

    #[test]
    fn a_line_request_is_checked_from_the_request_alone() {
        let req = |line: &str| LinkLineRequest {
            line: line.to_string(),
            company: None,
        };
        assert_eq!(req("  Acme ").line(), Ok("Acme"));
        assert_eq!(req("   ").line(), Err(LinkError::LineRequired));
        assert_eq!(
            req(&"x".repeat(MAX_LINE + 1)).line(),
            Err(LinkError::LineTooLong)
        );
    }

    #[test]
    fn a_link_replaces_only_the_line_that_names_its_company() {
        let c = company(1, "Initech");
        assert!(replaces_line(Some(" initech "), &c));
        assert!(!replaces_line(Some("Initrode"), &c));
        assert!(!replaces_line(None, &c));
    }

    #[test]
    fn who_carries_a_line_is_said_in_a_few_names() {
        let named = |names: &[&str]| -> Vec<PersonName> {
            names
                .iter()
                .enumerate()
                .map(|(n, name)| PersonName {
                    id: pid(n as u128),
                    display_name: (*name).to_string(),
                })
                .collect()
        };
        assert_eq!(who(&named(&["Ada"])), "Ada");
        assert_eq!(who(&named(&["Ada", "Abe", "Cy"])), "Ada, Abe, Cy");
        assert_eq!(
            who(&named(&["Ada", "Abe", "Cy", "Di", "Ed"])),
            "Ada, Abe, Cy and 2 more"
        );
    }

    #[test]
    fn a_company_delete_says_what_goes_and_what_is_kept() {
        assert!(delete_losses(0).is_empty());
        assert_eq!(delete_note(0), None);
        assert_eq!(delete_losses(1), ["its link to 1 person"]);
        assert_eq!(delete_losses(4), ["its links to 4 people"]);
        assert!(delete_note(1).is_some_and(|n| n.starts_with("That person")));
        assert!(delete_note(4).is_some_and(|n| n.starts_with("Those people")));
    }

    fn link(n: u128, title: Option<&str>) -> LinkIn {
        LinkIn {
            company_id: cid(n),
            company_name: format!("Company {n}"),
            title: title.map(str::to_string),
        }
    }

    #[test]
    fn a_merge_moves_the_others_links_and_joins_the_shared_ones() {
        let kept = [
            link(1, Some("CTO")),
            link(2, None),
            link(3, Some("Advisor")),
        ];
        let gone = [
            link(1, Some("Chief Technology Officer")),
            link(2, Some("Founder")),
            link(3, Some("advisor")),
            link(4, Some("Board")),
        ];
        let merged = merge_links(&kept, &gone);
        assert_eq!(merged.moved, vec![cid(4)]);
        assert!(!merged.too_many);
        let by = |n: u128| {
            merged
                .joined
                .iter()
                .find(|j| j.company_id == cid(n))
                .unwrap()
        };
        // The kept title stands, and the other's is said.
        assert_eq!(by(1).title.as_deref(), Some("CTO"));
        assert_eq!(
            by(1).title_not_kept.as_deref(),
            Some("Chief Technology Officer")
        );
        // A blank is filled, and nothing is "not kept".
        assert_eq!(by(2).title.as_deref(), Some("Founder"));
        assert_eq!(by(2).title_not_kept, None);
        // The same title in another case is the same title.
        assert_eq!(by(3).title_not_kept, None);
    }

    #[test]
    fn a_merge_is_refused_when_together_they_have_too_many_links() {
        let kept: Vec<LinkIn> = (0..MAX_LINKS_PER_PERSON as u128)
            .map(|n| link(n, None))
            .collect();
        // A shared company does not count twice.
        assert!(!merge_links(&kept, &[link(0, None)]).too_many);
        assert!(merge_links(&kept, &[link(999, None)]).too_many);
    }

    #[test]
    fn the_token_changes_with_any_link_or_title() {
        let base = links_fingerprint(&[link(1, Some("CTO"))], &[link(2, None)]);
        assert_eq!(
            base,
            links_fingerprint(&[link(1, Some("CTO"))], &[link(2, None)])
        );
        assert_ne!(base, links_fingerprint(&[link(1, None)], &[link(2, None)]));
        assert_ne!(base, links_fingerprint(&[link(1, Some("CTO"))], &[]));
        // Whose link it is matters: the merge treats them differently.
        assert_ne!(
            links_fingerprint(&[link(1, None)], &[]),
            links_fingerprint(&[], &[link(1, None)])
        );
    }

    fn record(person: u128, company: u128, owner: &str, title: Option<&str>) -> LinkRecord {
        LinkRecord {
            person_id: pid(person),
            company_id: cid(company),
            owner_id: owner.to_string(),
            title: title.map(str::to_string),
            created_at: Utc.timestamp_opt(0, 0).single().unwrap(),
        }
    }

    #[test]
    fn a_restore_takes_back_only_links_whose_ends_are_one_accounts() {
        let people = HashMap::from([(pid(1), "a".to_string()), (pid(2), "b".to_string())]);
        let companies = HashMap::from([(cid(1), "a".to_string()), (cid(2), "b".to_string())]);
        let links = [
            record(1, 1, "a", Some("CTO")),
            // Named twice: once.
            record(1, 1, "a", Some("Other")),
            // One account's person, another's company.
            record(1, 2, "a", None),
            record(1, 2, "b", None),
            // The link says an account neither end is of.
            record(2, 2, "a", None),
            // An end the archive does not hold.
            record(3, 1, "a", None),
            record(1, 3, "a", None),
            // A title no save would accept comes back as none.
            record(2, 2, "b", Some("two\nlines")),
        ];
        let got = restorable(&links, &people, &companies);
        assert_eq!(
            got,
            vec![record(1, 1, "a", Some("CTO")), record(2, 2, "b", None)]
        );
    }
}
