//! What a `people:read` token is told about the owner's People (#412;
//! owner decision of 2026-12-06, relayed on the issue and confirmed in
//! chat: a scope of its own, and only the fields matching needs).
//!
//! SECURITY: People are third parties' details, the most sensitive data in
//! Trove. An assistant needs to match a name or an address to the right
//! record (a mention, an event's people), and for that it needs the name,
//! the company line, the position and the email addresses. Never a phone,
//! a postal address, a birthday, the notes, or when the record changed.
//! [`DirectoryEntry::of`] names each field it takes, so a field added to
//! `Person` later is not told to a token until someone decides it is.
//!
//! The search matches the same fields and nothing else: a search over
//! phones would let a token learn a number one digit at a time.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::id::PersonId;
use crate::person::Person;

/// The most entries one directory read answers; `more` says when there
/// are others.
pub const MAX_ENTRIES: usize = 1000;
/// The longest search text, in characters.
pub const MAX_QUERY: usize = 200;

/// One person, as a `people:read` token sees them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DirectoryEntry {
    pub id: PersonId,
    pub display_name: String,
    pub company: Option<String>,
    pub position: Option<String>,
    /// The addresses alone, without their labels.
    pub emails: Vec<String>,
}

impl DirectoryEntry {
    #[must_use]
    pub fn of(p: &Person) -> DirectoryEntry {
        DirectoryEntry {
            id: p.id,
            display_name: p.display_name.clone(),
            company: p.company.clone(),
            position: p.position.clone(),
            emails: p.emails.iter().map(|e| e.value.clone()).collect(),
        }
    }

    /// Whether `q` (already trimmed and non-empty) is in the name, the
    /// company line, the position or an address, ignoring case.
    #[must_use]
    pub fn matches(&self, q: &str) -> bool {
        let q = q.to_lowercase();
        let has = |s: &str| s.to_lowercase().contains(&q);
        has(&self.display_name)
            || self.company.as_deref().is_some_and(has)
            || self.position.as_deref().is_some_and(has)
            || self.emails.iter().any(|e| has(e))
    }
}

/// `GET /people/directory` and its search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Directory {
    pub people: Vec<DirectoryEntry>,
    /// There are more than [`MAX_ENTRIES`]: search to narrow.
    pub more: bool,
}

/// `POST /people/directory/search`: the text goes in a body, never in a
/// query string (the proxy's error log).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DirectorySearch {
    pub q: String,
}

/// The text to search for, or why it is refused.
pub fn search_text(req: &DirectorySearch) -> Result<&str, &'static str> {
    let q = req.q.trim();
    if q.is_empty() {
        return Err("type something to search for");
    }
    if q.chars().count() > MAX_QUERY {
        return Err("search text too long");
    }
    Ok(q)
}

/// The directory of `people` (the owner's, read with one more than
/// [`MAX_ENTRIES`]), filtered by `q` when given.
#[must_use]
pub fn directory(people: &[Person], q: Option<&str>) -> Directory {
    let mut entries: Vec<DirectoryEntry> = people
        .iter()
        .map(DirectoryEntry::of)
        .filter(|e| q.is_none_or(|q| e.matches(q)))
        .collect();
    let more = entries.len() > MAX_ENTRIES;
    entries.truncate(MAX_ENTRIES);
    Directory {
        people: entries,
        more,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::birthday::Birthday;
    use crate::person::ContactPoint;
    use crate::when::Timestamp;

    fn cp(v: &str) -> ContactPoint {
        ContactPoint {
            label: "work".into(),
            value: v.into(),
            preferred: false,
        }
    }

    fn ada() -> Person {
        Person {
            id: PersonId(uuid::Uuid::new_v4()),
            owner_id: "owner".into(),
            display_name: "Ada Lovelace".into(),
            company: Some("Analytical Engines".into()),
            position: Some("Countess".into()),
            emails: vec![cp("ada@engines.example")],
            phones: vec![cp("+1 555 0100")],
            addresses: vec![cp("12 St James's Square")],
            notes: Some("met at the salon".into()),
            birthday: Some(Birthday {
                month: 12,
                day: 10,
                year: Some(1815),
            }),
            created_at: Timestamp::now(),
            updated_at: Timestamp::now(),
        }
    }

    #[test]
    fn a_token_is_told_the_matching_fields_and_nothing_else() {
        // A fixed id: the check below looks for the secrets in the JSON's
        // text, and a random id held "555" about once in a few hundred runs
        // (CI, 2026-12-08). This one holds none of them.
        let p = Person {
            id: PersonId(uuid::Uuid::from_u128(
                0x0123_4567_89ab_4def_8000_0000_0000_0001,
            )),
            ..ada()
        };
        let json = serde_json::to_value(DirectoryEntry::of(&p)).unwrap();
        let mut keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["company", "display_name", "emails", "id", "position"]
        );
        let text = json.to_string();
        for secret in ["555", "James", "salon", "1815", "owner", "work"] {
            assert!(!text.contains(secret), "{secret} leaked: {text}");
        }
        assert_eq!(json["emails"][0], "ada@engines.example");
    }

    #[test]
    fn the_search_reads_the_same_fields_and_never_a_phone() {
        let e = DirectoryEntry::of(&ada());
        for q in [
            "ada",
            "LOVELACE",
            "analytical",
            "countess",
            "engines.example",
        ] {
            assert!(e.matches(q), "{q}");
        }
        for q in ["555", "0100", "James", "salon"] {
            assert!(!e.matches(q), "{q} must not match");
        }
    }

    #[test]
    fn a_search_needs_text_and_a_bound() {
        let s = |q: &str| DirectorySearch { q: q.into() };
        assert_eq!(search_text(&s("  ada ")), Ok("ada"));
        assert!(search_text(&s("   ")).is_err());
        assert!(search_text(&s(&"x".repeat(MAX_QUERY + 1))).is_err());
    }

    #[test]
    fn the_directory_is_cut_at_its_limit_and_says_so() {
        let people: Vec<Person> = (0..=MAX_ENTRIES).map(|_| ada()).collect();
        let d = directory(&people, None);
        assert_eq!(d.people.len(), MAX_ENTRIES);
        assert!(d.more);
        let d = directory(&people[..3], Some("nobody"));
        assert!(d.people.is_empty() && !d.more);
    }
}
