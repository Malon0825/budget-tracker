//! `summary.md` in the export (PLAN §9C): device and versions, then per model and per
//! feature the run count, success / fallback / guard-trip / error rates, median and p90
//! latency and tok/s; the top errors with counts and the last 20 errors in full.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{ERRORS, Event};

fn when(ms: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms)
        .map(|t| t.format("%Y-%m-%d %H:%M:%S UTC").to_string())
        .unwrap_or_else(|| ms.to_string())
}

/// Nearest-rank percentile of sorted values.
pub(crate) fn pct(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = ((p * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len());
    Some(sorted[rank - 1])
}

fn rate(n: usize, total: usize) -> String {
    if total == 0 { "–".into() } else { format!("{}%", (n * 100 + total / 2) / total) }
}

fn num(v: Option<f64>, unit: &str) -> String {
    match v {
        Some(x) if x >= 100.0 => format!("{x:.0}{unit}"),
        Some(x) => format!("{x:.1}{unit}"),
        None => "–".into(),
    }
}

fn data_f64(e: &Event, k: &str) -> Option<f64> {
    e.data.as_ref().and_then(|d| d.get(k)).and_then(Value::as_f64)
}

#[derive(Default)]
struct Group {
    runs: usize,
    ok: usize,
    fallback: usize,
    guard: usize,
    errors: usize,
    ms: Vec<f64>,
    tps: Vec<f64>,
    ttft: Vec<f64>,
}

impl Group {
    fn add(&mut self, e: &Event) {
        self.runs += 1;
        match e.status.as_str() {
            "ok" => self.ok += 1,
            "fallback" => self.fallback += 1,
            "guard_trip" => self.guard += 1,
            s if ERRORS.contains(&s) => self.errors += 1,
            _ => {}
        }
        if let Some(ms) = e.duration_ms {
            self.ms.push(ms as f64);
        }
        if let Some(t) = data_f64(e, "decode_tps") {
            self.tps.push(t);
        }
        if let Some(t) = data_f64(e, "ttft_ms") {
            self.ttft.push(t);
        }
    }
    fn row(&mut self, name: &str) -> String {
        for v in [&mut self.ms, &mut self.tps, &mut self.ttft] {
            v.sort_by(|a, b| a.total_cmp(b));
        }
        format!(
            "| {name} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            self.runs,
            rate(self.ok, self.runs),
            rate(self.fallback, self.runs),
            rate(self.guard, self.runs),
            rate(self.errors, self.runs),
            num(pct(&self.ms, 0.5), " ms"),
            num(pct(&self.ms, 0.9), " ms"),
            num(pct(&self.tps, 0.5), ""),
            num(pct(&self.ttft, 0.5), " ms"),
        )
    }
}

const HEAD: &str = "| runs | ok | fallback | guard trip | error | median | p90 | tok/s (median) | first token (median) |\n|---|---|---|---|---|---|---|---|---|---|\n";

pub fn summary(events: &[Event], include_text: bool) -> String {
    let mut s = String::from("# Budget diagnostics\n\n");
    if events.is_empty() {
        s.push_str("No events.\n");
        return s;
    }
    let first = events.iter().map(|e| e.at_ms).min().unwrap_or(0);
    let last = events.iter().map(|e| e.at_ms).max().unwrap_or(0);
    let sessions: std::collections::BTreeSet<&str> = events.iter().map(|e| e.session.as_str()).collect();
    s.push_str(&format!(
        "- {} events in {} sessions, {} to {}\n- Message and receipt text: {}\n\n",
        events.len(),
        sessions.len(),
        when(first),
        when(last),
        if include_text { "included" } else { "left out" }
    ));

    s.push_str("## App\n\n");
    let mut builds: BTreeMap<String, usize> = BTreeMap::new();
    for e in events {
        *builds.entry(format!("{} ({}, {})", e.app_version, e.git_commit, e.build)).or_default() += 1;
    }
    for (b, n) in &builds {
        s.push_str(&format!("- {b}: {n} events\n"));
    }

    s.push_str("\n## Device\n\n");
    match events.iter().rev().find(|e| e.stage == "device_info").and_then(|e| e.data.as_ref()).and_then(Value::as_object) {
        Some(d) => {
            for (k, v) in d {
                let v = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
                s.push_str(&format!("- {k}: {v}\n"));
            }
        }
        None => s.push_str("No device info recorded.\n"),
    }

    // Model files as loaded (the last load of each).
    let mut loads: BTreeMap<String, &Event> = BTreeMap::new();
    for e in events.iter().filter(|e| e.stage == "load" && e.model.is_some()) {
        loads.insert(e.model.clone().unwrap_or_default(), e);
    }
    if !loads.is_empty() {
        s.push_str("\n## Models loaded\n\n");
        for (m, e) in &loads {
            let d = e.data.as_ref();
            let g = |k: &str| d.and_then(|d| d.get(k)).map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
            s.push_str(&format!(
                "- {m}: {} · file {} · quant {} · sha256 {} · runtime {} · load {} ms ({})\n",
                e.status,
                g("file").unwrap_or_else(|| "–".into()),
                g("quant").unwrap_or_else(|| "–".into()),
                g("sha256").unwrap_or_else(|| "–".into()),
                g("runtime").unwrap_or_else(|| "–".into()),
                e.duration_ms.map(|v| v.to_string()).unwrap_or_else(|| "–".into()),
                when(e.at_ms)
            ));
        }
    }

    s.push_str("\n## Per model\n\n");
    let mut by_model: BTreeMap<String, Group> = BTreeMap::new();
    for e in events.iter().filter(|e| e.model.is_some()) {
        by_model.entry(e.model.clone().unwrap_or_default()).or_default().add(e);
    }
    if by_model.is_empty() {
        s.push_str("No model events.\n");
    } else {
        s.push_str(&format!("| model {HEAD}"));
        for (m, g) in by_model.iter_mut() {
            s.push_str(&g.row(m));
        }
    }

    s.push_str("\n## Per feature\n\n");
    let mut by_feature: BTreeMap<String, Group> = BTreeMap::new();
    for e in events {
        by_feature.entry(e.feature.clone()).or_default().add(e);
    }
    s.push_str(&format!("| feature {HEAD}"));
    for (f, g) in by_feature.iter_mut() {
        s.push_str(&g.row(f));
    }

    let errors: Vec<&Event> = events.iter().filter(|e| ERRORS.contains(&e.status.as_str())).collect();
    s.push_str(&format!("\n## Top errors ({} in all)\n\n", errors.len()));
    if errors.is_empty() {
        s.push_str("None.\n");
    } else {
        let mut top: BTreeMap<(String, String, String), usize> = BTreeMap::new();
        for e in &errors {
            let msg = e.message.as_deref().unwrap_or("").lines().next().unwrap_or("").chars().take(120).collect::<String>();
            *top.entry((e.feature.clone(), e.error_kind.clone().unwrap_or_else(|| e.status.clone()), msg)).or_default() += 1;
        }
        let mut top: Vec<_> = top.into_iter().collect();
        top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        s.push_str("| count | feature | kind | message |\n|---|---|---|---|\n");
        for ((f, k, m), n) in top.into_iter().take(10) {
            s.push_str(&format!("| {n} | {f} | {k} | {} |\n", m.replace('|', "\\|")));
        }
        s.push_str("\n## Last 20 errors in full\n\n");
        for e in errors.iter().rev().take(20) {
            let mut e = (*e).clone();
            if !include_text {
                e.text = None;
            }
            let json = serde_json::to_string_pretty(&e).unwrap_or_default();
            s.push_str(&format!("### {} · {} / {}\n\n```json\n{json}\n```\n\n", when(e.at_ms), e.feature, e.stage));
        }
    }
    s
}
