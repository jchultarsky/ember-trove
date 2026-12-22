//! Anonymous usage counters (`common::usage`, migration 067).
//!
//! Installation statistics, not account data: no statement here takes an
//! account, and the tables are in no backup and no purge. The day is the
//! database's (`CURRENT_DATE`), never the browser's.

use async_trait::async_trait;
use common::{
    EmberTroveError,
    usage::{EventTotal, KEPT_DAYS, PathTotal, REPORT_PATHS, Tally, UsageReport},
};
use sqlx::{AssertSqlSafe, PgPool};

#[async_trait]
pub trait UsageRepo: Send + Sync {
    /// Add a folded batch to today's counts.
    async fn record(&self, tally: &Tally) -> Result<(), EmberTroveError>;
    /// The totals of the last `days` days, today included.
    async fn report(&self, days: i32) -> Result<UsageReport, EmberTroveError>;
    /// Delete days older than [`KEPT_DAYS`]; returns the rows deleted.
    async fn sweep(&self) -> Result<u64, EmberTroveError>;
}

pub struct PgUsageRepo {
    pool: PgPool,
}

impl PgUsageRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn db(what: &str) -> impl Fn(sqlx::Error) -> EmberTroveError + '_ {
    move |e| EmberTroveError::Internal(format!("usage {what} failed: {e}"))
}

#[async_trait]
impl UsageRepo for PgUsageRepo {
    async fn record(&self, tally: &Tally) -> Result<(), EmberTroveError> {
        if tally.is_empty() {
            return Ok(());
        }
        // The tally holds each key once, in a fixed order: one statement
        // per table, rows locked in the same order by every writer.
        let names: Vec<String> = tally.events.iter().map(|(e, _)| e.name()).collect();
        let counts: Vec<i64> = tally.events.iter().map(|(_, c)| i64::from(*c)).collect();
        let froms: Vec<&str> = tally.paths.iter().map(|(f, _, _)| f.as_str()).collect();
        let tos: Vec<&str> = tally.paths.iter().map(|(_, t, _)| t.as_str()).collect();
        let path_counts: Vec<i64> = tally.paths.iter().map(|(_, _, c)| i64::from(*c)).collect();
        let mut tx = self.pool.begin().await.map_err(db("begin"))?;
        if !names.is_empty() {
            sqlx::query(
                "INSERT INTO usage_daily (day, event, count)
                 SELECT CURRENT_DATE, e, c FROM UNNEST($1::text[], $2::bigint[]) AS u(e, c)
                 ON CONFLICT (day, event) DO UPDATE SET count = usage_daily.count + EXCLUDED.count",
            )
            .bind(&names)
            .bind(&counts)
            .execute(&mut *tx)
            .await
            .map_err(db("record events"))?;
        }
        if !froms.is_empty() {
            sqlx::query(
                "INSERT INTO usage_paths (day, from_page, to_page, count)
                 SELECT CURRENT_DATE, f, t, c
                 FROM UNNEST($1::text[], $2::text[], $3::bigint[]) AS u(f, t, c)
                 ON CONFLICT (day, from_page, to_page)
                 DO UPDATE SET count = usage_paths.count + EXCLUDED.count",
            )
            .bind(&froms)
            .bind(&tos)
            .bind(&path_counts)
            .execute(&mut *tx)
            .await
            .map_err(db("record paths"))?;
        }
        tx.commit().await.map_err(db("commit"))
    }

    async fn report(&self, days: i32) -> Result<UsageReport, EmberTroveError> {
        #[derive(sqlx::FromRow)]
        struct E {
            event: String,
            total: i64,
            last_7: i64,
            days_used: i64,
        }
        #[derive(sqlx::FromRow)]
        struct P {
            from_page: String,
            to_page: String,
            total: i64,
        }
        let since = "CURRENT_DATE - ($1::int - 1)";
        let events = sqlx::query_as::<_, E>(AssertSqlSafe(format!(
            "SELECT event, sum(count)::bigint AS total,
                    COALESCE(sum(count) FILTER (WHERE day > CURRENT_DATE - 7), 0)::bigint AS last_7,
                    count(*)::bigint AS days_used
             FROM usage_daily WHERE day >= {since}
             GROUP BY event ORDER BY total DESC, event"
        )))
        .bind(days)
        .fetch_all(&self.pool)
        .await
        .map_err(db("report events"))?;
        let paths = sqlx::query_as::<_, P>(AssertSqlSafe(format!(
            "SELECT from_page, to_page, sum(count)::bigint AS total
             FROM usage_paths WHERE day >= {since}
             GROUP BY from_page, to_page ORDER BY total DESC, from_page, to_page
             LIMIT $2"
        )))
        .bind(days)
        .bind(i64::try_from(REPORT_PATHS).unwrap_or(50))
        .fetch_all(&self.pool)
        .await
        .map_err(db("report paths"))?;
        let days_recorded: i64 = sqlx::query_scalar(AssertSqlSafe(format!(
            "SELECT count(DISTINCT day)::bigint FROM usage_daily WHERE day >= {since}"
        )))
        .bind(days)
        .fetch_one(&self.pool)
        .await
        .map_err(db("report days"))?;
        // The window day by day. A day's token calls are one row: by
        // route and outcome the series would grow with every route. Both
        // the pattern and the name are bound constants.
        #[derive(sqlx::FromRow)]
        struct D {
            day: common::when::Date,
            name: String,
            count: i64,
        }
        let daily = sqlx::query_as::<_, D>(AssertSqlSafe(format!(
            "SELECT day, CASE WHEN event LIKE $2 THEN $3 ELSE event END AS name,
                    sum(count)::bigint AS count
             FROM usage_daily WHERE day >= {since}
             GROUP BY 1, 2 ORDER BY 1, 2"
        )))
        .bind(days)
        .bind("api:%")
        .bind(common::usage_report::API_CALLS)
        .fetch_all(&self.pool)
        .await
        .map_err(db("report daily"))?;
        let today: common::when::Date = sqlx::query_scalar("SELECT CURRENT_DATE")
            .fetch_one(&self.pool)
            .await
            .map_err(db("report today"))?;
        Ok(UsageReport {
            days,
            days_recorded,
            today: Some(today),
            daily: daily
                .into_iter()
                .map(|r| common::usage_report::DayCount {
                    day: r.day,
                    name: r.name,
                    count: r.count,
                })
                .collect(),
            events: events
                .into_iter()
                .map(|r| EventTotal {
                    name: r.event,
                    total: r.total,
                    last_7: r.last_7,
                    days_used: r.days_used,
                })
                .collect(),
            paths: paths
                .into_iter()
                .map(|r| PathTotal {
                    from: r.from_page,
                    to: r.to_page,
                    total: r.total,
                })
                .collect(),
        })
    }

    async fn sweep(&self) -> Result<u64, EmberTroveError> {
        let a = sqlx::query("DELETE FROM usage_daily WHERE day < CURRENT_DATE - $1::int")
            .bind(KEPT_DAYS)
            .execute(&self.pool)
            .await
            .map_err(db("sweep events"))?;
        let b = sqlx::query("DELETE FROM usage_paths WHERE day < CURRENT_DATE - $1::int")
            .bind(KEPT_DAYS)
            .execute(&self.pool)
            .await
            .map_err(db("sweep paths"))?;
        Ok(a.rows_affected() + b.rows_affected())
    }
}
