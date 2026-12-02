//! Postgres. Every statement takes its values as parameters.

use std::time::{Duration, SystemTime};

use serde::Serialize;
use sqlx::Row as _;
use sqlx::postgres::{PgPool, PgPoolOptions};

use crate::model::Row;

/// The database `compose.yaml` starts. A local container bound to loopback, not a secret.
pub const DEFAULT_DATABASE_URL: &str = "postgres://indexer:indexer@127.0.0.1:54329/indexer";

/// `DATABASE_URL` if set, otherwise the compose database.
pub fn database_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_DATABASE_URL.to_owned())
}

/// Which stream a row, a cursor or a count belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Scope {
    pub network: String,
    pub source: String,
    pub program: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct StoredRow {
    pub id: i64,
    /// The address of the program the row came from.
    pub program: String,
    #[serde(flatten)]
    pub row: Row,
    pub backfilled: bool,
    /// Seconds since the Unix epoch.
    pub block_time: Option<i64>,
    /// Milliseconds from the block's time to the row being stored. The block's time is whole seconds.
    pub latency_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Gap {
    pub from_slot: u64,
    pub to_slot: u64,
    pub reason: String,
}

/// Over rows that arrived live and whose block time is known.
#[derive(Debug, Clone, Serialize, Default)]
pub struct Latency {
    pub rows: i64,
    pub p50_ms: Option<i64>,
    pub p95_ms: Option<i64>,
    pub max_ms: Option<i64>,
    pub within_target: i64,
    pub target_ms: i64,
}

#[derive(Clone)]
pub struct Store {
    pool: PgPool,
}

const ROW_COLUMNS: &str = "e.id, e.program, e.kind, e.pool, e.mint_a, e.mint_b, e.amount_a::text AS amount_a, \
     e.amount_b::text AS amount_b, e.signature, e.slot, e.ix_index, e.inner_index, e.backfilled, \
     extract(epoch FROM b.block_time)::bigint AS block_time, \
     (extract(epoch FROM (e.stored_at - b.block_time)) * 1000)::bigint AS latency_ms";

fn stored_row(record: &sqlx::postgres::PgRow) -> sqlx::Result<StoredRow> {
    let amount = |column: &str| -> sqlx::Result<u64> {
        record
            .try_get::<String, _>(column)?
            .parse()
            .map_err(|e| sqlx::Error::Decode(Box::new(e)))
    };
    Ok(StoredRow {
        id: record.try_get("id")?,
        program: record.try_get("program")?,
        row: Row {
            kind: match record.try_get::<String, _>("kind")?.as_str() {
                "swap" => crate::model::Kind::Swap,
                _ => crate::model::Kind::PoolCreated,
            },
            pool: record.try_get("pool")?,
            mint_a: record.try_get("mint_a")?,
            mint_b: record.try_get("mint_b")?,
            amount_a: amount("amount_a")?,
            amount_b: amount("amount_b")?,
            signature: record.try_get("signature")?,
            slot: record.try_get::<i64, _>("slot")? as u64,
            ix_index: record.try_get("ix_index")?,
            inner_index: record.try_get("inner_index")?,
        },
        backfilled: record.try_get("backfilled")?,
        block_time: record.try_get("block_time")?,
        latency_ms: record.try_get("latency_ms")?,
    })
}

impl Store {
    pub async fn connect(url: &str) -> sqlx::Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(5)
            // A database that is not there should be said in seconds, not after the 30-second default.
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await?;
        Ok(Self { pool })
    }

    pub async fn migrate(&self) -> sqlx::Result<()> {
        sqlx::raw_sql(include_str!("schema.sql"))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The server's version as Postgres numbers it: 160016 is 16.16.
    pub async fn server_version_num(&self) -> sqlx::Result<i32> {
        sqlx::query_scalar("SELECT current_setting('server_version_num')::int4")
            .fetch_one(&self.pool)
            .await
    }

    /// Stores the row unless one with its identity is there already. `None` means it was.
    pub async fn insert(
        &self,
        scope: &Scope,
        row: &Row,
        backfilled: bool,
        received_at: SystemTime,
    ) -> sqlx::Result<Option<StoredRow>> {
        let received = received_at
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        let id: Option<i64> = sqlx::query_scalar(
            "INSERT INTO events (network, source, program, kind, pool, mint_a, mint_b, amount_a, amount_b, \
                                 signature, slot, ix_index, inner_index, backfilled, received_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8::numeric, $9::numeric, $10, $11, $12, $13, $14, to_timestamp($15)) \
             ON CONFLICT (signature, ix_index, inner_index) DO NOTHING RETURNING id",
        )
        .bind(&scope.network)
        .bind(&scope.source)
        .bind(&scope.program)
        .bind(row.kind.as_str())
        .bind(&row.pool)
        .bind(&row.mint_a)
        .bind(&row.mint_b)
        .bind(row.amount_a.to_string())
        .bind(row.amount_b.to_string())
        .bind(&row.signature)
        .bind(row.slot as i64)
        .bind(row.ix_index)
        .bind(row.inner_index)
        .bind(backfilled)
        .bind(received)
        .fetch_optional(&self.pool)
        .await?;
        match id {
            None => Ok(None),
            Some(id) => self.by_id(scope, id).await.map(Some),
        }
    }

    async fn by_id(&self, scope: &Scope, id: i64) -> sqlx::Result<StoredRow> {
        let record = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {ROW_COLUMNS} FROM events e LEFT JOIN block_times b ON b.network = e.network AND b.slot = e.slot \
             WHERE e.id = $1 AND e.network = $2"
        )))
        .bind(id)
        .bind(&scope.network)
        .fetch_one(&self.pool)
        .await?;
        stored_row(&record)
    }

    /// Newest first, from every program read on the scope's network and source.
    pub async fn latest(&self, scope: &Scope, limit: i64) -> sqlx::Result<Vec<StoredRow>> {
        let records = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {ROW_COLUMNS} FROM events e LEFT JOIN block_times b ON b.network = e.network AND b.slot = e.slot \
             WHERE e.network = $1 AND e.source = $2 ORDER BY e.slot DESC, e.id DESC LIMIT $3"
        )))
        .bind(&scope.network)
        .bind(&scope.source)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        records.iter().map(stored_row).collect()
    }

    pub async fn cursor(&self, scope: &Scope) -> sqlx::Result<Option<u64>> {
        let slot: Option<i64> = sqlx::query_scalar(
            "SELECT slot FROM cursors WHERE network = $1 AND source = $2 AND program = $3",
        )
        .bind(&scope.network)
        .bind(&scope.source)
        .bind(&scope.program)
        .fetch_optional(&self.pool)
        .await?;
        Ok(slot.map(|slot| slot as u64))
    }

    /// Moves the cursor forward. It never moves back: a replayed slot must not undo progress.
    pub async fn advance_cursor(&self, scope: &Scope, slot: u64) -> sqlx::Result<()> {
        sqlx::query(
            "INSERT INTO cursors (network, source, program, slot) VALUES ($1, $2, $3, $4) \
             ON CONFLICT (network, source, program) DO UPDATE SET slot = GREATEST(cursors.slot, EXCLUDED.slot)",
        )
        .bind(&scope.network)
        .bind(&scope.source)
        .bind(&scope.program)
        .bind(slot as i64)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn record_gap(&self, scope: &Scope, gap: &Gap) -> sqlx::Result<()> {
        sqlx::query("INSERT INTO gaps (network, source, program, from_slot, to_slot, reason) VALUES ($1, $2, $3, $4, $5, $6)")
            .bind(&scope.network)
            .bind(&scope.source)
            .bind(&scope.program)
            .bind(gap.from_slot as i64)
            .bind(gap.to_slot as i64)
            .bind(&gap.reason)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn gaps(&self, scope: &Scope) -> sqlx::Result<Vec<Gap>> {
        let records = sqlx::query("SELECT from_slot, to_slot, reason FROM gaps WHERE network = $1 AND source = $2 AND program = $3 ORDER BY id")
            .bind(&scope.network)
            .bind(&scope.source)
            .bind(&scope.program)
            .fetch_all(&self.pool)
            .await?;
        records
            .iter()
            .map(|r| {
                Ok(Gap {
                    from_slot: r.try_get::<i64, _>("from_slot")? as u64,
                    to_slot: r.try_get::<i64, _>("to_slot")? as u64,
                    reason: r.try_get("reason")?,
                })
            })
            .collect()
    }

    pub async fn set_block_time(
        &self,
        scope: &Scope,
        slot: u64,
        unix_seconds: i64,
    ) -> sqlx::Result<()> {
        sqlx::query("INSERT INTO block_times (network, slot, block_time) VALUES ($1, $2, to_timestamp($3)) ON CONFLICT DO NOTHING")
            .bind(&scope.network)
            .bind(slot as i64)
            .bind(unix_seconds as f64)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn bump(&self, scope: &Scope, name: &str, by: i64) -> sqlx::Result<()> {
        sqlx::query(
            "INSERT INTO counters (network, source, program, name, n) VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (network, source, program, name) DO UPDATE SET n = counters.n + EXCLUDED.n",
        )
        .bind(&scope.network)
        .bind(&scope.source)
        .bind(&scope.program)
        .bind(name)
        .bind(by)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn counters(
        &self,
        scope: &Scope,
    ) -> sqlx::Result<std::collections::BTreeMap<String, i64>> {
        let records = sqlx::query(
            "SELECT name, n FROM counters WHERE network = $1 AND source = $2 AND program = $3",
        )
        .bind(&scope.network)
        .bind(&scope.source)
        .bind(&scope.program)
        .fetch_all(&self.pool)
        .await?;
        records
            .iter()
            .map(|r| Ok((r.try_get("name")?, r.try_get("n")?)))
            .collect()
    }

    pub async fn latency(&self, scope: &Scope, target_ms: i64) -> sqlx::Result<Latency> {
        let record = sqlx::query(
            "WITH l AS (SELECT (extract(epoch FROM (e.stored_at - b.block_time)) * 1000)::bigint AS ms \
                        FROM events e JOIN block_times b ON b.network = e.network AND b.slot = e.slot \
                        WHERE e.network = $1 AND e.source = $2 AND NOT e.backfilled) \
             SELECT count(*) AS rows, \
                    (percentile_cont(0.5) WITHIN GROUP (ORDER BY ms))::bigint AS p50, \
                    (percentile_cont(0.95) WITHIN GROUP (ORDER BY ms))::bigint AS p95, \
                    max(ms) AS max, count(*) FILTER (WHERE ms <= $3) AS within FROM l",
        )
        .bind(&scope.network)
        .bind(&scope.source)
        .bind(target_ms)
        .fetch_one(&self.pool)
        .await?;
        Ok(Latency {
            rows: record.try_get("rows")?,
            p50_ms: record.try_get("p50")?,
            p95_ms: record.try_get("p95")?,
            max_ms: record.try_get("max")?,
            within_target: record.try_get("within")?,
            target_ms,
        })
    }
}
