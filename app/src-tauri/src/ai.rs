//! On-device model management (PLAN §9A.2): download on first use (resumable, SHA-256
//! checked), load into the runtime in the background, and pause or remove. Progress goes to
//! the UI as `model-progress` events. Nothing about the user is sent anywhere.

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use std::time::Instant;

use budget_ai::models::{self, CatalogEntry};
use budget_ai::runtime::{GenStats, ModelError, Request, RuntimeInfo, TextModel};
use budget_db::aimodels::{self, ModelRow};
use budget_db::diag::Event;
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use crate::{AppState, with_db};

pub(crate) fn models_dir<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("models"))
}

fn entry(key: &str) -> Result<&'static CatalogEntry, String> {
    models::entry(key).ok_or_else(|| "unknown model".to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelsView {
    rows: Vec<ModelRow>,
    loaded: Option<String>,
    note: String,
}

#[tauri::command]
pub(crate) fn models_view<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>) -> Result<ModelsView, String> {
    let dir = models_dir(&app)?;
    let downloading = state.downloading.lock().map_err(|_| "state poisoned")?.clone();
    let loaded = state.model.lock().ok().filter(|m| m.available()).map(|m| m.name().to_string());
    let rows = with_db(&state, |db| aimodels::rows(db.conn(), &|e| models::on_disk(&dir, e), downloading.as_deref()).map_err(|e| e.to_string()))?;
    let note = if cfg!(target_os = "android") {
        "Runs on the phone. Downloads over Wi-Fi are best: about 1 GB.".into()
    } else {
        "The model runs only in the Android build.".into()
    };
    Ok(ModelsView { rows, loaded, note })
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    key: String,
    progress_bp: i64,
    /// downloading | ready | paused | failed
    status: String,
    message: Option<String>,
}

#[tauri::command]
pub(crate) fn download_model<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>, key: String) -> Result<(), String> {
    let e = entry(&key)?;
    {
        let mut d = state.downloading.lock().map_err(|_| "state poisoned")?;
        if d.is_some() {
            return Err("A download is already running.".into());
        }
        *d = Some(key.clone());
    }
    state.cancel.store(false, Ordering::Relaxed);
    with_db(&state, |db| aimodels::set_status(db.conn(), e, "downloading", None).map_err(|e| e.to_string()))?;
    let resumed_from = std::fs::metadata(models_dir(&app)?.join(format!("{}.part", e.file))).map(|m| m.len()).unwrap_or(0);
    crate::diag::emit(Event::new("model_download", "start", "ok").model(e.key).data(json!({ "file": e.file, "size_bytes": e.size_bytes, "resumed_from": resumed_from })));
    let t0 = Instant::now();
    let dir = models_dir(&app)?;
    std::thread::spawn(move || {
        let st = app.state::<AppState>();
        let emit = |bp: i64, status: &str, message: Option<String>| {
            let _ = app.emit("model-progress", Progress { key: key.clone(), progress_bp: bp, status: status.into(), message });
        };
        let result = download_with(&dir, e, &st, &mut |done, total| {
            emit((done as u128 * 10_000 / total.max(1) as u128) as i64, "downloading", None);
        });
        if let Ok(mut d) = st.downloading.lock() {
            *d = None;
        }
        let ms = t0.elapsed().as_millis() as i64;
        let ev = |stage: &str, status: &str| Event::new("model_download", stage, status).model(e.key).ms(ms).data(json!({ "file": e.file, "size_bytes": e.size_bytes, "sha256": e.sha256 }));
        match &result {
            Ok(_) => crate::diag::emit(ev("done", "ok")),
            Err(models::DlError::Cancelled) => crate::diag::emit(ev("paused", "cancelled")),
            Err(err) => crate::diag::emit(ev("failed", if matches!(err, models::DlError::Checksum) { "validation_fail" } else { "error" }).error(dl_kind(err), err.to_string())),
        }
        match result {
            Ok(path) => {
                let p = path.to_string_lossy().to_string();
                let _ = with_db(&st, |db| aimodels::set_status(db.conn(), e, "ready", Some(&p)).map_err(|e| e.to_string()));
                emit(10_000, "ready", None);
                load_active(&app);
            }
            Err(models::DlError::Cancelled) => {
                let _ = with_db(&st, |db| aimodels::set_status(db.conn(), e, "absent", None).map_err(|e| e.to_string()));
                emit(-1, "paused", None);
            }
            Err(err) => {
                let _ = with_db(&st, |db| aimodels::set_status(db.conn(), e, "failed", None).map_err(|e| e.to_string()));
                emit(-1, "failed", Some(err.to_string()));
            }
        }
    });
    Ok(())
}

fn dl_kind(e: &models::DlError) -> &'static str {
    match e {
        models::DlError::Network(_) => "network",
        models::DlError::Io(_) => "io",
        models::DlError::Checksum => "checksum",
        models::DlError::Cancelled => "cancelled",
    }
}

fn download_with(dir: &std::path::Path, e: &CatalogEntry, st: &AppState, progress: &mut dyn FnMut(u64, u64)) -> Result<PathBuf, models::DlError> {
    // 5 tries, waiting 2, 4, 8, 16 s: a dropped connection resumes by itself.
    models::download_retrying(
        &models::Http,
        dir,
        e,
        &st.cancel,
        progress,
        5,
        &|n| std::thread::sleep(std::time::Duration::from_secs(1 << n)),
        &mut |n, err| crate::diag::emit(Event::new("model_download", "retry", "fallback").model(e.key).error(dl_kind(err), err.to_string()).data(json!({ "attempt": n }))),
    )
}

#[tauri::command]
pub(crate) fn pause_download(state: State<'_, AppState>) {
    state.cancel.store(true, Ordering::Relaxed);
}

#[tauri::command]
pub(crate) fn remove_model<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>, key: String) -> Result<(), String> {
    let e = entry(&key)?;
    if state.downloading.lock().map_err(|_| "state poisoned")?.as_deref() == Some(e.key) {
        return Err("Pause the download first.".into());
    }
    // Unload it if it's the one in memory.
    if let Ok(mut m) = state.model.lock() {
        if m.name() == e.key {
            *m = Box::new(budget_ai::runtime::NoModel);
        }
    }
    models::remove(&models_dir(&app)?, e).map_err(|e| e.to_string())?;
    with_db(&state, |db| aimodels::set_status(db.conn(), e, "absent", None).map_err(|e| e.to_string()))?;
    load_active(&app);
    Ok(())
}

#[tauri::command]
pub(crate) fn use_model<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>, key: String) -> Result<(), String> {
    let e = entry(&key)?;
    with_db(&state, |db| aimodels::choose(db.conn(), e.key).map_err(|e| e.to_string()))?;
    load_active(&app);
    Ok(())
}

/// Loads the chosen ready model in the background (a 1 GB file takes a moment to map). Until
/// it's loaded every feature keeps using its rules and templates.
pub(crate) fn load_active<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    std::thread::spawn(move || {
        let st = app.state::<AppState>();
        let Ok(Some((e, path))) = with_db(&st, |db| aimodels::active_text(db.conn()).map_err(|e| e.to_string())) else { return };
        if st.model.lock().map(|m| m.name() == e.key).unwrap_or(true) {
            return;
        }
        // Restored on another phone, the data can name a model that was never downloaded here.
        if !std::path::Path::new(&path).is_file() {
            let _ = with_db(&st, |db| aimodels::set_status(db.conn(), e, "absent", None).map_err(|e| e.to_string()));
            crate::diag::emit(Event::new("model", "load", "error").model(e.key).error("file_missing", "the chosen model isn't downloaded on this phone"));
            return;
        }
        let mem_before = crate::diag::mem();
        let t0 = Instant::now();
        let loaded = load(e, &path);
        let ms = t0.elapsed().as_millis() as i64;
        let mut data = json!({ "file": e.file, "quant": quant(e.file), "sha256": e.sha256, "size_bytes": e.size_bytes, "mem_before": mem_before, "mem_after": crate::diag::mem() });
        match &loaded {
            Ok(m) => {
                if let Some(r) = m.runtime() {
                    data["runtime"] = json!(runtime_text(&r));
                    data["threads"] = json!(r.threads);
                    data["n_ctx"] = json!(r.n_ctx);
                }
                crate::diag::emit(Event::new("model", "load", "ok").model(e.key).ms(ms).data(data));
            }
            Err(err) => crate::diag::emit(Event::new("model", "load", "error").model(e.key).ms(ms).error("load_failed", err.clone()).data(data)),
        }
        if let Ok(m) = loaded {
            if let Ok(mut slot) = st.model.lock() {
                *slot = Box::new(Logged { inner: m, entry: e });
            }
            // Coach lines get worded afresh by the new model.
            if let Ok(mut c) = st.coach_cache.lock() {
                *c = None;
            }
            let _ = app.emit("model-loaded", e.key);
        }
    });
}

#[cfg(target_os = "android")]
fn load(e: &CatalogEntry, path: &str) -> Result<Box<dyn TextModel>, String> {
    // The big cores; llama.cpp gets slower with the little ones in the mix.
    let threads = std::thread::available_parallelism().map(|n| (n.get() / 2).clamp(2, 4) as i32).unwrap_or(4);
    budget_ai::llama::LlamaText::load(std::path::Path::new(path), e.key, threads)
        .map(|m| Box::new(m) as Box<dyn TextModel>)
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "android"))]
fn load(_: &CatalogEntry, _: &str) -> Result<Box<dyn TextModel>, String> {
    Err("the model runs only in the Android build".into())
}

/// "Q4_K_M" from "LFM3-1.7B-Q4_K_M.gguf".
fn quant(file: &str) -> String {
    let stem = file.trim_end_matches(".gguf");
    stem.rsplit('-').next().unwrap_or(stem).to_string()
}

fn runtime_text(r: &RuntimeInfo) -> String {
    format!("{}, {}, {} threads, ctx {}", r.engine, r.backend, r.threads, r.n_ctx)
}

/// The loaded model, with every generation logged (PLAN §9C): tokens, time to first token,
/// prefill and decode speed, memory before and after, the prompt and the raw output.
struct Logged {
    inner: Box<dyn TextModel>,
    entry: &'static CatalogEntry,
}

impl TextModel for Logged {
    fn name(&self) -> &str {
        self.inner.name()
    }
    fn available(&self) -> bool {
        self.inner.available()
    }
    fn last_stats(&self) -> Option<GenStats> {
        self.inner.last_stats()
    }
    fn runtime(&self) -> Option<RuntimeInfo> {
        self.inner.runtime()
    }
    fn complete(&mut self, req: &Request<'_>, on_token: &mut dyn FnMut(&str)) -> Result<String, ModelError> {
        let mem_before = crate::diag::mem();
        let t0 = Instant::now();
        let mut first: Option<u64> = None;
        let r = self.inner.complete(req, &mut |t: &str| {
            if first.is_none() {
                first = Some(t0.elapsed().as_millis() as u64);
            }
            on_token(t)
        });
        let total = t0.elapsed().as_millis() as i64;
        let st = self.inner.last_stats().unwrap_or_default();
        let data = json!({
            "file": self.entry.file,
            "quant": quant(self.entry.file),
            "sha256": self.entry.sha256,
            "runtime": self.inner.runtime().map(|r| runtime_text(&r)),
            "json_schema": req.json_schema.is_some(),
            "max_tokens": req.max_tokens,
            "max_ms": req.max_ms,
            "prompt_tokens": st.prompt_tokens,
            "output_tokens": st.output_tokens,
            "ttft_ms": if st.ttft_ms > 0 { st.ttft_ms } else { first.unwrap_or(0) },
            "prefill_ms": st.prefill_ms,
            "decode_ms": st.decode_ms,
            "prefill_tps": st.prefill_tps(),
            "decode_tps": st.decode_tps(),
            "mem_before": mem_before,
            "mem_after": crate::diag::mem(),
        });
        let text = json!({ "system_chars": req.system.len(), "prompt": req.prompt, "output": r.as_ref().ok() });
        let status = match &r {
            Ok(_) => "ok",
            Err(ModelError::Timeout) => "timeout",
            Err(_) => "error",
        };
        let mut ev = Event::new(crate::diag::feature(), "generate", status).model(self.inner.name()).ms(total).data(data).text(text);
        if let Err(e) = &r {
            let kind = match e {
                ModelError::Unavailable => "unavailable",
                ModelError::Failed(m) if m.contains("prompt too long") => "prompt_too_long",
                ModelError::Failed(_) => "failed",
                ModelError::Timeout => "timeout",
            };
            ev = ev.error(kind, e.to_string());
        }
        crate::diag::emit(ev);
        r
    }
}
