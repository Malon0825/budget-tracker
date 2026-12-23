//! M7 receipt bake-off (PLAN §9A.3) on the synthetic receipts in `fixtures/receipts/`:
//! the owner's chain (vision first: LFM3-VL-2B, then Qwen3.5-2B, ML Kit cross-checking)
//! against rules first (ML Kit + rules, vision only when a check fails).
//!
//! ML Kit runs only on Android, so each fixture's `.ocr.txt` (printed rows with typical
//! misreads) stands in for its output. Seconds are host CPU seconds: a rough number only;
//! phone timing is PLAN §12.8.
//!
//! cargo run -p budget-ai --features llm --release --example receipts
//! Env: RECEIPTS_ONLY=name,name   RECEIPTS_RAW=1 (print model output)

use std::path::PathBuf;
use std::time::Instant;

use budget_ai::llama::LlamaVision;
use budget_ai::receipt::{self, Reading, StepStatus, Strategy};
use budget_ai::runtime::{ModelError, VisionModel, VisionRequest};
use budget_core::Centavos;
use chrono::NaiveDate;
use serde_json::Value;

const FIELDS: [&str; 8] = ["total", "items", "discount", "vatable", "vat", "vat_exempt", "cash", "change"];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Loads its model on first use and keeps it (the app loads per scan; on the host one load
/// per run keeps the bake-off short). Load time is reported separately.
struct Lazy {
    name: &'static str,
    model: PathBuf,
    mmproj: PathBuf,
    inner: Option<Result<LlamaVision, ModelError>>,
    load_ms: u64,
}

impl Lazy {
    fn get(&mut self) -> Result<&mut LlamaVision, ModelError> {
        if self.inner.is_none() {
            let t = Instant::now();
            let threads = std::thread::available_parallelism().map(|n| n.get().min(6) as i32).unwrap_or(4);
            self.inner = Some(LlamaVision::load(&self.model, &self.mmproj, self.name, threads));
            self.load_ms = t.elapsed().as_millis() as u64;
        }
        self.inner.as_mut().unwrap().as_mut().map_err(|e| e.clone())
    }
}

impl VisionModel for Lazy {
    fn name(&self) -> &str {
        self.name
    }
    fn read(&mut self, req: &VisionRequest<'_>) -> Result<String, ModelError> {
        let out = self.get()?.read(req);
        if std::env::var_os("RECEIPTS_RAW").is_some() {
            eprintln!("--- {}: {:?}", self.name, out);
        }
        out
    }
    fn last_stats(&self) -> Option<budget_ai::runtime::GenStats> {
        self.inner.as_ref().and_then(|r| r.as_ref().ok()).and_then(|m| m.last_stats())
    }
}

fn c(v: &Value, k: &str) -> Option<Centavos> {
    v.get(k).and_then(Value::as_i64).map(Centavos)
}

/// Per field: right, wrong-but-flagged, or wrong and not flagged (the bad case).
#[derive(Default, Clone, Copy)]
struct Score {
    right: usize,
    flagged: usize,
    silent_wrong: usize,
}

fn score(e: &Value, r: &Reading) -> Score {
    let rc = &r.receipt;
    let mut s = Score::default();
    let flagged = !rc.bad.is_empty();
    for f in FIELDS {
        let ok = match f {
            "items" => {
                let want: Vec<i64> = e["items"].as_array().unwrap().iter().map(|i| i["amount"].as_i64().unwrap()).collect();
                rc.items.iter().map(|i| i.amount.get()).collect::<Vec<_>>() == want
            }
            "discount" => rc.discount == c(e, "discount").unwrap_or(Centavos::ZERO),
            "total" => rc.total == c(e, "total"),
            "vatable" => rc.vatable == c(e, "vatable"),
            "vat" => rc.vat == c(e, "vat"),
            "vat_exempt" => rc.vat_exempt == c(e, "vat_exempt"),
            "cash" => rc.cash == c(e, "cash"),
            _ => rc.change == c(e, "change"),
        };
        if ok {
            s.right += 1;
        } else if flagged {
            s.flagged += 1;
        } else {
            s.silent_wrong += 1;
        }
    }
    s
}

fn main() {
    let dir = root().join("fixtures/receipts");
    let models = root().join("models");
    let expected: serde_json::Map<String, Value> = serde_json::from_str(&std::fs::read_to_string(dir.join("expected.json")).unwrap()).unwrap();
    let only: Option<Vec<String>> = std::env::var("RECEIPTS_ONLY").ok().map(|s| s.split(',').map(str::to_string).collect());
    let today = NaiveDate::from_ymd_opt(2026, 12, 19).unwrap();
    let mut lfm = Lazy { name: "lfm3-vl-2b", model: models.join("LFM3-VL-2B-QAD-Q4_0.gguf"), mmproj: models.join("mmproj-LFM3-VL-2B-Q8_0.gguf"), inner: None, load_ms: 0 };
    let mut qwen = Lazy { name: "qwen3.5-2b-vision", model: models.join("Qwen3.5-2B-Q4_K_M.gguf"), mmproj: models.join("mmproj-Qwen3.5-2B-F16.gguf"), inner: None, load_ms: 0 };

    let mut md = String::from("# Receipt bake-off (M7)\n\nSynthetic receipts (`fixtures/receipts/`, made by `make.py`); each fixture's `.ocr.txt` (printed rows with typical OCR misreads) stands in for ML Kit, which runs only on Android. Host CPU, greedy, grammar-constrained JSON. Seconds are host seconds per receipt, without the model load: a rough number; phone timing is PLAN §12.8.\n\nA field is **right**, **flagged** (wrong or missing, and the confirm screen names a bad field), or **silently wrong** (wrong with nothing flagged: the case that must not happen). Fields: total, items, discount, VATable, VAT, VAT-exempt, cash, change.\n\n");
    for strategy in [Some(Strategy::VisionFirst), Some(Strategy::RulesFirst), None] {
        let label = match strategy {
            Some(Strategy::VisionFirst) => "Vision first (LFM3-VL-2B → Qwen3.5-2B, ML Kit cross-check)",
            Some(Strategy::RulesFirst) => "Rules first (ML Kit + rules, vision only on a failed check)",
            None => "Rules only (no model: the fallback)",
        };
        md.push_str(&format!("## {label}\n\n| Receipt | Right | Flagged | Silently wrong | Accepted from | Steps | Seconds |\n|---|---|---|---|---|---|---|\n"));
        let mut tot = Score::default();
        let mut secs = 0.0;
        let mut n = 0;
        for (name, e) in &expected {
            if only.as_ref().is_some_and(|o| !o.contains(name)) {
                continue;
            }
            let rows: Vec<String> = std::fs::read_to_string(dir.join(format!("{name}.ocr.txt"))).unwrap().lines().map(str::to_string).filter(|l| !l.trim().is_empty()).collect();
            let image = std::fs::read(dir.join(format!("{name}.png"))).unwrap();
            let t = Instant::now();
            let r = match strategy {
                None => receipt::read(&rows, &image, &mut [], today, Strategy::RulesFirst),
                Some(s) => receipt::read(&rows, &image, &mut [&mut lfm, &mut qwen], today, s),
            };
            let s_load = lfm.load_ms + qwen.load_ms;
            let dt = (t.elapsed().as_millis() as u64).saturating_sub(s_load) as f64 / 1000.0;
            lfm.load_ms = 0;
            qwen.load_ms = 0;
            let s = score(e, &r);
            tot.right += s.right;
            tot.flagged += s.flagged;
            tot.silent_wrong += s.silent_wrong;
            secs += dt;
            n += 1;
            let steps: Vec<String> = r
                .steps
                .iter()
                .map(|st| {
                    let what = match &st.status {
                        StepStatus::Ok => "ok".to_string(),
                        StepStatus::ChecksFailed(f) => format!("checks failed {f:?}"),
                        StepStatus::BadOutput(e) => format!("bad output ({e})"),
                        StepStatus::Error(e) => format!("error ({e})"),
                        StepStatus::Timeout => "timeout".into(),
                        StepStatus::Unavailable => "unavailable".into(),
                    };
                    format!("{}: {what}", st.by)
                })
                .collect();
            let from = if r.from_model.is_empty() { r.source.clone() } else { format!("{} ({})", r.source, r.from_model.join(", ")) };
            md.push_str(&format!("| {name} | {} | {} | {} | {from} | {} | {dt:.1} |\n", s.right, s.flagged, s.silent_wrong, steps.join("; ")));
            eprintln!("{label} {name}: right {} flagged {} silent {} ({dt:.1} s)", s.right, s.flagged, s.silent_wrong);
        }
        let all = (tot.right + tot.flagged + tot.silent_wrong).max(1);
        md.push_str(&format!(
            "| **all** | **{}/{all}** | {} | **{}** | | | {:.1} avg |\n\n",
            tot.right,
            tot.flagged,
            tot.silent_wrong,
            if n > 0 { secs / n as f64 } else { 0.0 }
        ));
    }
    if only.is_none() {
        let out = root().join("reports/bakeoff-m7.md");
        std::fs::write(&out, md).unwrap();
        println!("wrote {}", out.display());
    } else {
        println!("{md}");
    }
}
