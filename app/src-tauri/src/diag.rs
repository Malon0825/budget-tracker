//! Diagnostics log, app side (PLAN §9C). Every layer calls [`emit`]: it only sends the event
//! to a background writer, so logging never blocks the UI and never fails the action it logs.
//! The writer stores events once the encrypted database is open, imports what Kotlin queued
//! (crashes, ANRs, plugin events) and Rust panics written to a file, and prunes to 30 days /
//! ~50 MB once per session. Export builds the zip the owner shares from Settings → Diagnostics.

use std::cell::Cell;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use budget_db::diag::{self, Event, Filter, Meta};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager, Runtime, State, plugin::{Builder, TauriPlugin}};

use crate::AppState;

#[cfg(target_os = "android")]
pub struct DiagHandle<R: Runtime>(pub tauri::plugin::PluginHandle<R>);

enum Msg {
    Event(Event),
    /// Kotlin's queue or a crash file may have something.
    Import,
    Flush(Sender<()>),
}

struct Logger {
    tx: Sender<Msg>,
    meta: Meta,
    /// Where Rust panics are written before the process may die.
    crash_file: OnceLock<PathBuf>,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn meta() -> Meta {
    Meta {
        session: format!("{:x}-{:x}", now_ms(), std::process::id()),
        app_version: env!("CARGO_PKG_VERSION").into(),
        git_commit: option_env!("GIT_COMMIT").unwrap_or("unknown").into(),
        build: if cfg!(debug_assertions) { "debug" } else { "release" }.into(),
    }
}

/// Logs an event. Cheap and infallible.
pub fn emit(ev: Event) {
    if let Some(l) = LOGGER.get() {
        let _ = l.tx.send(Msg::Event(ev.stamp(&l.meta, now_ms())));
    }
}

/// Asks the writer to import Kotlin's queue and crash files soon.
pub fn import_soon() {
    if let Some(l) = LOGGER.get() {
        let _ = l.tx.send(Msg::Import);
    }
}

/// Waits (up to 3 s) until everything sent so far is stored.
fn flush() {
    if let Some(l) = LOGGER.get() {
        let (tx, rx) = mpsc::channel();
        if l.tx.send(Msg::Flush(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(3));
        }
    }
}

thread_local! {
    static FEATURE: Cell<&'static str> = const { Cell::new("app") };
}

/// The feature a model call on this thread belongs to (chat, coach, …), for the model's
/// own events. Restored when the guard drops.
pub struct Scope(&'static str);

pub fn scope(feature: &'static str) -> Scope {
    Scope(FEATURE.with(|f| f.replace(feature)))
}

impl Drop for Scope {
    fn drop(&mut self) {
        FEATURE.with(|f| f.set(self.0));
    }
}

pub fn feature() -> &'static str {
    FEATURE.with(|f| f.get())
}

/// Process memory (PSS) and the phone's available RAM, in kB, read from /proc (Android and
/// Linux; empty elsewhere).
pub fn mem() -> Value {
    let field = |file: &str, name: &str| -> Option<i64> {
        let s = std::fs::read_to_string(file).ok()?;
        let line = s.lines().find(|l| l.starts_with(name))?;
        line.split_whitespace().nth(1)?.parse().ok()
    };
    json!({
        "pss_kb": field("/proc/self/smaps_rollup", "Pss:"),
        "avail_kb": field("/proc/meminfo", "MemAvailable:"),
    })
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("diag")
        .setup(|app, _api| {
            #[cfg(target_os = "android")]
            {
                let handle = _api.register_android_plugin("dev.budgettracker.app", "DiagPlugin")?;
                app.manage(DiagHandle(handle));
            }
            let (tx, rx) = mpsc::channel();
            let logger = Logger { tx, meta: meta(), crash_file: OnceLock::new() };
            if let Ok(dir) = app.path().app_data_dir() {
                let _ = std::fs::create_dir_all(dir.join("diag"));
                let _ = logger.crash_file.set(dir.join("diag").join("rust-crash.jsonl"));
            }
            if LOGGER.set(logger).is_ok() {
                install_panic_hook();
                let handle = app.clone();
                std::thread::Builder::new().name("diag".into()).spawn(move || writer(handle, rx))?;
                let handle = app.clone();
                // Device info once per session (§9C), from Kotlin on the phone.
                std::thread::spawn(move || {
                    let info = device_info(&handle);
                    emit(Event::new("app", "device_info", "ok").data(info));
                    emit(Event::new("app", "session_start", "ok"));
                });
            }
            Ok(())
        })
        .build()
}

fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".into());
        let at = info.location().map(|l| format!(" at {}:{}", l.file(), l.line())).unwrap_or_default();
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        if let Some(l) = LOGGER.get() {
            // Written to a file first: release builds abort on panic, so the writer thread
            // may never run again. The file is imported on the next launch (or right away).
            let ev = Event::new("app", "panic", "error")
                .error("rust_panic", format!("{msg}{at} (thread {thread})"))
                .backtrace(bt)
                .stamp(&l.meta, now_ms());
            if let (Some(path), Ok(line)) = (l.crash_file.get(), serde_json::to_string(&ev)) {
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                    let _ = writeln!(f, "{line}");
                }
            }
            let _ = l.tx.send(Msg::Import);
        }
        prev(info);
    }));
}

fn writer<R: Runtime>(app: AppHandle<R>, rx: Receiver<Msg>) {
    let mut buf: Vec<Event> = Vec::new();
    let mut import_due = true;
    let mut pruned = false;
    loop {
        let mut acks = Vec::new();
        let take = |m: Msg, buf: &mut Vec<Event>, import_due: &mut bool, acks: &mut Vec<Sender<()>>| match m {
            Msg::Event(e) => {
                buf.push(e);
                // Before the database opens, keep the newest 2,000.
                if buf.len() > 2_000 {
                    buf.drain(..500);
                }
            }
            Msg::Import => *import_due = true,
            Msg::Flush(a) => acks.push(a),
        };
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(m) => take(m, &mut buf, &mut import_due, &mut acks),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        while let Ok(m) = rx.try_recv() {
            take(m, &mut buf, &mut import_due, &mut acks);
        }
        let st = app.state::<AppState>();
        let open = st.db.lock().map(|d| d.is_some()).unwrap_or(false);
        if open && (!buf.is_empty() || import_due || !pruned) {
            // Kotlin's queue is read outside the database lock (it's a plugin call).
            let lines = if import_due { pending_lines(&app) } else { String::new() };
            if let Ok(slot) = st.db.lock() {
                if let Some(db) = slot.as_ref() {
                    let c = db.conn();
                    let _ = c.execute_batch("BEGIN");
                    for e in buf.drain(..) {
                        let _ = diag::record(c, &e);
                    }
                    if import_due {
                        if let Some(l) = LOGGER.get() {
                            let _ = diag::import_lines(c, &l.meta, now_ms(), &lines);
                        }
                        import_due = false;
                    }
                    if !pruned {
                        let _ = diag::prune(c, now_ms());
                        pruned = true;
                    }
                    let _ = c.execute_batch("COMMIT");
                }
            }
        }
        for a in acks {
            let _ = a.send(());
        }
    }
}

/// Rust's crash file and Kotlin's queue (crashes, ANRs, plugin events), taken once.
fn pending_lines<R: Runtime>(app: &AppHandle<R>) -> String {
    let mut out = String::new();
    if let Some(path) = LOGGER.get().and_then(|l| l.crash_file.get()) {
        let taking = path.with_extension("importing");
        if std::fs::rename(path, &taking).is_ok() {
            out.push_str(&std::fs::read_to_string(&taking).unwrap_or_default());
            let _ = std::fs::remove_file(&taking);
        }
    }
    #[cfg(target_os = "android")]
    {
        #[derive(Deserialize)]
        struct Lines {
            lines: String,
        }
        if let Some(h) = app.try_state::<DiagHandle<R>>() {
            if let Ok(l) = h.0.run_mobile_plugin::<Lines>("drainEvents", ()) {
                out.push('\n');
                out.push_str(&l.lines);
            }
        }
    }
    #[cfg(not(target_os = "android"))]
    let _ = app;
    out
}

fn device_info<R: Runtime>(app: &AppHandle<R>) -> Value {
    #[cfg(target_os = "android")]
    {
        if let Some(h) = app.try_state::<DiagHandle<R>>() {
            if let Ok(v) = h.0.run_mobile_plugin::<Value>("deviceInfo", ()) {
                if let Some(dir) = v.get("debugDir").and_then(Value::as_str) {
                    let _ = DEBUG_DIR.set(PathBuf::from(dir));
                }
                return v;
            }
        }
        json!({ "error": "device info unavailable" })
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        json!({ "os": std::env::consts::OS, "arch": std::env::consts::ARCH, "cpus": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0) })
    }
}

/// Debug builds also leave the export where `adb pull` reaches it (the app's external files).
static DEBUG_DIR: OnceLock<PathBuf> = OnceLock::new();

// ---- Commands --------------------------------------------------------------------------

/// An event from the frontend (console errors, unhandled rejections, failed commands,
/// corrections).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiEvent {
    feature: String,
    stage: String,
    status: String,
    message: Option<String>,
    error_kind: Option<String>,
    backtrace: Option<String>,
    duration_ms: Option<i64>,
    data: Option<Value>,
    text: Option<Value>,
}

#[tauri::command]
pub fn diag_log(event: UiEvent) {
    let mut e = Event::new(&event.feature, &event.stage, &event.status);
    e.message = event.message;
    e.error_kind = event.error_kind;
    e.backtrace = event.backtrace;
    e.duration_ms = event.duration_ms;
    e.data = event.data;
    e.text = event.text;
    emit(e);
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagView {
    rows: Vec<diag::Row>,
    facets: diag::Facets,
}

#[tauri::command]
pub fn diag_view(state: State<'_, AppState>, filter: Option<Filter>) -> Result<DiagView, String> {
    import_soon();
    flush();
    crate::with_db(&state, |db| {
        let c = db.conn();
        Ok(DiagView {
            rows: diag::list(c, &filter.unwrap_or_default()).map_err(|e| e.to_string())?,
            facets: diag::facets(c).map_err(|e| e.to_string())?,
        })
    })
}

#[tauri::command]
pub fn diag_clear(state: State<'_, AppState>) -> Result<usize, String> {
    flush();
    let n = crate::with_db(&state, |db| diag::clear(db.conn()).map_err(|e| e.to_string()))?;
    emit(Event::new("app", "diag_clear", "ok").data(json!({ "removed": n })));
    Ok(n)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exported {
    file: String,
    bytes: usize,
    events: usize,
    /// Debug builds: the copy `adb pull` can reach.
    debug_copy: Option<String>,
    shared: bool,
}

/// Builds the zip (events.jsonl + summary.md). `share`: open the share sheet with it. Nothing
/// is ever sent by the app itself (§9C, no server).
#[tauri::command]
pub async fn diag_export<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>, include_text: bool, share: bool) -> Result<Exported, String> {
    import_soon();
    flush();
    let events = crate::with_db(&state, |db| diag::all(db.conn()).map_err(|e| e.to_string()))?;
    let zip = diag::export_zip(&events, include_text).map_err(|e| e.to_string())?;
    // Named in Manila time, the owner's clock.
    let stamp = (chrono::Utc::now() + chrono::Duration::hours(8)).format("%Y%m%d-%H%M");
    let name = format!("budget-diagnostics-{stamp}.zip");
    let dir = app.path().app_cache_dir().map_err(|e| e.to_string())?.join("diag");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Only the newest export is kept in the cache.
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for f in rd.flatten() {
            let _ = std::fs::remove_file(f.path());
        }
    }
    let path = dir.join(&name);
    std::fs::write(&path, &zip).map_err(|e| e.to_string())?;
    let debug_copy = if cfg!(debug_assertions) {
        DEBUG_DIR.get().and_then(|d| {
            let _ = std::fs::create_dir_all(d);
            let p = d.join("budget-diagnostics-latest.zip");
            std::fs::write(&p, &zip).ok().map(|_| p.to_string_lossy().to_string())
        })
    } else {
        None
    };
    #[allow(unused_mut)]
    let mut shared = false;
    if share {
        #[cfg(target_os = "android")]
        {
            #[derive(Serialize)]
            struct Args {
                path: String,
            }
            let h = app.state::<DiagHandle<R>>();
            let _: Value = h.0.run_mobile_plugin_async("share", Args { path: path.to_string_lossy().to_string() }).await.map_err(|e| e.to_string())?;
            shared = true;
        }
    }
    emit(Event::new("app", "diag_export", "ok").data(json!({ "events": events.len(), "bytes": zip.len(), "include_text": include_text, "shared": shared })));
    Ok(Exported { file: path.to_string_lossy().to_string(), bytes: zip.len(), events: events.len(), debug_copy, shared })
}

/// Debug builds only: makes a failure on purpose so a test can check that it reaches the
/// log ("panic": a Rust panic on a worker thread; "kotlin": an uncaught Kotlin exception on a
/// background thread, which ends the app and is imported on the next launch).
#[tauri::command]
pub fn diag_selftest<R: Runtime>(app: AppHandle<R>, kind: String) -> Result<(), String> {
    if !cfg!(debug_assertions) {
        return Err("debug builds only".into());
    }
    match kind.as_str() {
        "panic" => {
            let _ = std::thread::Builder::new().name("diag-selftest".into()).spawn(|| panic!("diagnostics self-test panic"));
            Ok(())
        }
        "kotlin" => {
            #[cfg(target_os = "android")]
            {
                let h = app.state::<DiagHandle<R>>();
                let _: Value = h.0.run_mobile_plugin("selftestCrash", ()).map_err(|e| e.to_string())?;
            }
            #[cfg(not(target_os = "android"))]
            let _ = app;
            Ok(())
        }
        _ => Err("unknown self-test".into()),
    }
}
