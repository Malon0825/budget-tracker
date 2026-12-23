//! Receipt scanning (PLAN §9A.3): the Kotlin `ScannerPlugin` (ML Kit Document Scanner +
//! Text Recognition v2) returns line boxes and the page image; the boxes become rows, the
//! vision chain reads the image when a check fails (LFM3-VL-2B, then Qwen3.5-2B, each loaded
//! for the scan and dropped after it) under the number rule, and the confirm screen gets the draft. Every
//! step goes to the diagnostics log. Nothing is saved here.

use budget_ai::receipt::{Reading, StepStatus, Strategy};
use budget_ai::runtime::{GenStats, ModelError, VisionModel, VisionRequest};
use budget_core::receipt::OcrBox;
use budget_db::diag::Event;
use budget_db::receipts::DraftView;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Runtime, State, plugin::{Builder, TauriPlugin}};
#[cfg(target_os = "android")]
use tauri::Manager;

use crate::AppState;

#[cfg(target_os = "android")]
pub struct ScannerHandle<R: Runtime>(pub tauri::plugin::PluginHandle<R>);

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("scanner")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            {
                let handle = _api.register_android_plugin("dev.budgettracker.app", "ScannerPlugin")?;
                _app.manage(ScannerHandle(handle));
            }
            Ok(())
        })
        .build()
}

#[derive(Debug, Deserialize)]
struct BoxIn {
    text: String,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    #[serde(default)]
    conf: f32,
}

#[derive(Debug, Default, Deserialize)]
struct ScanOut {
    #[serde(default)]
    cancelled: bool,
    #[serde(default)]
    boxes: Vec<BoxIn>,
    image: Option<String>,
    #[serde(default)]
    ms: i64,
    /// How far the text leans, in degrees (clockwise).
    #[serde(default)]
    angle: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanView {
    pub cancelled: bool,
    /// The rows, one per line (kept with the saved receipt, and editable as text).
    pub text: String,
    pub draft: Option<DraftView>,
    /// "rules" or the model whose figures were accepted.
    pub source: String,
    /// What each step did, in words, for the confirm screen's small print.
    pub steps: Vec<String>,
}

/// A vision model loaded on its first read and dropped right after it (§9A.3: loaded only
/// for the scan, then released; the fallback loads only if the first one fails).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
struct OnDemand {
    key: &'static str,
    model: std::path::PathBuf,
    mmproj: std::path::PathBuf,
    stats: Option<GenStats>,
}

impl VisionModel for OnDemand {
    fn name(&self) -> &str {
        self.key
    }
    fn read(&mut self, req: &VisionRequest<'_>) -> Result<String, ModelError> {
        let t0 = std::time::Instant::now();
        let mut m = load_vision(self)?;
        crate::diag::emit(Event::new("receipt", "vision_load", "ok").model(self.key).ms(t0.elapsed().as_millis() as i64));
        let out = m.read(req);
        self.stats = m.last_stats();
        out
    }
    fn last_stats(&self) -> Option<GenStats> {
        self.stats
    }
}

#[cfg(target_os = "android")]
fn load_vision(d: &OnDemand) -> Result<Box<dyn VisionModel>, ModelError> {
    let threads = std::thread::available_parallelism().map(|n| (n.get() / 2).clamp(2, 4) as i32).unwrap_or(4);
    budget_ai::llama::LlamaVision::load(&d.model, &d.mmproj, d.key, threads).map(|m| Box::new(m) as Box<dyn VisionModel>)
}

#[cfg(not(target_os = "android"))]
fn load_vision(_: &OnDemand) -> Result<Box<dyn VisionModel>, ModelError> {
    Err(ModelError::Unavailable)
}

/// The vision chain from the files on disk: LFM3-VL-2B, then Qwen3.5-2B's vision.
fn chain<R: Runtime>(app: &AppHandle<R>) -> Vec<OnDemand> {
    use budget_ai::models::{self, RECEIPT_FALLBACK, RECEIPT_READER};
    let Ok(dir) = crate::ai::models_dir(app) else { return Vec::new() };
    [(RECEIPT_READER, "lfm3-vl-2b"), (RECEIPT_FALLBACK, "qwen3.5-2b-vision")]
        .iter()
        .filter_map(|(keys, name)| {
            let m = models::entry(keys[0])?;
            let p = models::entry(keys[1])?;
            let (mp, pp) = (models::final_path(&dir, m), models::final_path(&dir, p));
            (mp.exists() && pp.exists()).then(|| OnDemand { key: name, model: mp, mmproj: pp, stats: None })
        })
        .collect()
}

fn step_words(r: &Reading) -> Vec<String> {
    r.steps
        .iter()
        .map(|s| {
            let what = match &s.status {
                StepStatus::Ok => "checks pass".to_string(),
                StepStatus::ChecksFailed(f) => format!("checks failed ({})", f.iter().map(|x| format!("{x:?}").to_lowercase()).collect::<Vec<_>>().join(", ")),
                StepStatus::BadOutput(_) => "unreadable answer".into(),
                StepStatus::Error(_) => "error".into(),
                StepStatus::Timeout => "took too long".into(),
                StepStatus::Unavailable => "not available".into(),
            };
            format!("{}: {what}", if s.by == "rules" { "Text reader" } else { s.by.as_str() })
        })
        .collect()
}

fn log_steps(r: &Reading, ocr_ms: i64, n_boxes: usize) {
    crate::diag::emit(Event::new("receipt", "ocr", if n_boxes > 0 { "ok" } else { "low_confidence" }).model("mlkit-text-v2").ms(ocr_ms).data(json!({ "lines": n_boxes })));
    for s in &r.steps {
        let (status, kind) = match &s.status {
            StepStatus::Ok => ("ok", None),
            StepStatus::ChecksFailed(_) => ("validation_fail", None),
            StepStatus::BadOutput(_) => ("error", Some("bad_output")),
            StepStatus::Error(_) => ("error", Some("model")),
            StepStatus::Timeout => ("timeout", Some("timeout")),
            StepStatus::Unavailable => ("fallback", None),
        };
        let mut ev = Event::new("receipt", if s.by == "rules" { "rules" } else { "vision" }, status).ms(s.ms as i64);
        if s.by != "rules" {
            ev = ev.model(s.by.clone());
        }
        if let Some(k) = kind {
            ev = ev.error(k, format!("{:?}", s.status));
        }
        let mut data = json!({ "bad": match &s.status { StepStatus::ChecksFailed(f) => f.iter().map(|x| format!("{x:?}")).collect::<Vec<_>>(), _ => vec![] } });
        if let Some(st) = s.stats {
            data["prompt_tokens"] = json!(st.prompt_tokens);
            data["output_tokens"] = json!(st.output_tokens);
            data["prefill_ms"] = json!(st.prefill_ms);
            data["decode_tps"] = json!(st.decode_tps());
        }
        ev = ev.data(data);
        if let Some(raw) = &s.raw {
            ev = ev.text(json!({ "output": raw }));
        }
        crate::diag::emit(ev);
    }
    crate::diag::emit(Event::new("receipt", "result", if r.receipt.bad.is_empty() { "ok" } else { "validation_fail" }).data(json!({ "source": r.source, "from_model": r.from_model, "bad": r.receipt.bad.iter().map(|x| format!("{x:?}")).collect::<Vec<_>>() })));
}

/// Scans (`from` = "scan": Document Scanner; "pick": photo picker), reads and drafts.
#[tauri::command]
pub async fn scan_receipt<R: Runtime>(app: AppHandle<R>, from: String) -> Result<ScanView, String> {
    // The scanner screen and the vision models both take a while: off the async workers.
    tauri::async_runtime::spawn_blocking(move || scan_blocking(&app, &from)).await.map_err(|e| e.to_string())?
}

fn scan_blocking<R: Runtime>(app: &AppHandle<R>, from: &str) -> Result<ScanView, String> {
    use tauri::Manager as _;
    let state: State<'_, AppState> = app.state::<AppState>();
    let _scope = crate::diag::scope("receipt");
    let out = run_plugin(app, if from == "pick" { "pick" } else { "scan" })?;
    if out.cancelled {
        crate::diag::emit(Event::new("receipt", "scan", "cancelled"));
        return Ok(ScanView { cancelled: true, text: String::new(), draft: None, source: String::new(), steps: Vec::new() });
    }
    let boxes: Vec<OcrBox> = out.boxes.iter().map(|b| OcrBox { text: b.text.clone(), x: b.x, y: b.y, w: b.w, h: b.h }).collect();
    let low = out.boxes.iter().filter(|b| b.conf > 0.0 && b.conf < 0.5).count();
    let rows = budget_core::receipt::rows(&budget_core::receipt::level(&boxes, out.angle));
    let image = out.image.as_deref().map(std::fs::read).transpose().map_err(|e| e.to_string())?.unwrap_or_default();
    let mut models = chain(app);
    let mut refs: Vec<&mut dyn VisionModel> = models.iter_mut().map(|m| m as &mut dyn VisionModel).collect();
    let now = crate::with_db(&state, |db| Ok(crate::now(db)))?;
    let today = budget_core::time::local_date(now);
    // Rules first (M7 bake-off, reports/bakeoff-m7.md): as accurate as vision first on the
    // fixtures at half the time, since a vision read takes ~40 s even on the host CPU. The
    // owner confirms the order at the device pass (PLAN §12.7); VisionFirst is one word away.
    let reading = budget_ai::receipt::read(&rows, &image, &mut refs, today, Strategy::RulesFirst);
    log_steps(&reading, out.ms, boxes.len());
    if low > 0 {
        crate::diag::emit(Event::new("receipt", "ocr", "low_confidence").data(json!({ "low_lines": low })));
    }
    let steps = step_words(&reading);
    let source = reading.source.clone();
    let make = |placed: &std::collections::HashMap<String, &str>| {
        crate::with_db(&state, |db| budget_db::receipts::draft_from(db.conn(), reading.receipt.clone(), now, placed).map_err(|e| e.to_string()))
    };
    let mut draft = make(&Default::default())?;
    // Items no keyword places: the text model suggests a category if it is free right now.
    let open: Vec<String> = draft.items.iter().filter(|i| i.category_id.is_none()).map(|i| i.name.clone()).collect();
    if !open.is_empty() {
        let names: Vec<&str> = open.iter().map(String::as_str).collect();
        let picks = state.model.try_lock().map(|mut m| budget_ai::receipt::place(m.as_mut(), &draft.merchant, &names)).unwrap_or_default();
        let placed: std::collections::HashMap<String, &str> = open.iter().cloned().zip(picks).filter_map(|(n, k)| k.map(|k| (n, k))).collect();
        crate::diag::emit(Event::new("receipt", "place_items", if placed.is_empty() { "fallback" } else { "ok" }).data(json!({ "open": open.len(), "placed": placed.len() })));
        if !placed.is_empty() {
            draft = make(&placed)?;
        }
    }
    Ok(ScanView { cancelled: false, text: rows.join("\n"), draft: Some(draft), source, steps })
}

#[cfg(target_os = "android")]
fn run_plugin<R: Runtime>(app: &AppHandle<R>, cmd: &str) -> Result<ScanOut, String> {
    let h = app.state::<ScannerHandle<R>>();
    h.0.run_mobile_plugin::<ScanOut>(cmd, ()).map_err(|e| e.to_string())
}

#[cfg(not(target_os = "android"))]
fn run_plugin<R: Runtime>(_: &AppHandle<R>, _: &str) -> Result<ScanOut, String> {
    Err("scanning needs the Android app; paste the receipt text instead".into())
}
