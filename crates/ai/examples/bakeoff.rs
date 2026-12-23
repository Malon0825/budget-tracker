//! M6 model bake-off on quality (PLAN §9A.2, §12.4): each text model on the host, through the
//! same runtime the app uses (`LlamaText`), scored on the eval set and on coach and chat lines.
//!
//!   cargo run -p budget-ai --features llm --release --example bakeoff [model.gguf ...]
//!
//! With no arguments it runs the two catalog text models from the git-ignored `models/`.
//! Seconds are host CPU numbers, only to compare the two; phone speed is PLAN §12.8.

use std::path::{Path, PathBuf};
use std::time::Instant;

use budget_ai::coach::{self, Line, Moment, Tone};
use budget_ai::eval::{Report, questions_by, quickadd_by};
use budget_ai::guard::Facts;
use budget_ai::llama::LlamaText;
use budget_ai::reply::{self, Reply};
use budget_ai::runtime::{GenStats, TextModel};
use budget_ai::{quickadd, toolcall};

/// Wraps a model to sum its generation stats.
struct Meter<'a> {
    inner: &'a mut LlamaText,
    calls: u32,
    out_tokens: u64,
    decode_ms: u64,
    total_ms: u64,
}

impl TextModel for Meter<'_> {
    fn name(&self) -> &str {
        self.inner.name()
    }
    fn complete(&mut self, req: &budget_ai::runtime::Request<'_>, on_token: &mut dyn FnMut(&str)) -> Result<String, budget_ai::runtime::ModelError> {
        let r = self.inner.complete(req, on_token);
        if std::env::var_os("BAKEOFF_PROMPT").is_some() {
            eprintln!("--- prompt ---\n{}\n--- end ---", self.inner.prompt_text(req).unwrap_or_default());
        }
        if std::env::var_os("BAKEOFF_RAW").is_some() {
            eprintln!("   [{}] {:?} -> {:?}", self.inner.name(), req.prompt.lines().last().unwrap_or(""), r);
        }
        if let Some(GenStats { output_tokens, decode_ms, total_ms, .. }) = self.inner.last_stats() {
            self.calls += 1;
            self.out_tokens += output_tokens as u64;
            self.decode_ms += decode_ms;
            self.total_ms += total_ms;
        }
        r
    }
}

fn coach_lines() -> Vec<Line> {
    let l = |moment, tone, t: &str| Line { moment, tone, template: t.to_string(), facts: Facts::from_text(t) };
    vec![
        l(Moment::MorningBrief, Tone::Calm, "₱780 for today. Fridays usually run ₱700."),
        l(Moment::AfterSpend, Tone::Concrete, "₱160 on lunch logged. ₱420 left for today, which is a bit tight."),
        l(Moment::Why, Tone::Concrete, "Food is at ₱3,450 of ₱4,000 with 9 days left, mostly from 3 restaurant meals this week."),
        l(Moment::EveningRecap, Tone::Calm, "You spent ₱610 today, under your ₱780."),
        l(Moment::WeeklyReview, Tone::Concrete, "This week: ₱5,200 spent, ₱1,100 of it on food delivery. Try cooking at home twice next week."),
        l(Moment::Payday, Tone::Calm, "Payday: ₱18,500 came in. ₱2,000 goes to savings first, then ₱6,500 for bills."),
        l(Moment::Celebration, Tone::Calm, "A no-spend day on wants! ₱350 stayed in your pocket."),
        l(Moment::Pace, Tone::Supportive, "This pay period is over by ₱1,200. Keeping to ₱300 a day for the next 4 days gets you back on track."),
    ]
}

const CHAT: &[(&str, &str)] = &[
    ("magkano nagastos ko sa gas this month?", "You've spent ₱2,340 on fuel this month, ₱410 more than last month."),
    ("Can I still eat out tonight?", "Safe to spend today: ₱520. Dinner out usually costs you ₱350."),
    ("bakit ang baba ng safe to spend ko?", "Safe to spend is ₱180 today because ₱4,500 of bills are due before payday in 3 days."),
    ("what if I pay 500 more on the motor loan each month?", "Paying ₱500 more each installment finishes the loan 4 months sooner and saves ₱2,100 in interest."),
    ("ilang hulog pa sa motor?", "8 installments of ₱3,250 left on the motor loan; the next one is due on the 28th."),
    ("Should I put my savings in a crypto fund?", "I can't recommend financial products. I can show where your money went this month and how much you saved."),
];

#[derive(Default)]
struct Lines {
    n: usize,
    by_model: usize,
    guarded: usize,
    errors: usize,
    ms: u128,
    shown: Vec<(String, Reply)>,
}

impl Lines {
    fn add(&mut self, label: String, r: Reply, ms: u128) {
        self.n += 1;
        self.ms += ms;
        self.by_model += r.by_model as usize;
        self.guarded += r.guarded as usize;
        self.errors += r.error.is_some() as usize;
        self.shown.push((label, r));
    }
}

struct Run {
    name: String,
    size_mb: u64,
    load_ms: u128,
    tools: Report,
    tools_ms: u128,
    qa: Report,
    qa_ms: u128,
    coach: Lines,
    chat: Lines,
    decode_tps: f64,
    calls: u32,
}

fn run(path: &Path, threads: i32, root: &str) -> Run {
    let name = path.file_stem().unwrap().to_string_lossy().to_string();
    eprintln!("== {name}");
    let t = Instant::now();
    let mut m = LlamaText::load(path, &name, threads).unwrap_or_else(|e| panic!("load {}: {e}", path.display()));
    let load_ms = t.elapsed().as_millis();
    let mut meter = Meter { inner: &mut m, calls: 0, out_tokens: 0, decode_ms: 0, total_ms: 0 };

    let qs_tsv = std::fs::read_to_string(format!("{root}questions.tsv")).unwrap();
    let t = Instant::now();
    let tools = questions_by(&qs_tsv, &mut |q| toolcall::by_model(&mut meter, q));
    let tools_ms = t.elapsed().as_millis();
    eprintln!("   tools {}/{}", tools.passed, tools.total);

    let qa_tsv = std::fs::read_to_string(format!("{root}quickadd.tsv")).unwrap();
    let t = Instant::now();
    let qa = quickadd_by(&qa_tsv, &mut |text| quickadd::model_only(&mut meter, text).0);
    let qa_ms = t.elapsed().as_millis();
    eprintln!("   quick add {}/{}", qa.passed, qa.total);

    let mut coach_r = Lines::default();
    for line in coach_lines() {
        let t = Instant::now();
        let r = coach::say(&mut meter, &line);
        coach_r.add(format!("{} · {}", line.moment.key(), line.template), r, t.elapsed().as_millis());
    }
    let mut chat_r = Lines::default();
    for (q, tpl) in CHAT {
        let t = Instant::now();
        let r = reply::write(&mut meter, q, &Facts::from_text(tpl), tpl, &[], &mut |_| {});
        chat_r.add(format!("{q} · {tpl}"), r, t.elapsed().as_millis());
    }
    eprintln!("   coach {} guarded, chat {} guarded", coach_r.guarded, chat_r.guarded);
    let decode_tps = if meter.decode_ms > 0 { meter.out_tokens as f64 * 1000.0 / meter.decode_ms as f64 } else { 0.0 };
    let calls = meter.calls;
    Run {
        size_mb: std::fs::metadata(path).map(|m| m.len() / 1_000_000).unwrap_or(0),
        name,
        load_ms,
        tools,
        tools_ms,
        qa,
        qa_ms,
        coach: coach_r,
        chat: chat_r,
        decode_tps,
        calls,
    }
}

fn main() {
    let here = env!("CARGO_MANIFEST_DIR");
    // BAKEOFF_EVAL=<dir/> scores a smaller set (debugging); the report then isn't written.
    let small = std::env::var("BAKEOFF_EVAL").ok();
    let root = small.clone().unwrap_or(format!("{here}/../../fixtures/eval/"));
    let mut paths: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    if paths.is_empty() {
        paths = ["LFM3-1.7B-Q4_K_M.gguf", "Qwen3.5-2B-Q4_K_M.gguf"].iter().map(|f| PathBuf::from(format!("{here}/../../models/{f}"))).collect();
    }
    let threads = std::thread::available_parallelism().map(|n| (n.get() / 2).max(1) as i32).unwrap_or(4);
    let runs: Vec<Run> = paths.iter().map(|p| run(p, threads, &root)).collect();

    let pct = |p: usize, t: usize| if t == 0 { 0 } else { p * 100 / t };
    let per = |ms: u128, n: usize| if n == 0 { 0.0 } else { ms as f64 / n as f64 / 1000.0 };
    let mut o = String::from("# M6 model bake-off (quality)\n\n");
    o.push_str(&format!(
        "Generated by `cargo run -p budget-ai --features llm --release --example bakeoff` on the Windows host (CPU, {threads} threads, greedy, the app's `LlamaText` runtime). \
Each model is scored **alone**: the rule parsers are skipped (`toolcall::by_model`, `quickadd::model_only`), so these numbers show what a model adds when the rules find nothing. \
In the app the rules answer first and pass every item of this set (`reports/eval-m6.md`). Seconds are host numbers for comparing the two models only; phone speed is PLAN §12.8.\n\n"
    ));
    o.push_str("| | ");
    o.push_str(&runs.iter().map(|r| r.name.clone()).collect::<Vec<_>>().join(" | "));
    o.push_str(" |\n|---|");
    o.push_str(&"---|".repeat(runs.len()));
    o.push('\n');
    let row = |o: &mut String, label: &str, f: &dyn Fn(&Run) -> String| {
        o.push_str(&format!("| {label} | {} |\n", runs.iter().map(f).collect::<Vec<_>>().join(" | ")));
    };
    row(&mut o, "File size", &|r| format!("{} MB", r.size_mb));
    row(&mut o, "Load (host)", &|r| format!("{:.1} s", r.load_ms as f64 / 1000.0));
    row(&mut o, "Questions → tool, model alone", &|r| format!("{}/{} ({}%)", r.tools.passed, r.tools.total, pct(r.tools.passed, r.tools.total)));
    row(&mut o, "Typed quick add, model alone (all fields)", &|r| format!("{}/{} ({}%)", r.qa.passed, r.qa.total, pct(r.qa.passed, r.qa.total)));
    for (i, f) in ["amount", "category", "account (rule)", "share"].iter().enumerate() {
        row(&mut o, &format!("· quick add {f}"), &|r| format!("{}/{}", r.qa.fields[i], r.qa.total));
    }
    row(&mut o, "Coach lines worded by the model", &|r| format!("{}/{}", r.coach.by_model - r.coach.guarded, r.coach.n));
    row(&mut o, "Coach lines caught by the number guard", &|r| format!("{}", r.coach.guarded));
    row(&mut o, "Chat replies worded by the model", &|r| format!("{}/{}", r.chat.by_model - r.chat.guarded, r.chat.n));
    row(&mut o, "Chat replies caught by the number guard", &|r| format!("{}", r.chat.guarded));
    row(&mut o, "Errors (coach + chat)", &|r| format!("{}", r.coach.errors + r.chat.errors));
    row(&mut o, "s per tool call (host)", &|r| format!("{:.2}", per(r.tools_ms, r.tools.total)));
    row(&mut o, "s per quick add (host)", &|r| format!("{:.2}", per(r.qa_ms, r.qa.total)));
    row(&mut o, "s per coach line (host)", &|r| format!("{:.2}", per(r.coach.ms, r.coach.n)));
    row(&mut o, "s per chat reply (host)", &|r| format!("{:.2}", per(r.chat.ms, r.chat.n)));
    row(&mut o, "Decode tok/s (host)", &|r| format!("{:.1} over {} calls", r.decode_tps, r.calls));

    for r in &runs {
        o.push_str(&format!("\n## {}\n", r.name));
        for (title, rep) in [("Tool call misses", &r.tools), ("Quick add misses", &r.qa)] {
            if !rep.failures.is_empty() {
                o.push_str(&format!("\n### {title}\n\n"));
                for f in &rep.failures {
                    o.push_str(&format!("- {}\n", f.replace('|', "\\|")));
                }
            }
        }
        for (title, lines) in [("Coach lines", &r.coach), ("Chat replies", &r.chat)] {
            o.push_str(&format!("\n### {title} (shown text)\n\n"));
            for (label, rep) in &lines.shown {
                let tag = match (rep.by_model, rep.guarded, &rep.error) {
                    (_, _, Some(e)) => format!("error: {e}"),
                    (false, _, _) => "template".into(),
                    (true, true, _) => format!("guard tripped{}", rep.rejected.as_deref().map(|s| format!(" on \"{s}\"")).unwrap_or_default()),
                    (true, false, _) => "model".into(),
                };
                o.push_str(&format!("- *{}*  \n  → {} **[{tag}]**\n", label.replace('|', "\\|"), rep.text.replace('\n', " ")));
            }
        }
    }
    if small.is_none() {
        std::fs::write(format!("{here}/../../reports/bakeoff-m6.md"), &o).expect("write report");
    }
    print!("{o}");
}
