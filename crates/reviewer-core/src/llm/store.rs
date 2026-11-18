//! SQL for `llm_settings` (which also records whether a key is saved, never the key) and
//! `llm_usage`.

use reviewer_llm::{CacheTtl, Model, PricingTable, Purpose, UsageRecord};
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{LlmKeyRecord, LlmSettings, UsageGroup, UsageReport, UsageRun, UsageTotals};
use crate::error::Result;

fn get(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM llm_settings WHERE key = ?1",
            [key],
            |r| r.get(0),
        )
        .optional()?)
}

fn put(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO llm_settings (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub(super) fn load_settings(conn: &Connection) -> Result<LlmSettings> {
    let model = get(conn, "model")?
        .and_then(|id| Model::from_id(&id))
        .unwrap_or_default();
    let cache_ttl = match get(conn, "cache_ttl")?.as_deref() {
        Some("1h") => CacheTtl::OneHour,
        _ => CacheTtl::FiveMinutes,
    };
    Ok(LlmSettings { model, cache_ttl })
}

pub(super) fn save_settings(conn: &Connection, settings: &LlmSettings) -> Result<()> {
    put(conn, "model", settings.model.id())?;
    put(
        conn,
        "cache_ttl",
        match settings.cache_ttl {
            CacheTtl::FiveMinutes => "5m",
            CacheTtl::OneHour => "1h",
        },
    )
}

pub(super) fn load_key_record(conn: &Connection) -> Result<Option<LlmKeyRecord>> {
    let Some(set) = get(conn, "api_key_set")? else {
        return Ok(None);
    };
    let set = set == "1";
    let last4 = if set {
        get(conn, "api_key_last4")?
    } else {
        None
    };
    Ok(Some(LlmKeyRecord { set, last4 }))
}

pub(super) fn save_key_record(conn: &Connection, set: bool, last4: Option<&str>) -> Result<()> {
    put(conn, "api_key_set", if set { "1" } else { "0" })?;
    match last4 {
        Some(last4) => put(conn, "api_key_last4", last4),
        None => {
            conn.execute("DELETE FROM llm_settings WHERE key = 'api_key_last4'", [])?;
            Ok(())
        }
    }
}

pub(super) fn load_pricing_override(conn: &Connection) -> Result<Option<PricingTable>> {
    // Damaged JSON reads as "no override" rather than breaking every run.
    Ok(get(conn, "pricing_override")?.and_then(|json| serde_json::from_str(&json).ok()))
}

pub(super) fn save_pricing_override(conn: &Connection, table: Option<&PricingTable>) -> Result<()> {
    match table {
        Some(table) => put(
            conn,
            "pricing_override",
            &serde_json::to_string(table).unwrap_or_default(),
        ),
        None => {
            conn.execute(
                "DELETE FROM llm_settings WHERE key = 'pricing_override'",
                [],
            )?;
            Ok(())
        }
    }
}

fn purpose_name(purpose: Purpose) -> &'static str {
    match purpose {
        Purpose::Ordering => "ordering",
        Purpose::FollowUp => "follow_up",
    }
}

fn purpose_from(name: &str) -> Purpose {
    if name == "follow_up" {
        Purpose::FollowUp
    } else {
        Purpose::Ordering
    }
}

pub(super) fn insert_usage(
    conn: &Connection,
    repository: &str,
    number: u64,
    record: &UsageRecord,
) -> Result<i64> {
    let u = &record.usage;
    let c = &record.cost;
    conn.execute(
        "INSERT INTO llm_usage (
            created_unix, purpose, model, repository, pr_number, revision, duration_ms,
            input_tokens, cache_write_5m_tokens, cache_write_1h_tokens, cache_read_tokens,
            output_tokens, cost_input, cost_cache_write_5m, cost_cache_write_1h,
            cost_cache_read, cost_output, cost_total, pricing_date, request_id
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
        params![
            record.created_unix,
            purpose_name(record.purpose),
            record.model,
            repository,
            number as i64,
            record.revision,
            record.duration_ms as i64,
            u.input_tokens as i64,
            u.cache_write_5m_tokens as i64,
            u.cache_write_1h_tokens as i64,
            u.cache_read_tokens as i64,
            u.output_tokens as i64,
            c.input,
            c.cache_write_5m,
            c.cache_write_1h,
            c.cache_read,
            c.output,
            c.total,
            record.pricing_date,
            record.request_id,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

const SUMS: &str = "COUNT(*), COALESCE(SUM(input_tokens), 0), COALESCE(SUM(cache_read_tokens), 0),
    COALESCE(SUM(cache_write_5m_tokens + cache_write_1h_tokens), 0),
    COALESCE(SUM(output_tokens), 0), COALESCE(SUM(duration_ms), 0),
    COALESCE(SUM(cost_total), 0.0)";

fn totals_at(row: &Row, offset: usize) -> rusqlite::Result<UsageTotals> {
    let n = |i: usize| row.get::<_, i64>(offset + i).map(|v| v.max(0) as u64);
    Ok(UsageTotals {
        runs: n(0)?,
        input_tokens: n(1)?,
        cache_read_tokens: n(2)?,
        cache_write_tokens: n(3)?,
        output_tokens: n(4)?,
        duration_ms: n(5)?,
        cost: row.get(offset + 6)?,
    })
}

pub(super) fn pr_totals(conn: &Connection, repository: &str, number: u64) -> Result<UsageTotals> {
    Ok(conn.query_row(
        &format!("SELECT {SUMS} FROM llm_usage WHERE repository = ?1 AND pr_number = ?2"),
        params![repository, number as i64],
        |row| totals_at(row, 0),
    )?)
}

fn groups(
    conn: &Connection,
    key_expr: &str,
    order: &str,
    from: i64,
    to: i64,
) -> Result<Vec<UsageGroup>> {
    let sql = format!(
        "SELECT {key_expr} AS k, {SUMS} FROM llm_usage
         WHERE created_unix >= ?1 AND created_unix < ?2 GROUP BY k ORDER BY {order}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![from, to], |row| {
        Ok(UsageGroup {
            key: row.get(0)?,
            totals: totals_at(row, 1)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(super) fn report(
    conn: &Connection,
    from: i64,
    to: i64,
    utc_offset_minutes: i32,
) -> Result<UsageReport> {
    let totals = conn.query_row(
        &format!("SELECT {SUMS} FROM llm_usage WHERE created_unix >= ?1 AND created_unix < ?2"),
        params![from, to],
        |row| totals_at(row, 0),
    )?;
    let offset = i64::from(utc_offset_minutes) * 60;
    let by = |key: &str, order: &str| groups(conn, key, order, from, to);
    Ok(UsageReport {
        totals,
        by_day: by(
            // The offset is an integer we computed, so inlining it is safe.
            &format!("date(created_unix + ({offset}), 'unixepoch')"),
            "k ASC",
        )?,
        by_pr: by(
            "repository || '#' || pr_number",
            "SUM(cost_total) DESC, k ASC",
        )?,
        by_repository: by("repository", "SUM(cost_total) DESC, k ASC")?,
        by_purpose: by("purpose", "SUM(cost_total) DESC, k ASC")?,
    })
}

pub(super) fn runs(
    conn: &Connection,
    limit: u32,
    pr: Option<(&str, u64)>,
) -> Result<Vec<UsageRun>> {
    let (repository, number) = match pr {
        Some((r, n)) => (Some(r.to_string()), Some(n as i64)),
        None => (None, None),
    };
    let mut stmt = conn.prepare(
        "SELECT id, created_unix, purpose, model, repository, pr_number, revision, duration_ms,
                input_tokens, cache_read_tokens, cache_write_5m_tokens, cache_write_1h_tokens,
                output_tokens, cost_total, pricing_date
         FROM llm_usage
         WHERE (?1 IS NULL OR (repository = ?1 AND pr_number = ?2))
         ORDER BY created_unix DESC, id DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![repository, number, limit], |row| {
        let n = |i: usize| row.get::<_, i64>(i).map(|v| v.max(0) as u64);
        Ok(UsageRun {
            id: row.get(0)?,
            created_unix: row.get(1)?,
            purpose: purpose_from(&row.get::<_, String>(2)?),
            model: row.get(3)?,
            repository: row.get(4)?,
            number: n(5)?,
            revision: row.get(6)?,
            duration_ms: n(7)?,
            input_tokens: n(8)?,
            cache_read_tokens: n(9)?,
            cache_write_5m_tokens: n(10)?,
            cache_write_1h_tokens: n(11)?,
            output_tokens: n(12)?,
            cost: row.get(13)?,
            pricing_date: row.get(14)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
