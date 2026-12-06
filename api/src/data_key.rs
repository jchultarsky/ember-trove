//! The installation's data key (S10c, #376; ONTOLOGY §14): the one key
//! that encrypts fields at rest. Today that is a company's account
//! numbers and nothing else.
//!
//! - **Its own key** (`DATA_KEY`, 64 hex characters), never `COOKIE_KEY`:
//!   rotating the session key must not make stored data unreadable
//!   (owner decision, 2026-11-29).
//! - **Optional.** Without it the app starts as before and the feature
//!   is off. A value that is set and wrong stops startup: a typo must
//!   not switch encryption off quietly.
//! - **AES-256-GCM** from `aws-lc-rs`, the provider the tree already uses
//!   for TLS and tokens. A fresh random nonce for every value; the stored
//!   bytes are `nonce || ciphertext || tag`.
//! - **Bound to its place.** The caller passes what the value belongs to
//!   as associated data (`Place`), so bytes copied to another row or
//!   account do not open.
//! - **Each stored value carries the key's fingerprint**, so a value
//!   written under another key is told apart without trying to open it
//!   (a restore on another installation; a later rotation).
//!
//! - **Rotation** (2026-12-05): `DATA_KEY_PREVIOUS` holds the key being
//!   replaced. While it is set the app reads numbers made with either
//!   key and writes with `DATA_KEY` only (`Keyring`), and
//!   `ember-trove-api data-key rotate` re-encrypts the old key's rows
//!   under the new one (`crate::key_rotation`). Then the variable is
//!   taken out again.
//!
//! What this protects: a value in a backup archive, a database dump, a
//! read through an SQL flaw, the database's log. What it does not:
//! someone who holds the running machine, who has the key too.
//!
//! SECURITY: nothing here logs, formats or returns key material, and the
//! errors carry no detail: a failed open says only that it failed.

use aws_lc_rs::{
    aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use thiserror::Error;
use zeroize::Zeroizing;

/// The environment variable that holds the key.
pub const VAR: &str = "DATA_KEY";

/// The environment variable that holds the key being replaced, during a
/// rotation only.
pub const PREVIOUS_VAR: &str = "DATA_KEY_PREVIOUS";

/// The key's length in bytes, and so half its length in hex.
pub const KEY_LEN: usize = 32;

/// What the fingerprint is an HMAC of. Changing it changes every
/// fingerprint: don't.
const FINGERPRINT_OF: &[u8] = b"ember-trove data key fingerprint v1";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DataKeyError {
    #[error("must be exactly 64 hex characters (32 bytes): `openssl rand -hex 32`")]
    Shape,
    #[error("is not a random key (every byte is the same)")]
    Weak,
}

/// A value could not be sealed or opened. No detail, on purpose.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SealError {
    /// The bytes are not this key's, are not for this place, or were
    /// changed.
    #[error("the value can't be read with this installation's data key")]
    Unreadable,
    #[error("the value could not be encrypted")]
    Failed,
}

/// What a sealed value belongs to. It is authenticated with the value
/// and not stored with it: opening needs the same place.
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    /// What kind of value: `"company_account"`.
    pub kind: &'a str,
    pub owner: &'a str,
    /// The ids that name the row, outermost first.
    pub ids: &'a [uuid::Uuid],
}

impl Place<'_> {
    /// Length-prefixed, so no two places share bytes whatever an owner's
    /// subject holds.
    fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.owner.len());
        for part in [self.kind.as_bytes(), self.owner.as_bytes()] {
            out.extend_from_slice(&(part.len() as u64).to_be_bytes());
            out.extend_from_slice(part);
        }
        for id in self.ids {
            out.extend_from_slice(id.as_bytes());
        }
        out
    }
}

/// The key's bytes from its hex form, decoded straight into a buffer
/// that is wiped when it is dropped: no copy of the key is left behind
/// in freed memory once the cipher and the HMAC key hold it (security
/// review of 2026-12-03). `aws-lc-rs` wipes its own copies.
fn key_bytes(hex_key: &str) -> Result<Zeroizing<[u8; KEY_LEN]>, DataKeyError> {
    let hex_key = hex_key.trim();
    if hex_key.len() != KEY_LEN * 2 {
        return Err(DataKeyError::Shape);
    }
    let mut bytes = Zeroizing::new([0u8; KEY_LEN]);
    hex::decode_to_slice(hex_key, bytes.as_mut_slice()).map_err(|_| DataKeyError::Shape)?;
    if bytes.iter().all(|b| *b == bytes[0]) {
        return Err(DataKeyError::Weak);
    }
    Ok(bytes)
}

/// The key, ready to use. `Debug` shows the fingerprint only.
pub struct DataKey {
    key: LessSafeKey,
    fingerprint: i32,
    rng: SystemRandom,
}

impl std::fmt::Debug for DataKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DataKey")
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

impl DataKey {
    /// Read the key from its hex form.
    pub fn from_hex(hex_key: &str) -> Result<Self, DataKeyError> {
        let bytes = key_bytes(hex_key)?;
        let unbound =
            UnboundKey::new(&AES_256_GCM, bytes.as_slice()).map_err(|_| DataKeyError::Shape)?;
        let tag = hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, bytes.as_slice()),
            FINGERPRINT_OF,
        );
        let mut first = [0u8; 4];
        first.copy_from_slice(&tag.as_ref()[..4]);
        Ok(Self {
            key: LessSafeKey::new(unbound),
            fingerprint: i32::from_be_bytes(first),
            rng: SystemRandom::new(),
        })
    }

    /// The key in the variable `name`: `None` when it is unset or blank.
    /// The text read is wiped once it is decoded. (The process's own
    /// environment still holds it: removing a variable is unsound once
    /// the runtime's threads are up.)
    fn from_var(name: &str) -> Result<Option<Self>, DataKeyError> {
        match std::env::var(name).map(Zeroizing::new) {
            Ok(v) if !v.trim().is_empty() => Self::from_hex(&v).map(Some),
            _ => Ok(None),
        }
    }

    /// What tells this key from another, stored beside each value. Not
    /// a secret: it says nothing useful about the key.
    #[must_use]
    pub fn fingerprint(&self) -> i32 {
        self.fingerprint
    }

    /// Encrypt `plain` for `place`: `nonce || ciphertext || tag`.
    pub fn seal(&self, place: Place<'_>, plain: &str) -> Result<Vec<u8>, SealError> {
        let mut nonce = [0u8; NONCE_LEN];
        self.rng.fill(&mut nonce).map_err(|_| SealError::Failed)?;
        let mut sealed = plain.as_bytes().to_vec();
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(place.bytes()),
                &mut sealed,
            )
            .map_err(|_| SealError::Failed)?;
        let mut out = Vec::with_capacity(NONCE_LEN + sealed.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// Decrypt what `seal` made for the same place.
    pub fn open(&self, place: Place<'_>, sealed: &[u8]) -> Result<String, SealError> {
        if sealed.len() < NONCE_LEN {
            return Err(SealError::Unreadable);
        }
        let (nonce, rest) = sealed.split_at(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| SealError::Unreadable)?;
        // Wiped when dropped: after `open_in_place` it holds the number in
        // the clear (security review, 2026-12-05).
        let mut buf = Zeroizing::new(rest.to_vec());
        let plain = self
            .key
            .open_in_place(nonce, Aad::from(place.bytes()), &mut buf)
            .map_err(|_| SealError::Unreadable)?;
        // Checked in place, so no other copy of the clear text is made.
        std::str::from_utf8(plain)
            .map(str::to_owned)
            .map_err(|_| SealError::Unreadable)
    }
}

/// The installation's keys: the one that writes, and during a rotation
/// the one being replaced, which only reads. `Debug` shows fingerprints.
#[derive(Debug)]
pub struct Keyring {
    current: DataKey,
    previous: Option<DataKey>,
}

/// The two variables don't make a keyring. The message names variables
/// and rules, never a value.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum KeyringError {
    #[error("invalid value for {0}: {1}")]
    Invalid(&'static str, DataKeyError),
    #[error("{PREVIOUS_VAR} is set and {VAR} is not: a rotation needs the new key in {VAR}")]
    PreviousAlone,
    #[error("{PREVIOUS_VAR} is the same key as {VAR}")]
    Same,
}

impl Keyring {
    /// The keys, refusing a "previous" that is the current one: a
    /// rotation onto the same key would be a no-op that says it worked.
    pub fn new(current: DataKey, previous: Option<DataKey>) -> Result<Self, KeyringError> {
        if previous
            .as_ref()
            .is_some_and(|p| p.fingerprint() == current.fingerprint())
        {
            return Err(KeyringError::Same);
        }
        Ok(Self { current, previous })
    }

    /// `DATA_KEY` and `DATA_KEY_PREVIOUS`. `None` when neither is set.
    /// A value that is set and wrong stops startup, as for `DATA_KEY`.
    pub fn from_env() -> Result<Option<Self>, KeyringError> {
        let current = DataKey::from_var(VAR).map_err(|e| KeyringError::Invalid(VAR, e))?;
        let previous =
            DataKey::from_var(PREVIOUS_VAR).map_err(|e| KeyringError::Invalid(PREVIOUS_VAR, e))?;
        match (current, previous) {
            (None, None) => Ok(None),
            (None, Some(_)) => Err(KeyringError::PreviousAlone),
            (Some(current), previous) => Self::new(current, previous).map(Some),
        }
    }

    /// The key that writes.
    #[must_use]
    pub fn current(&self) -> &DataKey {
        &self.current
    }

    /// The key being replaced, during a rotation.
    #[must_use]
    pub fn previous(&self) -> Option<&DataKey> {
        self.previous.as_ref()
    }

    /// The key that made a value stored with `fingerprint`, if this
    /// installation holds it.
    #[must_use]
    pub fn for_fingerprint(&self, fingerprint: i32) -> Option<&DataKey> {
        std::iter::once(&self.current)
            .chain(self.previous.as_ref())
            .find(|k| k.fingerprint() == fingerprint)
    }

    /// The fingerprints of the keys that read here: the current one first.
    #[must_use]
    pub fn fingerprints(&self) -> Vec<i32> {
        std::iter::once(&self.current)
            .chain(self.previous.as_ref())
            .map(DataKey::fingerprint)
            .collect()
    }

    /// Whether a value stored with `fingerprint` can be read here.
    #[must_use]
    pub fn reads(&self, fingerprint: i32) -> bool {
        self.for_fingerprint(fingerprint).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    const KEY_A: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    const KEY_B: &str = "ff0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    fn place<'a>(owner: &'a str, ids: &'a [Uuid]) -> Place<'a> {
        Place {
            kind: "company_account",
            owner,
            ids,
        }
    }

    #[test]
    fn a_value_comes_back_only_for_the_place_and_key_it_was_sealed_for() {
        let key = DataKey::from_hex(KEY_A).unwrap();
        let ids = [Uuid::from_u128(1), Uuid::from_u128(2)];
        let sealed = key.seal(place("ann", &ids), "ACC-4471 / é").unwrap();
        assert_eq!(
            key.open(place("ann", &ids), &sealed).unwrap(),
            "ACC-4471 / é"
        );

        // Another account, another row, another kind, another key.
        let other_ids = [Uuid::from_u128(1), Uuid::from_u128(3)];
        assert_eq!(
            key.open(place("bob", &ids), &sealed),
            Err(SealError::Unreadable)
        );
        assert_eq!(
            key.open(place("ann", &other_ids), &sealed),
            Err(SealError::Unreadable)
        );
        let elsewhere = Place {
            kind: "something_else",
            owner: "ann",
            ids: &ids,
        };
        assert_eq!(key.open(elsewhere, &sealed), Err(SealError::Unreadable));
        let other = DataKey::from_hex(KEY_B).unwrap();
        assert_eq!(
            other.open(place("ann", &ids), &sealed),
            Err(SealError::Unreadable)
        );
    }

    #[test]
    fn the_stored_bytes_do_not_hold_the_value_and_differ_each_time() {
        let key = DataKey::from_hex(KEY_A).unwrap();
        let ids = [Uuid::from_u128(1)];
        let plain = "customer-number-0042";
        let one = key.seal(place("ann", &ids), plain).unwrap();
        let two = key.seal(place("ann", &ids), plain).unwrap();
        assert_ne!(one, two, "a fresh nonce for every value");
        assert!(!one.windows(plain.len()).any(|w| w == plain.as_bytes()));
        // nonce + text + tag
        assert_eq!(one.len(), NONCE_LEN + plain.len() + 16);
    }

    #[test]
    fn changed_or_cut_bytes_do_not_open() {
        let key = DataKey::from_hex(KEY_A).unwrap();
        let ids = [Uuid::from_u128(1)];
        let sealed = key.seal(place("ann", &ids), "12345").unwrap();
        for i in 0..sealed.len() {
            let mut changed = sealed.clone();
            changed[i] ^= 1;
            assert_eq!(
                key.open(place("ann", &ids), &changed),
                Err(SealError::Unreadable),
                "byte {i}"
            );
        }
        for cut in [0, 5, NONCE_LEN, sealed.len() - 1] {
            assert_eq!(
                key.open(place("ann", &ids), &sealed[..cut]),
                Err(SealError::Unreadable)
            );
        }
    }

    #[test]
    fn an_owner_whose_name_runs_into_the_kind_is_another_place() {
        // Without the length prefixes, ("ab", "c") and ("a", "bc") would
        // be the same bytes.
        let ids = [Uuid::from_u128(1)];
        let one = Place {
            kind: "ab",
            owner: "c",
            ids: &ids,
        };
        let two = Place {
            kind: "a",
            owner: "bc",
            ids: &ids,
        };
        assert_ne!(one.bytes(), two.bytes());
    }

    #[test]
    fn a_key_is_told_from_another_by_its_fingerprint_which_never_changes() {
        let a = DataKey::from_hex(KEY_A).unwrap();
        let b = DataKey::from_hex(KEY_B).unwrap();
        assert_ne!(a.fingerprint(), b.fingerprint());
        assert_eq!(
            a.fingerprint(),
            DataKey::from_hex(&KEY_A.to_uppercase())
                .unwrap()
                .fingerprint()
        );
        // Stored beside every value: a change here orphans them all.
        assert_eq!(a.fingerprint(), PINNED_FINGERPRINT_OF_KEY_A);
    }

    /// The first four bytes of HMAC-SHA256(KEY_A, FINGERPRINT_OF), worked
    /// out apart from this code (Python's `hmac`).
    const PINNED_FINGERPRINT_OF_KEY_A: i32 = -268219038;

    #[test]
    fn a_key_that_is_set_and_wrong_is_refused() {
        for bad in ["", "abc", &"g".repeat(64), &"0".repeat(63), &"0".repeat(66)] {
            assert_eq!(DataKey::from_hex(bad).unwrap_err(), DataKeyError::Shape);
        }
        assert_eq!(
            DataKey::from_hex(&"ab".repeat(32)).unwrap_err(),
            DataKeyError::Weak
        );
    }

    #[test]
    fn the_key_bytes_are_read_into_a_buffer_that_is_wiped_on_drop() {
        let bytes: Zeroizing<[u8; KEY_LEN]> = key_bytes(&format!("  {KEY_A}\n")).unwrap();
        let expected: Vec<u8> = (0u8..32).collect();
        assert_eq!(bytes.as_slice(), expected.as_slice());
        assert_eq!(key_bytes("abc").unwrap_err(), DataKeyError::Shape);
        assert_eq!(key_bytes(&"ab".repeat(32)).unwrap_err(), DataKeyError::Weak);
    }

    #[test]
    fn debug_shows_no_key_material() {
        let key = DataKey::from_hex(KEY_A).unwrap();
        let shown = format!("{key:?}");
        assert!(!shown.contains("0001"));
        assert!(shown.contains("fingerprint"));
    }

    #[test]
    fn a_keyring_reads_with_both_keys_and_writes_with_the_new_one() {
        let ids = [Uuid::from_u128(1), Uuid::from_u128(2)];
        let old = DataKey::from_hex(KEY_A).unwrap();
        let sealed_old = old.seal(place("ann", &ids), "N-1").unwrap();
        let ring = Keyring::new(
            DataKey::from_hex(KEY_B).unwrap(),
            Some(DataKey::from_hex(KEY_A).unwrap()),
        )
        .unwrap();
        let fp_a = DataKey::from_hex(KEY_A).unwrap().fingerprint();
        let fp_b = DataKey::from_hex(KEY_B).unwrap().fingerprint();
        assert_eq!(ring.current().fingerprint(), fp_b);
        assert!(ring.reads(fp_a) && ring.reads(fp_b));
        assert!(!ring.reads(fp_a ^ 1));
        let opener = ring.for_fingerprint(fp_a).unwrap();
        assert_eq!(opener.open(place("ann", &ids), &sealed_old).unwrap(), "N-1");

        // Without the previous key, the old value is another key's.
        let alone = Keyring::new(DataKey::from_hex(KEY_B).unwrap(), None).unwrap();
        assert!(alone.for_fingerprint(fp_a).is_none());
        assert!(format!("{ring:?}").contains("fingerprint"));
        assert!(!format!("{ring:?}").contains("0001"));
    }

    #[test]
    fn the_same_key_twice_is_not_a_rotation() {
        assert_eq!(
            Keyring::new(
                DataKey::from_hex(KEY_A).unwrap(),
                Some(DataKey::from_hex(KEY_A).unwrap())
            )
            .unwrap_err(),
            KeyringError::Same
        );
        // The messages name variables, never a value.
        for e in [
            KeyringError::Same,
            KeyringError::PreviousAlone,
            KeyringError::Invalid(PREVIOUS_VAR, DataKeyError::Shape),
        ] {
            let said = e.to_string();
            assert!(said.contains(PREVIOUS_VAR), "{said}");
        }
    }
}
