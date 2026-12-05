//! A company's account numbers (S10c, #376; ONTOLOGY §8.1, §14): "my
//! customer number at this vendor", "my employee id here". A label in
//! plain text and a number that is **encrypted at rest**.
//!
//! - Owner only, no admin bypass, like the company it hangs on.
//! - **The number is never part of a list.** [`CompanyAccount`] has no
//!   field for it: a number is answered only when it is asked for by
//!   name ([`RevealedNumber`]), in the body of a POST's answer, so it is
//!   in no URL and in no answer a browser caches.
//! - Without a data key on the installation the feature is off
//!   ([`CompanyAccounts::available`]): nothing is stored in the clear
//!   instead (owner decision, 2026-11-29).
//! - A backup holds the ciphertext ([`AccountRecord`]): an archive can be
//!   downloaded by an admin, who can't read it, and it restores only
//!   where the same key is.
//! - A message names a field and a limit, never a value.

use crate::when::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use utoipa::ToSchema;

use crate::id::{CompanyAccountId, CompanyId};

/// At most this many account numbers on one company.
pub const MAX_ACCOUNTS_PER_COMPANY: usize = 20;
/// A label's longest, in characters.
pub const MAX_LABEL: usize = 100;
/// A number's longest, in characters. Letters and punctuation are fine:
/// "number" is the word people use, not a format.
pub const MAX_NUMBER: usize = 200;
/// The longest ciphertext a number of [`MAX_NUMBER`] characters makes:
/// a nonce, four bytes a character at most, a tag. A restore takes back
/// nothing longer.
pub const MAX_SEALED: usize = 12 + 4 * MAX_NUMBER + 16;
/// The shortest ciphertext there is: a nonce, one byte, a tag.
pub const MIN_SEALED: usize = 12 + 1 + 16;

/// What a write or a reveal is told on an installation with no data key.
pub const UNAVAILABLE: &str =
    "account numbers are switched off on this installation: it has no data key";
/// What a reveal is told when the stored bytes are another key's.
pub const UNREADABLE: &str = "this number can't be read with this installation's data key";
/// What a write is told when the company is full.
pub const TOO_MANY: &str = "a company holds at most 20 account numbers";

/// An account number as a list shows it: never the number itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CompanyAccount {
    pub id: CompanyAccountId,
    pub label: String,
    /// Whether this installation's key is the one the number was stored
    /// under. `false` after a restore from somewhere with another key:
    /// the row is there, and its number can't be shown.
    pub readable: bool,
    pub updated_at: Timestamp,
}

/// `GET /companies/{id}/accounts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CompanyAccounts {
    /// Whether the installation has a data key. Without one nothing can
    /// be added, changed or shown; a row can still be removed.
    pub available: bool,
    pub accounts: Vec<CompanyAccount>,
}

/// `POST /companies/{id}/accounts`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AccountInput {
    pub label: String,
    pub number: String,
}

/// `PUT /companies/{id}/accounts/{account_id}`: the label, and the number
/// when it is to change. An absent number keeps the stored one, so a
/// label can be put right without the number being shown first.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AccountUpdate {
    pub label: String,
    #[serde(default)]
    pub number: Option<String>,
}

/// The answer of `POST …/accounts/{account_id}/reveal`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RevealedNumber {
    pub number: String,
}

// A number must not reach a log through `{:?}`.
macro_rules! debug_without_the_number {
    ($t:ident) => {
        impl std::fmt::Debug for $t {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($t)).finish_non_exhaustive()
            }
        }
    };
}
debug_without_the_number!(AccountInput);
debug_without_the_number!(AccountUpdate);
debug_without_the_number!(RevealedNumber);

/// An account number as a backup holds it: the stored bytes as they are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AccountRecord {
    pub id: CompanyAccountId,
    pub company_id: CompanyId,
    pub owner_id: String,
    pub label: String,
    /// The ciphertext, in hex. Never the number.
    pub number: String,
    /// The fingerprint of the key it was stored under.
    pub key_fingerprint: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Why an account number is not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountError {
    LabelRequired,
    LabelTooLong,
    LabelNotOneLine,
    NumberRequired,
    NumberTooLong,
    NumberNotOneLine,
}

impl std::fmt::Display for AccountError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LabelRequired => write!(f, "the label is required"),
            Self::LabelTooLong => write!(f, "label must be at most {MAX_LABEL} characters"),
            Self::LabelNotOneLine => write!(f, "label must be one line of plain text"),
            Self::NumberRequired => write!(f, "the number is required"),
            Self::NumberTooLong => {
                write!(f, "number must be at most {MAX_NUMBER} characters")
            }
            Self::NumberNotOneLine => write!(f, "number must be one line of plain text"),
        }
    }
}

impl std::error::Error for AccountError {}

/// One line of plain text, trimmed, of 1 to `max` characters. A control
/// character is refused (a line break, a NUL the database can't store),
/// and so is one that takes no space on screen: a number is read and
/// copied by eye.
fn one_line(text: &str, max: usize) -> Result<String, (bool, bool)> {
    let text = text.trim();
    if text.is_empty() {
        return Err((true, false));
    }
    if text
        .chars()
        .any(|c| c.is_control() || crate::person::takes_no_space(c))
    {
        return Err((false, true));
    }
    if text.chars().count() > max {
        return Err((false, false));
    }
    Ok(text.to_string())
}

/// A label as it is stored.
///
/// # Errors
/// When it is blank, too long or not one line of plain text.
pub fn normalize_label(label: &str) -> Result<String, AccountError> {
    one_line(label, MAX_LABEL).map_err(|e| match e {
        (true, _) => AccountError::LabelRequired,
        (_, true) => AccountError::LabelNotOneLine,
        _ => AccountError::LabelTooLong,
    })
}

/// A number as it is encrypted: trimmed, otherwise as typed.
///
/// # Errors
/// When it is blank, too long or not one line of plain text.
pub fn normalize_number(number: &str) -> Result<String, AccountError> {
    one_line(number, MAX_NUMBER).map_err(|e| match e {
        (true, _) => AccountError::NumberRequired,
        (_, true) => AccountError::NumberNotOneLine,
        _ => AccountError::NumberTooLong,
    })
}

/// The account numbers of an archive that a restore takes back. An
/// archive is a file someone can edit, so each must be:
/// - on a company that is there after the restore, **of the record's own
///   account** (the database would refuse another besides);
/// - named once, with a label the API accepts;
/// - ciphertext of a believable length, in hex;
/// - within the limit for its company (the oldest stay).
///
/// Whether this installation can read one is not asked: a number stored
/// under another key comes back and is shown as unreadable, so setting
/// the right key later brings it back.
#[must_use]
pub fn restorable(
    records: &[AccountRecord],
    companies: &HashMap<CompanyId, String>,
) -> Vec<AccountRecord> {
    let mut seen = HashSet::new();
    let mut held: HashMap<CompanyId, usize> = HashMap::new();
    let mut sorted: Vec<&AccountRecord> = records.iter().collect();
    sorted.sort_by_key(|r| (r.created_at, r.id));
    sorted
        .into_iter()
        .filter(|r| companies.get(&r.company_id) == Some(&r.owner_id))
        .filter(|r| normalize_label(&r.label).as_deref() == Ok(r.label.as_str()))
        .filter(|r| sealed_from_hex(&r.number).is_some())
        .filter(|r| seen.insert(r.id))
        .filter(|r| {
            let n = held.entry(r.company_id).or_default();
            *n += 1;
            *n <= MAX_ACCOUNTS_PER_COMPANY
        })
        .cloned()
        .collect()
}

/// The stored bytes of an archive's number, when they are hex of a
/// length a number can have.
#[must_use]
pub fn sealed_from_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) || !(MIN_SEALED * 2..=MAX_SEALED * 2).contains(&hex.len()) {
        return None;
    }
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    hex.as_bytes()
        .chunks(2)
        .map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?))
        .collect()
}

/// The stored bytes as an archive writes them: lower-case hex.
#[must_use]
pub fn sealed_to_hex(sealed: &[u8]) -> String {
    use std::fmt::Write as _;
    sealed.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// How many of an archive's account numbers this installation can't
/// read: stored under a key whose fingerprint is not in `readable` (the
/// installation's key, and during a rotation the previous one too), or
/// with no key here at all (`readable` empty).
#[must_use]
pub fn unreadable_here(records: &[AccountRecord], readable: &[i32]) -> usize {
    records
        .iter()
        .filter(|r| !readable.contains(&r.key_fingerprint))
        .count()
}

/// What deleting a company that holds `n` account numbers takes with
/// it, for the confirmation. `None` when it holds none.
#[must_use]
pub fn delete_loss(n: usize) -> Option<String> {
    match n {
        0 => None,
        1 => Some("its account number".to_string()),
        n => Some(format!("its {n} account numbers")),
    }
}

/// "1 account number" / "3 account numbers".
#[must_use]
pub fn how_many(n: usize) -> String {
    if n == 1 {
        "1 account number".to_string()
    } else {
        format!("{n} account numbers")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use uuid::Uuid;

    fn cid(n: u128) -> CompanyId {
        CompanyId(Uuid::from_u128(n))
    }

    fn at(s: i64) -> Timestamp {
        Timestamp::from_unix_seconds(s).unwrap()
    }

    fn record(id: u128, company: u128, owner: &str) -> AccountRecord {
        AccountRecord {
            id: CompanyAccountId(Uuid::from_u128(id)),
            company_id: cid(company),
            owner_id: owner.to_string(),
            label: "Customer no.".to_string(),
            number: "ab".repeat(MIN_SEALED + 4),
            key_fingerprint: 7,
            created_at: at(id as i64),
            updated_at: at(id as i64),
        }
    }

    #[test]
    fn a_label_and_a_number_are_one_line_of_plain_text_within_their_limits() {
        assert_eq!(normalize_label("  Customer no. ").unwrap(), "Customer no.");
        assert_eq!(normalize_label("   "), Err(AccountError::LabelRequired));
        assert_eq!(
            normalize_label(&"x".repeat(MAX_LABEL + 1)),
            Err(AccountError::LabelTooLong)
        );
        assert!(normalize_label(&"é".repeat(MAX_LABEL)).is_ok());
        assert_eq!(normalize_label("a\nb"), Err(AccountError::LabelNotOneLine));

        assert_eq!(normalize_number(" AB-12/34 x ").unwrap(), "AB-12/34 x");
        assert_eq!(normalize_number(""), Err(AccountError::NumberRequired));
        assert_eq!(
            normalize_number(&"1".repeat(MAX_NUMBER + 1)),
            Err(AccountError::NumberTooLong)
        );
        for bad in ["12\u{0}34", "12\n34", "12\u{200b}34", "12\u{202e}34"] {
            assert_eq!(
                normalize_number(bad),
                Err(AccountError::NumberNotOneLine),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn a_refusal_names_a_field_and_a_limit_and_never_a_value() {
        for e in [
            AccountError::LabelRequired,
            AccountError::LabelTooLong,
            AccountError::LabelNotOneLine,
            AccountError::NumberRequired,
            AccountError::NumberTooLong,
            AccountError::NumberNotOneLine,
        ] {
            let said = e.to_string();
            assert!(said.contains("label") || said.contains("number"), "{said}");
        }
    }

    #[test]
    fn debug_never_shows_a_number() {
        let secret = "4471-0042";
        let input = AccountInput {
            label: "Customer no.".into(),
            number: secret.into(),
        };
        let update = AccountUpdate {
            label: "Customer no.".into(),
            number: Some(secret.into()),
        };
        let shown = RevealedNumber {
            number: secret.into(),
        };
        for said in [
            format!("{input:?}"),
            format!("{update:?}"),
            format!("{shown:?}"),
        ] {
            assert!(!said.contains(secret), "{said}");
            assert!(!said.contains("Customer"), "{said}");
        }
    }

    #[test]
    fn the_longest_number_fits_the_longest_ciphertext() {
        // Four bytes a character is the most UTF-8 takes.
        let longest = "\u{1F600}".repeat(MAX_NUMBER);
        assert!(normalize_number(&longest).is_ok());
        assert_eq!(12 + longest.len() + 16, MAX_SEALED);
    }

    #[test]
    fn hex_goes_there_and_back_and_refuses_what_is_not_a_ciphertext() {
        let bytes: Vec<u8> = (0..40).collect();
        let hex = sealed_to_hex(&bytes);
        assert_eq!(hex.len(), 80);
        assert_eq!(sealed_from_hex(&hex), Some(bytes));
        // Too short, odd, upper case, not hex, too long.
        assert_eq!(sealed_from_hex(&"ab".repeat(MIN_SEALED - 1)), None);
        assert_eq!(sealed_from_hex(&"a".repeat(MIN_SEALED * 2 + 1)), None);
        assert_eq!(sealed_from_hex(&"AB".repeat(MIN_SEALED)), None);
        assert_eq!(sealed_from_hex(&"zz".repeat(MIN_SEALED)), None);
        assert_eq!(sealed_from_hex(&"ab".repeat(MAX_SEALED + 1)), None);
        assert!(sealed_from_hex(&"ab".repeat(MAX_SEALED)).is_some());
    }

    #[test]
    fn a_restore_takes_back_only_what_fits_a_company_of_the_same_account() {
        let companies: HashMap<CompanyId, String> =
            [(cid(1), "ann".to_string()), (cid(2), "bob".to_string())].into();
        let mut twice = record(11, 1, "ann");
        twice.created_at = at(99);
        let mut bad_label = record(12, 1, "ann");
        bad_label.label = " padded ".into();
        let mut not_hex = record(13, 1, "ann");
        not_hex.number = "plain text 4471".into();
        let records = vec![
            record(10, 1, "ann"),
            record(11, 1, "ann"),
            twice,
            // Ann's record on Bob's company; a company that is not there.
            record(14, 2, "ann"),
            record(15, 3, "ann"),
            bad_label,
            not_hex,
            record(16, 2, "bob"),
        ];
        let back: Vec<u128> = restorable(&records, &companies)
            .iter()
            .map(|r| r.id.0.as_u128())
            .collect();
        assert_eq!(back, vec![10, 11, 16]);
    }

    #[test]
    fn a_restore_keeps_the_oldest_up_to_the_limit() {
        let companies: HashMap<CompanyId, String> = [(cid(1), "ann".to_string())].into();
        let records: Vec<AccountRecord> = (0..MAX_ACCOUNTS_PER_COMPANY as u128 + 3)
            .rev()
            .map(|n| record(100 + n, 1, "ann"))
            .collect();
        let back = restorable(&records, &companies);
        assert_eq!(back.len(), MAX_ACCOUNTS_PER_COMPANY);
        assert_eq!(back[0].id.0.as_u128(), 100);
        assert_eq!(
            back[MAX_ACCOUNTS_PER_COMPANY - 1].id.0.as_u128(),
            100 + MAX_ACCOUNTS_PER_COMPANY as u128 - 1
        );
    }

    #[test]
    fn the_count_of_numbers_another_key_holds() {
        let mut other = record(2, 1, "ann");
        other.key_fingerprint = 8;
        let records = vec![record(1, 1, "ann"), other];
        assert_eq!(unreadable_here(&records, &[7]), 1);
        assert_eq!(unreadable_here(&records, &[9]), 2);
        assert_eq!(unreadable_here(&records, &[]), 2);
        // During a rotation both keys read.
        assert_eq!(unreadable_here(&records, &[8, 7]), 0);
        assert_eq!(how_many(1), "1 account number");
        assert_eq!(how_many(2), "2 account numbers");
        assert_eq!(delete_loss(0), None);
        assert_eq!(delete_loss(1).as_deref(), Some("its account number"));
        assert_eq!(delete_loss(3).as_deref(), Some("its 3 account numbers"));
    }

    #[test]
    fn the_limit_in_words_is_the_limit() {
        assert!(TOO_MANY.contains(&MAX_ACCOUNTS_PER_COMPANY.to_string()));
    }
}
