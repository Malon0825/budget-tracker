//! Downloaded models and the AI log (PLAN §9A.6). `ai_models.name` holds the catalog key.
//! Every assistant turn is kept in `ai_extractions` to tune prompts and parsers later.

use budget_ai::models::{CATALOG, CatalogEntry};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::error::Result;
use crate::repo::{get_setting, set_setting};

const ACTIVE: &str = "ai_text_model";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRow {
    pub key: String,
    pub name: String,
    /// `text` (chat and coach; one is "in use") or `vision` (receipt reader, used only for scans).
    pub role: String,
    pub size_text: String,
    /// absent | downloading | paused | ready | failed
    pub status: String,
    /// Downloaded share in basis points.
    pub progress_bp: i64,
    pub active: bool,
}

pub fn size_text(bytes: u64) -> String {
    // Tenths of a GB, rounded, in integers.
    let tenths = (bytes * 10 + 500_000_000) / 1_000_000_000;
    format!("{}.{} GB", tenths / 10, tenths % 10)
}

pub fn status(conn: &Connection, key: &str) -> Result<Option<(String, Option<String>)>> {
    Ok(conn
        .query_row("SELECT status, file_path FROM ai_models WHERE name = ?1", [key], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?)
}

pub fn set_status(conn: &Connection, e: &CatalogEntry, status: &str, file_path: Option<&str>) -> Result<()> {
    let n = conn.execute("UPDATE ai_models SET status = ?1, file_path = ?2 WHERE name = ?3", params![status, file_path, e.key])?;
    if n == 0 {
        conn.execute(
            "INSERT INTO ai_models (role, name, file_path, sha256, size_bytes, status) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![e.role, e.key, file_path, e.sha256, e.size_bytes as i64, status],
        )?;
    }
    Ok(())
}

/// The text model to load: the chosen one if it is ready, else any ready one.
pub fn active_text(conn: &Connection) -> Result<Option<(&'static CatalogEntry, String)>> {
    let chosen = get_setting(conn, ACTIVE)?;
    let mut ready: Vec<(&'static CatalogEntry, String)> = Vec::new();
    for e in CATALOG.iter().filter(|e| e.role == "text") {
        if let Some((s, Some(p))) = status(conn, e.key)? {
            if s == "ready" {
                ready.push((e, p));
            }
        }
    }
    Ok(match chosen {
        Some(k) => ready.iter().find(|(e, _)| e.key == k).cloned().or_else(|| ready.first().cloned()),
        None => ready.first().cloned(),
    })
}

pub fn choose(conn: &Connection, key: &str) -> Result<()> {
    set_setting(conn, ACTIVE, key)
}

/// The catalog with what's on disk (`on_disk` bytes per key) and what's downloading.
pub fn rows(conn: &Connection, on_disk: &dyn Fn(&CatalogEntry) -> u64, downloading: Option<&str>) -> Result<Vec<ModelRow>> {
    let active = active_text(conn)?.map(|(e, _)| e.key);
    CATALOG
        .iter()
        .map(|e| {
            let st = status(conn, e.key)?.map(|(s, _)| s).unwrap_or_else(|| "absent".into());
            let have = on_disk(e);
            let status = if downloading == Some(e.key) {
                "downloading".to_string()
            } else if st == "ready" && have == e.size_bytes {
                "ready".into()
            } else if have > 0 {
                "paused".into()
            } else if st == "failed" {
                "failed".into()
            } else {
                "absent".into()
            };
            Ok(ModelRow {
                key: e.key.into(),
                name: e.name.into(),
                role: e.role.into(),
                size_text: size_text(e.size_bytes),
                progress_bp: (have.min(e.size_bytes) as u128 * 10_000 / e.size_bytes.max(1) as u128) as i64,
                active: active == Some(e.key) && status == "ready",
                status,
            })
        })
        .collect()
}

/// Logs one assistant turn (§9A.5 "every turn is saved").
#[allow(clippy::too_many_arguments)]
pub fn log_turn(conn: &Connection, now: DateTime<Utc>, source: &str, model: &str, question: &str, tool: &str, reply: &str, by_model: bool, guarded: bool) -> Result<()> {
    let out = serde_json::json!({ "question": question, "tool": tool, "by_model": by_model, "guarded": guarded }).to_string();
    let fin = serde_json::json!({ "reply": reply }).to_string();
    conn.execute(
        "INSERT INTO ai_extractions (source, model_name, model_output_json, final_record_json, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![source, model, out, fin, now.timestamp()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Db, DbKey};

    #[test]
    fn model_rows_and_choice() {
        let db = Db::open_in_memory(&DbKey::from_bytes([6; 32])).unwrap();
        let c = db.conn();
        assert_eq!(size_text(1_099_627_808), "1.1 GB");
        assert_eq!(size_text(1_280_835_840), "1.3 GB");
        // The first text model is the default (Qwen3.5-2B since the M6 bake-off).
        let first = &CATALOG[0];
        let second = &CATALOG[1];
        assert_eq!((first.key, second.key), ("qwen3.5-2b-q4km", "lfm3-1.7b-q4km"));
        let none = |_: &CatalogEntry| 0u64;
        assert!(rows(c, &none, None).unwrap().iter().all(|r| r.status == "absent"));
        // Half downloaded, then paused.
        let half = |e: &CatalogEntry| if e.key == first.key { e.size_bytes / 2 } else { 0 };
        let r = rows(c, &half, None).unwrap();
        assert_eq!((r[0].status.as_str(), r[0].progress_bp), ("paused", 5_000));
        assert_eq!(rows(c, &half, Some(first.key)).unwrap()[0].status, "downloading");
        // Both ready: the first is used until the other is chosen.
        set_status(c, first, "ready", Some("/m/first.gguf")).unwrap();
        set_status(c, second, "ready", Some("/m/second.gguf")).unwrap();
        assert_eq!(active_text(c).unwrap().unwrap().0.key, first.key);
        choose(c, second.key).unwrap();
        let full = |e: &CatalogEntry| e.size_bytes;
        let r = rows(c, &full, None).unwrap();
        assert!(!r[0].active && r[1].active);
        // The receipt reader is listed for download but never becomes the chat model.
        let vl = CATALOG.iter().find(|e| e.role == "vision").unwrap();
        set_status(c, vl, "ready", Some("/m/vl.gguf")).unwrap();
        choose(c, vl.key).unwrap();
        assert_eq!(active_text(c).unwrap().unwrap().0.key, first.key);
        assert!(rows(c, &full, None).unwrap().iter().filter(|r| r.role == "vision").all(|r| !r.active));
        // Removed from disk: no longer ready even though the row says so.
        assert_eq!(rows(c, &none, None).unwrap()[1].status, "absent");
        log_turn(c, Utc::now(), "text", "none", "gas?", "spend_total", "₱300.", false, false).unwrap();
    }
}
