//! Rotating the data key (2026-12-05): re-encrypt every stored value the
//! previous key made under the current one. Today that is companies'
//! account numbers (S10c).
//!
//! The steps, on the server (README, "Rotating the data key"):
//!
//! 1. Put the old key in `DATA_KEY_PREVIOUS` and a new one in `DATA_KEY`,
//!    and restart. The app now reads numbers made with either key and
//!    writes with the new one (`data_key::Keyring`), so nothing is
//!    unreadable at any point.
//! 2. `ember-trove-api data-key rotate`: each row the previous key made
//!    is opened for its place and sealed again under the new key.
//! 3. `ember-trove-api data-key status` says none is left under the
//!    previous key; take `DATA_KEY_PREVIOUS` out and restart.
//!
//! SECURITY:
//! - It runs only as a server command, never through a route. A number is
//!   in the clear in this process for one row at a time, in a buffer that
//!   is wiped when dropped, and never printed or logged: the report is
//!   counts, and a row that fails is named by its id only.
//! - Each row is opened and sealed for exactly the place the routes use
//!   (`routes::companies::account_place`), so a row's bytes still open
//!   only on that row.
//! - A row is written only if it still holds the bytes that were read
//!   (`repo::company_account::reseal`): a number its owner changed or
//!   removed meanwhile is left to that change. Running it again is safe.
//! - A row the previous key can't open (its bytes were changed or moved)
//!   is kept as it is and counted, never deleted.
//! - Backups made before the rotation hold numbers under the old key.
//!   Restored later, they read as another key's until the old key is put
//!   in `DATA_KEY_PREVIOUS` again and the command is run once more.

use sqlx::PgPool;
use zeroize::Zeroizing;

use crate::{
    data_key::Keyring,
    repo::company_account::{self, Sealed},
    routes::companies::account_place,
};

/// How many rows each key made.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct KeyCounts {
    pub current: i64,
    pub previous: i64,
    /// Made with a key this installation does not hold.
    pub other: i64,
}

/// What a rotation did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Rotated {
    /// Now under the current key.
    pub rotated: usize,
    /// The previous key's fingerprint, and still they did not open: kept.
    pub unopened: usize,
    /// Changed or removed since they were read: left to that change.
    pub changed: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum RotationError {
    #[error(
        "{} is not set: there is no previous key to rotate from",
        crate::data_key::PREVIOUS_VAR
    )]
    NoPrevious,
    #[error("{0}")]
    Repo(#[from] common::EmberTroveError),
    #[error("encrypting a number under the new key failed")]
    Seal,
}

/// Rows by key: current, previous, or another.
pub async fn counts(pool: &PgPool, keys: &Keyring) -> Result<KeyCounts, RotationError> {
    let current = keys.current().fingerprint();
    let previous = keys.previous().map(crate::data_key::DataKey::fingerprint);
    let mut out = KeyCounts::default();
    for (fingerprint, n) in company_account::count_by_key(pool).await? {
        if fingerprint == current {
            out.current += n;
        } else if Some(fingerprint) == previous {
            out.previous += n;
        } else {
            out.other += n;
        }
    }
    Ok(out)
}

/// Re-encrypt every row the previous key made under the current key.
pub async fn rotate(pool: &PgPool, keys: &Keyring) -> Result<Rotated, RotationError> {
    let previous = keys.previous().ok_or(RotationError::NoPrevious)?;
    let current = keys.current();
    let mut out = Rotated::default();
    for row in company_account::sealed_under(pool, previous.fingerprint()).await? {
        let ids = [row.company_id.0, row.id.0];
        let place = account_place(&row.owner_id, &ids);
        let Ok(number) = previous.open(place, &row.sealed.bytes).map(Zeroizing::new) else {
            tracing::error!(account = %row.id, "a stored account number did not open with the previous key");
            out.unopened += 1;
            continue;
        };
        let new = Sealed {
            bytes: current
                .seal(place, &number)
                .map_err(|_| RotationError::Seal)?,
            key_fingerprint: current.fingerprint(),
        };
        if company_account::reseal(pool, row.id, &row.sealed, &new).await? {
            out.rotated += 1;
        } else {
            out.changed += 1;
        }
    }
    Ok(out)
}
