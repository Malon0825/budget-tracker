//! Backup, restore and CSV files (PLAN §9, §10 Phase 3). The user picks where a file goes and
//! which one to open in Android's own file screen (`FilesPlugin`); the app only ever sees a
//! copy in its private cache, removed after use. Nothing is uploaded.

use std::path::{Path, PathBuf};

use budget_db::diag::Event;
use budget_db::{Db, DbKey, backup, csvio, reports};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Manager, Runtime, State, plugin::{Builder, TauriPlugin}};

use crate::{AppState, with_db};

#[cfg(target_os = "android")]
pub struct FilesHandle<R: Runtime>(pub tauri::plugin::PluginHandle<R>);

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("files")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            {
                let handle = _api.register_android_plugin("dev.budgettracker.app", "FilesPlugin")?;
                _app.manage(FilesHandle(handle));
            }
            Ok(())
        })
        .build()
}

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
struct Picked {
    #[serde(default)]
    cancelled: bool,
    #[serde(default)]
    name: String,
}

async fn save_as(app: &AppHandle, path: &Path, name: &str, mime: &str) -> Result<Picked, String> {
    #[cfg(target_os = "android")]
    {
        let h = app.state::<FilesHandle<tauri::Wry>>();
        h.0.run_mobile_plugin_async("save", json!({ "path": path.to_string_lossy(), "name": name, "mime": mime })).await.map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, path, name, mime);
        Err("Files are saved only in the Android app.".into())
    }
}

async fn open_into(app: &AppHandle, path: &Path, max_bytes: u64) -> Result<Picked, String> {
    #[cfg(target_os = "android")]
    {
        let h = app.state::<FilesHandle<tauri::Wry>>();
        h.0.run_mobile_plugin_async("open", json!({ "path": path.to_string_lossy(), "maxBytes": max_bytes })).await.map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, path, max_bytes);
        Err("Files are opened only in the Android app.".into())
    }
}

/// A private scratch folder in the cache.
fn work(app: &AppHandle) -> Result<PathBuf, String> {
    let d = app.path().app_cache_dir().map_err(|e| e.to_string())?.join("files");
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d)
}

fn err(feature: &'static str, stage: &str, e: String) -> String {
    crate::diag::emit(Event::new(feature, stage, "error").error("file", e.clone()));
    e
}

fn stamp(state: &State<'_, AppState>) -> Result<String, String> {
    with_db(state, |db| Ok(crate::now(db).with_timezone(&budget_core::time::manila()).format("%Y-%m-%d").to_string()))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDone {
    saved: bool,
    name: String,
    detail: String,
}

/// Makes the encrypted backup, then asks where to keep it.
#[tauri::command]
pub async fn backup_create(app: AppHandle, state: State<'_, AppState>, password: String) -> Result<FileDone, String> {
    budget_db::diag::register_secret(&password);
    let t0 = std::time::Instant::now();
    let path = work(&app)?.join("backup.budget");
    let made = with_db(&state, |db| {
        let f = backup::create(db.conn(), &path, &password).map_err(|e| e.to_string())?;
        Ok((f, backup::contents(db.conn()).map_err(|e| e.to_string())?))
    });
    let (print, what) = made.map_err(|e| err("backup", "create", e))?;
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let name = format!("budget-tracker-{}.budget", stamp(&state)?);
    let r = save_as(&app, &path, &name, "application/octet-stream").await;
    let _ = std::fs::remove_file(&path);
    let p = r.map_err(|e| err("backup", "save", e))?;
    if !p.cancelled {
        with_db(&state, |db| budget_db::repo::set_setting(db.conn(), "last_backup", &chrono::Utc::now().timestamp().to_string()).map_err(|e| e.to_string()))?;
    }
    crate::diag::emit(
        Event::new("backup", "create", if p.cancelled { "cancelled" } else { "ok" })
            .ms(t0.elapsed().as_millis() as i64)
            .data(json!({ "rows": print.rows, "crc": print.crc, "bytes": size })),
    );
    Ok(FileDone { saved: !p.cancelled, name: p.name, detail: format!("{} transactions, {}", what.transactions, what.range_text) })
}

/// When the last backup was saved, for the reminder on the screen.
#[tauri::command]
pub fn backup_status(state: State<'_, AppState>) -> Result<String, String> {
    with_db(&state, |db| {
        let last = budget_db::repo::get_setting(db.conn(), "last_backup").map_err(|e| e.to_string())?.and_then(|v| v.parse::<i64>().ok());
        Ok(match last.and_then(budget_core::time::local_date_unix) {
            None => "No backup yet. This phone has the only copy.".into(),
            Some(d) => match (budget_core::time::local_date(chrono::Utc::now()) - d).num_days() {
                0 => "Last backup: today".into(),
                1 => "Last backup: yesterday".into(),
                n => format!("Last backup: {n} days ago"),
            },
        })
    })
}

/// Opens a file and keeps a private copy to check. Returns its name, or nothing if cancelled.
#[tauri::command]
pub async fn backup_pick(app: AppHandle) -> Result<Option<String>, String> {
    let p = open_into(&app, &work(&app)?.join("restore.budget"), 512 << 20).await.map_err(|e| err("backup", "open", e))?;
    Ok((!p.cancelled).then_some(p.name))
}

#[tauri::command]
pub async fn backup_inspect(app: AppHandle, password: String) -> Result<backup::Contents, String> {
    budget_db::diag::register_secret(&password);
    backup::inspect(&work(&app)?.join("restore.budget"), &password).map_err(|e| err("backup", "inspect", e.to_string()))
}

/// Replaces everything in the app with the picked backup. The live data is touched only
/// after the new copy is complete and checked.
#[tauri::command]
pub async fn backup_restore(app: AppHandle, state: State<'_, AppState>, password: String) -> Result<String, String> {
    budget_db::diag::register_secret(&password);
    let t0 = std::time::Instant::now();
    let hex = crate::secure::db_key_hex(&app).await?;
    budget_db::diag::register_secret(&hex);
    let key = DbKey::from_hex(&hex).map_err(|e| e.to_string())?;
    drop(hex);
    let file = work(&app)?.join("restore.budget");
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let (live, staged) = (dir.join("budget.db"), dir.join("restore-staged.db"));
    let print = backup::stage(&file, &password, &staged, &key).map_err(|e| err("backup", "restore", e.to_string()))?;
    let what = {
        let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
        // Closed before its file moves.
        drop(slot.take());
        let swapped = backup::swap_in(&staged, &live, &key);
        let (db, failed) = match swapped {
            Ok(db) => (db, None),
            Err(e) => (Db::open(&live, &key).map_err(|e| e.to_string())?, Some(e.to_string())),
        };
        let what = backup::contents(db.conn()).map_err(|e| e.to_string());
        *slot = Some(db);
        match failed {
            Some(e) => Err(e),
            None => what,
        }
    }
    .map_err(|e| err("backup", "restore", e))?;
    let _ = std::fs::remove_file(&file);
    // Anything remembered from the old data goes.
    if let Ok(mut h) = state.history.lock() {
        h.clear();
    }
    if let Ok(mut d) = state.drafts.lock() {
        d.clear();
    }
    if let Ok(mut a) = state.asked.lock() {
        *a = None;
    }
    if let Ok(mut c) = state.coach_cache.lock() {
        *c = None;
    }
    crate::ai::load_active(&app);
    crate::diag::emit(Event::new("backup", "restore", "ok").ms(t0.elapsed().as_millis() as i64).data(json!({ "rows": print.rows, "crc": print.crc })));
    Ok(format!("{} transactions, {}", what.transactions, what.range_text))
}

/// `transactions`, or a year's summary.
#[tauri::command]
pub async fn csv_export(app: AppHandle, state: State<'_, AppState>, year: Option<i32>) -> Result<FileDone, String> {
    let (text, name, detail) = with_db(&state, |db| match year {
        Some(y) => Ok((csvio::annual_csv(db.conn(), y).map_err(|e| e.to_string())?, format!("budget-summary-{y}.csv"), format!("Summary of {y}"))),
        None => {
            let (t, n) = csvio::export_transactions(db.conn()).map_err(|e| e.to_string())?;
            Ok((t, String::new(), format!("{n} transactions")))
        }
    })?;
    let name = if name.is_empty() { format!("budget-transactions-{}.csv", stamp(&state)?) } else { name };
    let path = work(&app)?.join("export.csv");
    std::fs::write(&path, &text).map_err(|e| err("backup", "csv_export", e.to_string()))?;
    let r = save_as(&app, &path, &name, "text/csv").await;
    let _ = std::fs::remove_file(&path);
    let p = r.map_err(|e| err("backup", "csv_export", e))?;
    crate::diag::emit(Event::new("backup", "csv_export", if p.cancelled { "cancelled" } else { "ok" }).data(json!({ "bytes": text.len(), "annual": year.is_some() })));
    Ok(FileDone { saved: !p.cancelled, name: p.name, detail })
}

/// UTF-8, or the single-byte Western text older bank exports use.
fn decode(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| e.into_bytes().iter().map(|b| *b as char).collect())
}

/// Opens a statement and keeps its text in memory until it's imported or replaced.
#[tauri::command]
pub async fn csv_pick(app: AppHandle, state: State<'_, AppState>) -> Result<Option<String>, String> {
    let path = work(&app)?.join("import.csv");
    let p = open_into(&app, &path, 5 << 20).await.map_err(|e| err("backup", "csv_open", e))?;
    if p.cancelled {
        return Ok(None);
    }
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&path);
    if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"%PDF") {
        return Err("That's an Excel or PDF file. Save the statement as CSV first.".into());
    }
    *state.import.lock().map_err(|_| "state poisoned")? = Some(decode(bytes));
    Ok(Some(p.name))
}

fn import_text(state: &State<'_, AppState>) -> Result<String, String> {
    state.import.lock().map_err(|_| "state poisoned")?.clone().ok_or_else(|| "Open the file again.".into())
}

#[tauri::command]
pub fn csv_preview(state: State<'_, AppState>, account_id: Option<i64>, flip: bool) -> Result<csvio::ImportView, String> {
    let text = import_text(&state)?;
    with_db(&state, |db| csvio::preview(db.conn(), &text, account_id, flip).map_err(|e| e.to_string()))
}

#[tauri::command]
pub fn csv_import(state: State<'_, AppState>, account_id: i64, flip: bool, choices: Vec<csvio::ImportChoice>) -> Result<usize, String> {
    let text = import_text(&state)?;
    let r = {
        let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
        let db = slot.as_mut().ok_or("database not open")?;
        csvio::import(db.conn_mut(), &text, account_id, flip, &choices).map_err(|e| e.to_string())
    };
    let n = r.map_err(|e| err("backup", "csv_import", e))?;
    *state.import.lock().map_err(|_| "state poisoned")? = None;
    crate::diag::emit(Event::new("backup", "csv_import", "ok").data(json!({ "saved": n })));
    Ok(n)
}

#[tauri::command]
pub fn reports_view(state: State<'_, AppState>) -> Result<reports::ReportsView, String> {
    with_db(&state, |db| reports::view(db.conn(), crate::now(db)).map_err(|e| e.to_string()))
}

#[tauri::command]
pub fn payoff_view(state: State<'_, AppState>, extra_text: String) -> Result<Option<reports::PayoffView>, String> {
    with_db(&state, |db| reports::payoff(db.conn(), crate::now(db), &extra_text).map_err(|e| e.to_string()))
}

#[tauri::command]
pub fn annual_view(state: State<'_, AppState>, year: Option<i32>) -> Result<csvio::Annual, String> {
    with_db(&state, |db| csvio::annual(db.conn(), crate::now(db), year).map_err(|e| e.to_string()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn old_bank_encodings_are_read() {
        assert_eq!(super::decode("₱ Niño".as_bytes().to_vec()), "₱ Niño");
        assert_eq!(super::decode(vec![b'N', b'i', 0xf1, b'o']), "Niño");
    }
}
