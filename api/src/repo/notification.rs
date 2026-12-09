//! What a person did with their notifications (#433): `notification_marks`.
//!
//! SECURITY: always the caller's own (`subject: &str`, no admin bypass).
//! The routes only ever pass keys of the caller's list as it is now
//! (`common::notification::markable`), so no row holds a key the caller
//! made up. A key holds ids and a day, never words.

use async_trait::async_trait;
use common::{EmberTroveError, notification::Mark, review::ReviewSettings};
use sqlx::PgPool;

#[async_trait]
pub trait NotificationRepo: Send + Sync {
    /// The marks `subject` has on any of `keys`.
    async fn marks(&self, subject: &str, keys: &[String]) -> Result<Vec<Mark>, EmberTroveError>;

    /// Marks `keys` read (once: a key read already keeps its time).
    async fn mark_read(&self, subject: &str, keys: &[String]) -> Result<(), EmberTroveError>;

    /// Dismisses `key`, which also reads it.
    async fn dismiss(&self, subject: &str, key: &str) -> Result<(), EmberTroveError>;

    /// Deletes every account's marks older than `days`: the daily sweep.
    async fn prune(&self, days: i64) -> Result<u64, EmberTroveError>;

    /// `subject`'s review day (#460, D6); the default when they chose none.
    async fn review_settings(&self, subject: &str) -> Result<ReviewSettings, EmberTroveError>;

    /// Stores `subject`'s review day. The route checks it is a day.
    async fn set_review_settings(
        &self,
        subject: &str,
        settings: ReviewSettings,
    ) -> Result<(), EmberTroveError>;
}

pub struct PgNotificationRepo {
    pool: PgPool,
}

impl PgNotificationRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// The driver's message is dropped: it can quote a key.
fn failed(what: &'static str) -> impl Fn(sqlx::Error) -> EmberTroveError {
    move |_| EmberTroveError::Internal(format!("{what} failed"))
}

#[derive(sqlx::FromRow)]
struct Row {
    key: String,
    read: bool,
    dismissed: bool,
}

#[async_trait]
impl NotificationRepo for PgNotificationRepo {
    async fn review_settings(&self, subject: &str) -> Result<ReviewSettings, EmberTroveError> {
        let day: Option<i16> =
            sqlx::query_scalar("SELECT weekday FROM review_settings WHERE subject_id = $1")
                .bind(subject)
                .fetch_optional(&self.pool)
                .await
                .map_err(failed("read the review day"))?;
        Ok(day
            .and_then(|d| u8::try_from(d).ok())
            .map(|weekday| ReviewSettings { weekday })
            .unwrap_or_default())
    }

    async fn set_review_settings(
        &self,
        subject: &str,
        settings: ReviewSettings,
    ) -> Result<(), EmberTroveError> {
        sqlx::query(
            "INSERT INTO review_settings (subject_id, weekday) VALUES ($1, $2) \
             ON CONFLICT (subject_id) DO UPDATE SET weekday = $2, updated_at = now()",
        )
        .bind(subject)
        .bind(i16::from(settings.weekday))
        .execute(&self.pool)
        .await
        .map_err(failed("store the review day"))?;
        Ok(())
    }

    async fn marks(&self, subject: &str, keys: &[String]) -> Result<Vec<Mark>, EmberTroveError> {
        if keys.is_empty() {
            return Ok(vec![]);
        }
        let rows = sqlx::query_as::<_, Row>(
            "SELECT key, read_at IS NOT NULL AS read, dismissed_at IS NOT NULL AS dismissed \
             FROM notification_marks WHERE subject_id = $1 AND key = ANY($2)",
        )
        .bind(subject)
        .bind(keys)
        .fetch_all(&self.pool)
        .await
        .map_err(failed("read the notification marks"))?;
        Ok(rows
            .into_iter()
            .map(|r| Mark {
                key: r.key,
                read: r.read,
                dismissed: r.dismissed,
            })
            .collect())
    }

    async fn mark_read(&self, subject: &str, keys: &[String]) -> Result<(), EmberTroveError> {
        if keys.is_empty() {
            return Ok(());
        }
        sqlx::query(
            "INSERT INTO notification_marks (subject_id, key, read_at) \
             SELECT $1, k, clock_timestamp() FROM unnest($2::text[]) AS k \
             ON CONFLICT (subject_id, key) DO UPDATE \
             SET read_at = COALESCE(notification_marks.read_at, EXCLUDED.read_at)",
        )
        .bind(subject)
        .bind(keys)
        .execute(&self.pool)
        .await
        .map_err(failed("mark notifications read"))?;
        Ok(())
    }

    async fn dismiss(&self, subject: &str, key: &str) -> Result<(), EmberTroveError> {
        sqlx::query(
            "INSERT INTO notification_marks (subject_id, key, read_at, dismissed_at) \
             VALUES ($1, $2, clock_timestamp(), clock_timestamp()) \
             ON CONFLICT (subject_id, key) DO UPDATE \
             SET read_at = COALESCE(notification_marks.read_at, EXCLUDED.read_at), \
                 dismissed_at = COALESCE(notification_marks.dismissed_at, EXCLUDED.dismissed_at)",
        )
        .bind(subject)
        .bind(key)
        .execute(&self.pool)
        .await
        .map_err(failed("dismiss a notification"))?;
        Ok(())
    }

    async fn prune(&self, days: i64) -> Result<u64, EmberTroveError> {
        let done = sqlx::query(
            "DELETE FROM notification_marks \
             WHERE created_at < clock_timestamp() - make_interval(days => $1::int)",
        )
        .bind(days)
        .execute(&self.pool)
        .await
        .map_err(failed("prune the notification marks"))?;
        Ok(done.rows_affected())
    }
}
