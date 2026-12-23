//! Diagnostics log (PLAN §9C): one table of events from every layer (Rust core, Tauri
//! commands, the Kotlin plugins and the frontend), exported by the owner as a zip of
//! `events.jsonl` + `summary.md`. Secrets are redacted before a row is stored and again at
//! export. Writing is cheap and never fails the action it logs: callers ignore the result.

mod redact;
mod summary;
pub mod zip;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::Result;

pub use redact::{redact, redact_value, register_secret};
pub use summary::summary;

/// Events older than this are pruned.
pub const MAX_AGE_MS: i64 = 30 * 24 * 3600 * 1000;
/// About this many bytes of events are kept; the oldest go first.
pub const MAX_BYTES: i64 = 50 * 1024 * 1024;

pub const FEATURES: &[&str] = &[
    "app", "chat", "coach", "quick_add", "typed_parse", "receipt", "voice", "capture", "model", "model_download",
    "backup", "app_lock", "reminders", "ui",
];
pub const STATUSES: &[&str] = &[
    "ok", "fallback", "guard_trip", "validation_fail", "low_confidence", "user_corrected", "timeout", "oom", "error",
    "cancelled",
];
/// Statuses counted as errors in the summary.
pub const ERRORS: &[&str] = &["error", "timeout", "oom"];

/// The build and session every event carries.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub session: String,
    pub app_version: String,
    pub git_commit: String,
    /// debug | release
    pub build: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Event {
    #[serde(default)]
    pub at_ms: i64,
    #[serde(default)]
    pub session: String,
    #[serde(default)]
    pub app_version: String,
    #[serde(default)]
    pub git_commit: String,
    #[serde(default)]
    pub build: String,
    pub feature: String,
    pub stage: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backtrace: Option<String>,
    /// Numbers and decisions (tokens, timings, which step ran, agreement per field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    /// The owner's own text (messages, receipt text, prompts, raw model output): an export
    /// can leave it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Value>,
}

impl Event {
    pub fn new(feature: &str, stage: &str, status: &str) -> Self {
        Event { feature: feature.into(), stage: stage.into(), status: status.into(), ..Default::default() }
    }
    pub fn model(mut self, m: impl Into<String>) -> Self {
        self.model = Some(m.into());
        self
    }
    pub fn ms(mut self, ms: i64) -> Self {
        self.duration_ms = Some(ms);
        self
    }
    pub fn error(mut self, kind: impl Into<String>, message: impl Into<String>) -> Self {
        self.error_kind = Some(kind.into());
        self.message = Some(message.into());
        self
    }
    pub fn message(mut self, m: impl Into<String>) -> Self {
        self.message = Some(m.into());
        self
    }
    pub fn backtrace(mut self, b: impl Into<String>) -> Self {
        self.backtrace = Some(b.into());
        self
    }
    pub fn data(mut self, d: Value) -> Self {
        self.data = Some(d);
        self
    }
    pub fn text(mut self, t: Value) -> Self {
        self.text = Some(t);
        self
    }
    /// Fills in the time and the build/session.
    pub fn stamp(mut self, meta: &Meta, at_ms: i64) -> Self {
        if self.at_ms == 0 {
            self.at_ms = at_ms;
        }
        if self.session.is_empty() {
            self.session = meta.session.clone();
        }
        if self.app_version.is_empty() {
            self.app_version = meta.app_version.clone();
        }
        if self.git_commit.is_empty() {
            self.git_commit = meta.git_commit.clone();
        }
        if self.build.is_empty() {
            self.build = meta.build.clone();
        }
        self
    }

    /// Redacted copy, with names kept short and to the known words.
    fn cleaned(&self) -> Event {
        let word = |s: &str, known: &[&str], other: &str| {
            let s = s.trim().to_ascii_lowercase();
            if known.contains(&s.as_str()) { s } else if s.is_empty() { other.to_string() } else { cut(&s, 40) }
        };
        Event {
            feature: word(&self.feature, FEATURES, "app"),
            stage: cut(&redact(self.stage.trim()), 60),
            status: {
                let s = self.status.trim().to_ascii_lowercase();
                if STATUSES.contains(&s.as_str()) { s } else { "error".into() }
            },
            model: self.model.as_deref().map(|m| cut(&redact(m), 120)),
            error_kind: self.error_kind.as_deref().map(|m| cut(&redact(m), 120)),
            message: self.message.as_deref().map(|m| cut(&redact(m), 4_000)),
            backtrace: self.backtrace.as_deref().map(|m| cut(&redact(m), 64_000)),
            data: self.data.as_ref().map(redact_value),
            text: self.text.as_ref().map(redact_value),
            ..self.clone()
        }
    }
}

fn cut(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

/// Stores one event (redacted). Callers ignore the result: logging never fails an action.
pub fn record(conn: &Connection, ev: &Event) -> Result<i64> {
    let e = ev.cleaned();
    let data = e.data.as_ref().map(|v| v.to_string());
    let text = e.text.as_ref().map(|v| v.to_string());
    let bytes = 200
        + [&e.message, &e.backtrace, &data, &text, &e.model, &e.error_kind]
            .iter()
            .map(|s| s.as_ref().map(|s| s.len()).unwrap_or(0))
            .sum::<usize>() as i64;
    conn.execute(
        "INSERT INTO diag_events (at_ms, session, app_version, git_commit, build, feature, stage, status, model, duration_ms, error_kind, message, backtrace, data, text, bytes)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            e.at_ms, e.session, e.app_version, e.git_commit, e.build, e.feature, e.stage, e.status, e.model, e.duration_ms,
            e.error_kind, e.message, e.backtrace, data, text, bytes
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Keeps 30 days and about 50 MB; returns how many events went.
pub fn prune(conn: &Connection, now_ms: i64) -> Result<usize> {
    prune_to(conn, now_ms, MAX_AGE_MS, MAX_BYTES)
}

pub fn prune_to(conn: &Connection, now_ms: i64, max_age_ms: i64, max_bytes: i64) -> Result<usize> {
    let mut n = conn.execute("DELETE FROM diag_events WHERE at_ms < ?1", [now_ms - max_age_ms])?;
    let total: i64 = conn.query_row("SELECT COALESCE(SUM(bytes), 0) FROM diag_events", [], |r| r.get(0))?;
    if total > max_bytes {
        // The newest events whose running total stays under the cap are kept.
        let cutoff: Option<i64> = conn
            .query_row(
                "SELECT id FROM (SELECT id, SUM(bytes) OVER (ORDER BY at_ms DESC, id DESC) AS run FROM diag_events)
                 WHERE run > ?1 ORDER BY run LIMIT 1",
                [max_bytes],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = cutoff {
            let at: i64 = conn.query_row("SELECT at_ms FROM diag_events WHERE id = ?1", [id], |r| r.get(0))?;
            n += conn.execute("DELETE FROM diag_events WHERE at_ms < ?1 OR (at_ms = ?1 AND id <= ?2)", params![at, id])?;
        }
    }
    Ok(n)
}

pub fn clear(conn: &Connection) -> Result<usize> {
    Ok(conn.execute("DELETE FROM diag_events", [])?)
}

/// Viewer filter; empty fields match everything.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Filter {
    pub feature: Option<String>,
    pub model: Option<String>,
    pub status: Option<String>,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: i64,
    #[serde(flatten)]
    pub event: Event,
}

const COLS: &str = "id, at_ms, session, app_version, git_commit, build, feature, stage, status, model, duration_ms, error_kind, message, backtrace, data, text";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    let json = |s: Option<String>| s.and_then(|s| serde_json::from_str::<Value>(&s).ok());
    Ok(Row {
        id: r.get(0)?,
        event: Event {
            at_ms: r.get(1)?,
            session: r.get(2)?,
            app_version: r.get(3)?,
            git_commit: r.get(4)?,
            build: r.get(5)?,
            feature: r.get(6)?,
            stage: r.get(7)?,
            status: r.get(8)?,
            model: r.get(9)?,
            duration_ms: r.get(10)?,
            error_kind: r.get(11)?,
            message: r.get(12)?,
            backtrace: r.get(13)?,
            data: json(r.get(14)?),
            text: json(r.get(15)?),
        },
    })
}

/// Newest first, for the viewer.
pub fn list(conn: &Connection, f: &Filter) -> Result<Vec<Row>> {
    let opt = |s: &Option<String>| s.as_deref().filter(|s| !s.is_empty()).map(str::to_string);
    let mut st = conn.prepare(&format!(
        "SELECT {COLS} FROM diag_events
         WHERE (?1 IS NULL OR feature = ?1) AND (?2 IS NULL OR model = ?2) AND (?3 IS NULL OR status = ?3)
         ORDER BY at_ms DESC, id DESC LIMIT ?4"
    ))?;
    let rows = st.query_map(params![opt(&f.feature), opt(&f.model), opt(&f.status), f.limit.unwrap_or(200).clamp(1, 2000)], row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Every event, oldest first (export).
pub fn all(conn: &Connection) -> Result<Vec<Event>> {
    let mut st = conn.prepare(&format!("SELECT {COLS} FROM diag_events ORDER BY at_ms, id"))?;
    let rows = st.query_map([], row)?;
    Ok(rows.map(|r| r.map(|r| r.event)).collect::<rusqlite::Result<_>>()?)
}

/// What the viewer's filters can choose from, and the totals.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Facets {
    pub features: Vec<String>,
    pub models: Vec<String>,
    pub statuses: Vec<String>,
    pub count: i64,
    pub bytes: i64,
    pub errors: i64,
}

pub fn facets(conn: &Connection) -> Result<Facets> {
    let col = |sql: &str| -> Result<Vec<String>> {
        let mut st = conn.prepare(sql)?;
        let v = st.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(v)
    };
    let (count, bytes) = conn.query_row("SELECT count(*), COALESCE(SUM(bytes), 0) FROM diag_events", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let errors = conn.query_row("SELECT count(*) FROM diag_events WHERE status IN ('error', 'timeout', 'oom')", [], |r| r.get(0))?;
    Ok(Facets {
        features: col("SELECT DISTINCT feature FROM diag_events ORDER BY feature")?,
        models: col("SELECT DISTINCT model FROM diag_events WHERE model IS NOT NULL ORDER BY model")?,
        statuses: col("SELECT DISTINCT status FROM diag_events ORDER BY status")?,
        count,
        bytes,
        errors,
    })
}

/// One event per line. `include_text` false drops the owner's text (messages, receipts,
/// prompts and model output). Redacted again on the way out.
pub fn jsonl(events: &[Event], include_text: bool) -> String {
    let mut out = String::new();
    for e in events {
        let mut e = e.cleaned();
        // The status/feature words of an imported event are kept as stored.
        if !include_text {
            e.text = None;
        }
        if let Ok(line) = serde_json::to_string(&e) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

/// Parses `events.jsonl` back (the agent's side, and the round-trip test).
pub fn parse_jsonl(s: &str) -> Vec<Event> {
    s.lines().filter(|l| !l.trim().is_empty()).filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// The export zip: `events.jsonl` and `summary.md`.
pub fn export_zip(events: &[Event], include_text: bool) -> std::io::Result<Vec<u8>> {
    // Redacted again on the way out (§9C).
    let clean: Vec<Event> = events.iter().map(Event::cleaned).collect();
    let lines = jsonl(&clean, include_text);
    let md = summary(&clean, include_text);
    zip::write(&[("events.jsonl", lines.as_bytes()), ("summary.md", md.as_bytes())])
}

/// Imports events written elsewhere (Kotlin's queue, a crash file), one JSON per line.
/// Lines that don't parse are kept as an error event so nothing is lost silently.
pub fn import_lines(conn: &Connection, meta: &Meta, now_ms: i64, lines: &str) -> Result<usize> {
    let mut n = 0;
    for l in lines.lines().filter(|l| !l.trim().is_empty()) {
        let ev = match serde_json::from_str::<Event>(l) {
            Ok(e) => e,
            Err(e) => Event::new("app", "import", "error").error("bad_line", format!("{e}: {}", cut(l, 300))),
        };
        record(conn, &ev.stamp(meta, now_ms))?;
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod tests;
