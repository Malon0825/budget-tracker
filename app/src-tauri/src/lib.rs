//! Tauri shell: commands and state only. All logic lives in `budget_core`, storage in
//! `budget_db` (PLAN §12.1). Nothing here logs amounts, keys or personal data.

mod ai;
mod alarms;
mod capture;
mod diag;
mod files;
mod patience;
mod scanner;
mod secure;
mod voice;

use std::sync::Mutex;

use budget_core::Centavos;
use budget_core::calendar::BankCalendar;
use budget_db::views::{self, CardsView, HomeView, LoansView, QuickAddView, SpendPreview, TodayView, TransactionsView};
use budget_core::share::ShareMode;
use serde::Deserialize;
use budget_db::{Db, DbKey};
use chrono::{DateTime, Utc};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

struct AppState {
    db: Mutex<Option<Db>>,
    /// The on-device text model (PLAN §9A.2). `NoModel` until one is downloaded and loaded;
    /// every AI feature then falls back to its rules and templates.
    model: Mutex<Box<dyn budget_ai::runtime::TextModel>>,
    /// The assistant chat's recent turns, for follow-ups (§9A.5).
    history: Mutex<Vec<budget_ai::reply::Turn>>,
    /// The model being downloaded (catalog key), and the flag that pauses it.
    downloading: Mutex<Option<String>>,
    cancel: std::sync::atomic::AtomicBool,
    /// The coach card's last template and its worded line.
    coach_cache: Mutex<Option<(String, String)>>,
    /// The template being worded in the background, so Home starts it only once.
    coach_pending: Mutex<Option<String>>,
    /// Spends read from the conversation, waiting for a yes (§9A.5).
    drafts: Mutex<Vec<OpenDraft>>,
    /// The draft the last reply asked about; only the very next turn can answer it.
    asked: Mutex<Option<String>>,
    /// The live conversation's current turn; a reply to an older one is no longer spoken.
    voice_turn: std::sync::atomic::AtomicI64,
    /// The statement text picked for a CSV import, until it is imported or replaced.
    import: Mutex<Option<String>>,
}

impl Default for AppState {
    fn default() -> Self {
        AppState {
            db: Mutex::new(None),
            model: Mutex::new(Box::new(budget_ai::runtime::NoModel)),
            history: Mutex::new(Vec::new()),
            downloading: Mutex::new(None),
            cancel: std::sync::atomic::AtomicBool::new(false),
            coach_cache: Mutex::new(None),
            coach_pending: Mutex::new(None),
            drafts: Mutex::new(Vec::new()),
            asked: Mutex::new(None),
            voice_turn: std::sync::atomic::AtomicI64::new(0),
            import: Mutex::new(None),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DbInfo {
    cipher_version: String,
    schema_version: i64,
    categories: i64,
}

/// Formats an amount for display. Exposed so the frontend never formats money itself.
#[tauri::command]
fn format_peso(centavos: i64) -> String {
    Centavos(centavos).format_peso()
}

/// Version info; also a smoke test of the IPC bridge.
#[tauri::command]
fn app_info() -> serde_json::Value {
    serde_json::json!({ "name": "Budget", "version": env!("CARGO_PKG_VERSION"), "debug": cfg!(debug_assertions) })
}

/// Opens the encrypted database (once). Async, because fetching the key from the
/// Kotlin plugin must not block the main thread.
#[tauri::command]
async fn open_db<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>) -> Result<DbInfo, String> {
    if state.db.lock().map_err(|_| "state poisoned")?.is_none() {
        let t0 = std::time::Instant::now();
        let hex = secure::db_key_hex(&app).await.inspect_err(|e| diag::emit(budget_db::diag::Event::new("app", "db_key", "error").error("keystore", e.clone())))?;
        // The key's text is masked wherever it might show up in the log (§9C). (It is in
        // process memory anyway, held by SQLCipher.)
        budget_db::diag::register_secret(&hex);
        let key = DbKey::from_hex(&hex).map_err(|e| e.to_string())?;
        drop(hex);
        let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let db = Db::open(&dir.join("budget.db"), &key)
            .inspect_err(|e| diag::emit(budget_db::diag::Event::new("app", "open_db", "error").error("db", e.to_string())))
            .map_err(|e| e.to_string())?;
        diag::emit(budget_db::diag::Event::new("app", "open_db", "ok").ms(t0.elapsed().as_millis() as i64).data(serde_json::json!({ "schema": budget_db::LATEST_VERSION })));
        let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
        if slot.is_none() {
            *slot = Some(db);
        }
        drop(slot);
        // A downloaded model loads in the background; rules and templates work meanwhile.
        ai::load_active(&app);
    }
    let slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_ref().ok_or("database not open")?;
    let c = db.conn();
    let q = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string());
    Ok(DbInfo {
        cipher_version: db.cipher_version().map_err(|e| e.to_string())?,
        schema_version: q("PRAGMA user_version")?,
        categories: q("SELECT count(*) FROM categories")?,
    })
}

fn with_db<T>(state: &State<'_, AppState>, f: impl FnOnce(&Db) -> Result<T, String>) -> Result<T, String> {
    let slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_ref().ok_or("database not open")?;
    f(db)
}

/// The clock screens use. Debug builds can pin it (setting `demo_now`, unix seconds) to
/// reproduce the design state for screenshots.
fn now(db: &Db) -> DateTime<Utc> {
    if cfg!(debug_assertions) {
        if let Ok(Some(v)) = budget_db::repo::get_setting(db.conn(), "demo_now") {
            if let Some(dt) = v.trim().parse::<i64>().ok().and_then(|s| DateTime::<Utc>::from_timestamp(s, 0)) {
                return dt;
            }
        }
    }
    Utc::now()
}

/// Public holidays come from settings later (onboarding); weekends only for now.
fn calendar() -> BankCalendar {
    BankCalendar::default()
}

// Commands that may run the model are async: Tauri runs sync commands on the main thread,
// which would freeze the UI while the model writes.
#[tauri::command]
async fn home_view(app: AppHandle, state: State<'_, AppState>) -> Result<HomeView, String> {
    let (mut v, line, n) = with_db(&state, |db| {
        let n = now(db);
        budget_db::repo::ensure_expected_income(db.conn(), budget_core::time::local_date(n), &calendar()).map_err(|e| e.to_string())?;
        let v = views::home(db.conn(), n, &calendar()).map_err(|e| e.to_string())?;
        // The coach card (§9B.2): the moment for this hour.
        let line = budget_db::coach::card(db.conn(), n, &calendar(), &v).map_err(|e| e.to_string())?;
        Ok((v, line, n))
    })?;
    // Worded by the model when one is loaded (number-guarded). Home never waits for it: a
    // phone model can take many seconds, so the card shows the template (or the cached
    // wording) at once, the model words it on a background thread, and "coach-line" tells
    // Home to reload, which then finds the wording in the cache.
    let cached = state.coach_cache.lock().ok().and_then(|c| c.as_ref().filter(|(t, _)| *t == line.template).map(|(_, w)| w.clone()));
    let text = match cached {
        Some(w) => w,
        None => {
            // No model loaded: the template is the line, no thread needed.
            let idle = state.model.try_lock().map(|m| !m.available()).unwrap_or(false);
            if idle {
                if let Ok(mut c) = state.coach_cache.lock() {
                    *c = Some((line.template.clone(), line.template.clone()));
                }
            } else {
                word_coach_line(app, line.clone());
            }
            line.template.clone()
        }
    };
    if v.has_data {
        // Logged so the coach learns which lines get acted on.
        with_db(&state, |db| {
            budget_db::pushes::learn(db.conn(), n).map_err(|e| e.to_string())?;
            budget_db::coach::record(db.conn(), n, line.moment.key(), &text, budget_db::coach::Channel::Card).map_err(|e| e.to_string())
        })?;
    }
    v.coach_line = text;
    Ok(v)
}

/// A receipt's text (OCR rows, one per line) read into a draft for the confirm screen
/// (§9A.3). Nothing is saved.
#[tauri::command]
fn receipt_draft(state: State<'_, AppState>, text: String) -> Result<budget_db::receipts::DraftView, String> {
    let rows: Vec<String> = text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
    with_db(&state, |db| budget_db::receipts::draft(db.conn(), &rows, now(db)).map_err(|e| e.to_string()))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct BucketInput {
    category_id: i64,
    amount_text: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReceiptInput {
    text: String,
    merchant: String,
    account_id: i64,
    buckets: Vec<BucketInput>,
    tag_key: Option<String>,
    /// The purchase day on the confirm screen (YYYY-MM-DD).
    #[serde(default)]
    date: Option<String>,
    /// "rules" or the vision model whose figures were accepted (kept with the reading).
    #[serde(default)]
    source: Option<String>,
    /// The user changed a category or an amount on the confirm screen.
    #[serde(default)]
    corrected: bool,
}

/// Saves a confirmed receipt: one expense per bucket, with its reading kept for training.
#[tauri::command]
fn save_receipt(state: State<'_, AppState>, input: ReceiptInput) -> Result<usize, String> {
    let rows: Vec<String> = input.text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
    let buckets = input
        .buckets
        .iter()
        .map(|b| {
            budget_core::money::parse_amount(&b.amount_text)
                .filter(|a| a.get() > 0)
                .map(|amount| budget_db::receipts::Confirmed { category_id: b.category_id, amount })
                .ok_or_else(|| format!("\"{}\" isn't an amount", b.amount_text))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let day = match input.date.as_deref().filter(|d| !d.is_empty()) {
        Some(d) => Some(d.parse::<chrono::NaiveDate>().map_err(|_| format!("\"{d}\" isn't a date"))?),
        None => None,
    };
    let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_mut().ok_or("database not open")?;
    let n = now(db);
    let source = input.source.as_deref().unwrap_or("rules");
    diag::emit(budget_db::diag::Event::new("receipt", "save", if input.corrected { "user_corrected" } else { "ok" }).data(serde_json::json!({ "buckets": buckets.len(), "source": source })));
    budget_db::receipts::save(db.conn_mut(), n, day, &rows, &input.merchant, input.account_id, &buckets, input.tag_key.as_deref(), source)
        .map(|ids| ids.len())
        .map_err(|e| e.to_string())
}

/// Words a coach line with the model on its own thread (at most one per template), caches
/// it and tells Home to reload.
fn word_coach_line(app: AppHandle, line: budget_ai::coach::Line) {
    {
        let st = app.state::<AppState>();
        let Ok(mut p) = st.coach_pending.lock() else { return };
        if p.as_deref() == Some(line.template.as_str()) {
            return;
        }
        *p = Some(line.template.clone());
    }
    std::thread::spawn(move || {
        let st = app.state::<AppState>();
        let _scope = diag::scope("coach");
        let w = match st.model.lock() {
            Ok(mut m) => {
                let t0 = std::time::Instant::now();
                let r = budget_ai::coach::say(m.as_mut(), &line);
                diag::emit(reply_event("coach", line.moment.key(), &r, m.available(), &line.template, t0));
                r.text
            }
            Err(_) => line.template.clone(),
        };
        if let Ok(mut c) = st.coach_cache.lock() {
            *c = Some((line.template.clone(), w));
        }
        if let Ok(mut p) = st.coach_pending.lock() {
            *p = None;
        }
        let _ = app.emit("coach-line", ());
    });
}

/// "Why?" on an amber or red status (§9B.2), worded like the coach card.
#[tauri::command]
async fn coach_why(state: State<'_, AppState>) -> Result<String, String> {
    let (line, n) = with_db(&state, |db| {
        let n = now(db);
        let v = views::home(db.conn(), n, &calendar()).map_err(|e| e.to_string())?;
        Ok((budget_db::coach::why(db.conn(), n, &v).map_err(|e| e.to_string())?, n))
    })?;
    let _scope = diag::scope("coach");
    let text = match state.model.lock() {
        Ok(mut m) => {
            let t0 = std::time::Instant::now();
            let r = budget_ai::coach::say(m.as_mut(), &line);
            diag::emit(reply_event("coach", "why", &r, m.available(), &line.template, t0));
            r.text
        }
        Err(_) => line.template.clone(),
    };
    with_db(&state, |db| {
        let id = budget_db::coach::record(db.conn(), n, line.moment.key(), &text, budget_db::coach::Channel::Card).map_err(|e| e.to_string())?;
        // Asking why is engaging with the coach.
        budget_db::coach::set_outcome(db.conn(), n, id, budget_db::coach::Outcome::Acted).map_err(|e| e.to_string())
    })?;
    Ok(text)
}

/// The diagnostics event for a model-worded reply (§9C): ok, a template fallback (and why),
/// or a guard trip with the rejected sentence, its numbers and the template that replaced it.
fn reply_event(feature: &str, stage: &str, r: &budget_ai::reply::Reply, model_on: bool, template: &str, t0: std::time::Instant) -> budget_db::diag::Event {
    use budget_db::diag::Event;
    use serde_json::json;
    let ms = t0.elapsed().as_millis() as i64;
    let status = if r.guarded { "guard_trip" } else if r.by_model { "ok" } else { "fallback" };
    let mut e = Event::new(feature, stage, status).ms(ms);
    let reason = match (&r.error, model_on) {
        (Some(err), _) => err.clone(),
        (None, false) => "no_model".into(),
        (None, true) => String::new(),
    };
    let invented: Vec<String> = r
        .rejected
        .as_deref()
        .map(|s| budget_ai::guard::numbers_in(s).iter().map(|f| format!("{}.{:02}", f.hundredths / 100, (f.hundredths % 100).abs())).collect())
        .unwrap_or_default();
    e = e.data(json!({ "by_model": r.by_model, "guarded": r.guarded, "reason": reason, "numbers_in_rejected": invented }));
    e = e.text(json!({ "reply": r.text, "template": template, "rejected": r.rejected }));
    if let Some(err) = &r.error {
        if !r.by_model {
            e.error_kind = Some("model".into());
            e.message = Some(err.clone());
        }
    }
    e
}

/// The user confirmed that a pay credit arrived (amount as typed or the expected one).
#[tauri::command]
fn mark_income_received(state: State<'_, AppState>, event_id: i64, amount_text: String) -> Result<(), String> {
    let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_mut().ok_or("database not open")?;
    let at = now(db).timestamp();
    budget_db::repo::mark_income_received(db.conn_mut(), event_id, &amount_text, at).map_err(|e| e.to_string())
}

/// A late pay that is already in the entered balance.
#[tauri::command]
fn skip_income(state: State<'_, AppState>, event_id: i64) -> Result<(), String> {
    with_db(&state, |db| budget_db::repo::skip_income(db.conn(), event_id).map_err(|e| e.to_string()))
}

#[tauri::command]
fn payday_plan(state: State<'_, AppState>, event_id: i64) -> Result<views::PaydayPlan, String> {
    with_db(&state, |db| views::payday_plan(db.conn(), now(db), &calendar(), event_id).map_err(|e| e.to_string()))
}

#[tauri::command]
fn today_view(state: State<'_, AppState>, date: Option<String>) -> Result<TodayView, String> {
    with_db(&state, |db| match date.as_deref() {
        Some(d) => {
            let d = budget_db::repo::parse_date(d).map_err(|e| e.to_string())?;
            views::day(db.conn(), now(db), &calendar(), d).map_err(|e| e.to_string())
        }
        None => views::today(db.conn(), now(db), &calendar()).map_err(|e| e.to_string()),
    })
}

/// One tap "Nothing bought" on a weekday pickup run, or "Free day" on a weekend outing
/// (records a ₱0 day).
#[tauri::command]
fn pickup_nothing_bought(state: State<'_, AppState>) -> Result<(), String> {
    use chrono::Datelike;
    with_db(&state, |db| {
        let day = budget_core::time::local_date(now(db));
        let key = if day.weekday().number_from_monday() >= 6 { "weekend_outing" } else { "pickup_run" };
        budget_db::repo::mark_no_spend(db.conn(), key, day).map_err(|e| e.to_string())
    })
}

/// The user settled shared costs with their partner.
#[tauri::command]
fn settle_shared(state: State<'_, AppState>) -> Result<(), String> {
    with_db(&state, |db| budget_db::repo::settle_shared(db.conn(), now(db).timestamp()).map_err(|e| e.to_string()))
}

#[tauri::command]
fn transactions_view(state: State<'_, AppState>, group: Option<String>, account: Option<i64>, days: Option<i64>) -> Result<TransactionsView, String> {
    with_db(&state, |db| {
        let f = views::TxFilter { group: group.as_deref(), account, days };
        views::transactions_filtered(db.conn(), now(db), &f, 300).map_err(|e| e.to_string())
    })
}

/// Saves a corrected expense (the user pressed Save in the list).
#[tauri::command]
fn update_expense(state: State<'_, AppState>, id: i64, amount_text: String, category_id: i64, account_id: i64, note: Option<String>) -> Result<(), String> {
    with_db(&state, |db| budget_db::repo::update_expense(db.conn(), id, &amount_text, category_id, account_id, note.as_deref()).map_err(|e| e.to_string()))
}

/// Deletes a transaction after the user confirmed it in the list (two taps).
#[tauri::command]
fn delete_transaction(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    with_db(&state, |db| budget_db::repo::delete_transaction(db.conn(), id).map_err(|e| e.to_string()))
}

#[tauri::command]
fn insights_view(state: State<'_, AppState>, range: String) -> Result<views::InsightsView, String> {
    with_db(&state, |db| views::insights(db.conn(), now(db), &calendar(), &range).map_err(|e| e.to_string()))
}

#[tauri::command]
fn cards_view(state: State<'_, AppState>) -> Result<CardsView, String> {
    with_db(&state, |db| views::cards(db.conn(), now(db)).map_err(|e| e.to_string()))
}

#[tauri::command]
fn loans_view(state: State<'_, AppState>) -> Result<LoansView, String> {
    with_db(&state, |db| views::loans(db.conn(), now(db)).map_err(|e| e.to_string()))
}

#[tauri::command]
fn quick_add_view(state: State<'_, AppState>) -> Result<QuickAddView, String> {
    with_db(&state, |db| views::quick_add(db.conn(), now(db)).map_err(|e| e.to_string()))
}

fn share_mode(share: &str) -> ShareMode {
    match share {
        "partner" => ShareMode::Partner,
        "split" => ShareMode::HALF,
        _ => ShareMode::Mine,
    }
}

fn share_bp(mode: ShareMode) -> i64 {
    match mode {
        ShareMode::Mine => 10_000,
        ShareMode::Partner => 0,
        ShareMode::Split { my_bp } => i64::from(my_bp),
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct QuickText {
    /// The amount as keypad text (digits and a dot), or empty.
    amount_text: String,
    /// The amount formatted for display ("₱1,250").
    amount_display: String,
    category_id: Option<i64>,
    category_label: Option<String>,
    account_id: Option<i64>,
    share: String,
    liters_text: Option<String>,
    note: String,
    /// Fields the model filled in (category, amount, share); empty when the rules read it all.
    by_model: Vec<&'static str>,
}

/// Reads a typed phrase ("milk tea 120 gcash split") with rules, no model (§9A.4 fallback).
/// Nothing is saved: Quick add fills in and the user presses Save.
// Async: when the rules miss, the model helps, which must not block the main thread.
#[tauri::command]
async fn parse_quick_text(state: State<'_, AppState>, text: String) -> Result<QuickText, String> {
    let _scope = diag::scope("typed_parse");
    let mut model = state.model.lock().map_err(|_| "state poisoned")?;
    with_db(&state, |db| Ok(quick_text(db.conn(), model.as_mut(), &text)))
}

fn quick_text(c: &budget_db::Connection, model: &mut dyn budget_ai::runtime::TextModel, text: &str) -> QuickText {
    let t0 = std::time::Instant::now();
    // Rules first; the model fills only what they left open, from a list and the text's own
    // numbers (§9A.4).
    let (d, fill) = budget_ai::quickadd::parse_with(model, text);
    let by_model: Vec<&'static str> = fill
        .as_ref()
        .map(|f| [("category", f.category), ("amount", f.amount), ("share", f.share)].into_iter().filter(|(_, on)| *on).map(|(k, _)| k).collect())
        .unwrap_or_default();
    // The reading (§9C): what was found, by which step, and the words it was given.
    let complete = d.amount.is_some() && d.category.is_some();
    let status = match (&fill, complete) {
        (Some(_), true) if !by_model.is_empty() => "fallback",
        (_, true) => "ok",
        _ => "low_confidence",
    };
    diag::emit(
        budget_db::diag::Event::new("typed_parse", if fill.is_some() { "rules+model" } else { "rules" }, status)
            .ms(t0.elapsed().as_millis() as i64)
            .data(serde_json::json!({
                "amount": d.amount.is_some(), "category": d.category, "account": d.account.is_some(), "share": d.share, "liters": d.liters.is_some(),
                "by_model": by_model, "model": fill.as_ref().map(|f| f.model.clone()), "model_rejected": fill.as_ref().and_then(|f| f.rejected.clone()),
            }))
            .text(serde_json::json!({ "input": text, "model_output": fill.as_ref().map(|f| f.raw.clone()) })),
    );
    let category_id = match d.category {
        Some(k) => budget_db::repo::category_id(c, k).ok(),
        None => None,
    };
    let account_id: Option<i64> = match d.account.as_deref() {
        Some("card") => c.query_row("SELECT account_id FROM credit_cards ORDER BY account_id LIMIT 1", [], |r| r.get(0)).ok(),
        Some(w) => budget_db::repo::account_by_word(c, w).ok().flatten(),
        None => None,
    };
    let amount_text = d.amount.map(|a| {
        let (w, f) = (a.get() / 100, a.get() % 100);
        if f == 0 { w.to_string() } else { format!("{w}.{f:02}") }
    });
    let category_label = category_id.and_then(|id| c.query_row("SELECT name FROM categories WHERE id = ?1", [id], |r| r.get::<_, String>(0)).ok());
    QuickText {
        amount_text: amount_text.unwrap_or_default(),
        amount_display: d.amount.map(|a| a.format_peso()).unwrap_or_default(),
        category_id,
        category_label,
        account_id,
        share: d.share.to_string(),
        liters_text: d.liters,
        note: d.note,
        by_model,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AskReply {
    text: String,
    /// A spend to check in Quick add (the phrase as typed).
    draft: Option<String>,
    /// The spends read from it, shown for confirmation; saved only when the user taps Log.
    items: Vec<QuickText>,
    /// This turn answered an earlier draft (its phrase), and whether it was logged.
    answered: Option<String>,
    logged: bool,
}

/// A question to the assistant, typed. The reply's checked sentences stream to the chat.
#[tauri::command]
async fn ask(app: AppHandle, text: String) -> Result<AskReply, String> {
    let out = app.clone();
    converse(&app, &text, "text", &mut |s| {
        let _ = out.emit("assistant-sentence", s);
    })
}

/// Drafts kept for a yes: the newest few, by the phrase they were read from.
struct OpenDraft {
    phrase: String,
    items: Vec<QuickText>,
}

fn log_open(state: &State<'_, AppState>, items: &[QuickText], source: &str) -> Result<usize, String> {
    let rows: Vec<budget_db::voice::Item<'_>> = items
        .iter()
        .filter_map(|i| {
            i.category_id.map(|category_id| budget_db::voice::Item {
                amount_text: &i.amount_text,
                category_id,
                account_id: i.account_id,
                share: share_mode(&i.share),
                note: &i.note,
                liters_text: i.liters_text.as_deref(),
            })
        })
        .collect();
    let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_mut().ok_or("database not open")?;
    let n = now(db);
    let r = budget_db::voice::log_items(db.conn_mut(), n, &rows, source).map_err(|e| e.to_string());
    diag::emit(budget_db::diag::Event::new("chat", "log_draft", if r.is_ok() { "ok" } else { "error" }).data(serde_json::json!({ "items": rows.len(), "source": source })));
    r
}

/// The user tapped Log under a draft. A draft is saved once, however often it is tapped or
/// said yes to.
#[tauri::command]
fn log_draft(state: State<'_, AppState>, phrase: String) -> Result<usize, String> {
    let d = {
        let mut open = state.drafts.lock().map_err(|_| "state poisoned")?;
        let at = open.iter().rposition(|d| d.phrase == phrase).ok_or("That one is already logged.")?;
        open.remove(at)
    };
    log_open(&state, &d.items, "manual").inspect_err(|_| {
        if let Ok(mut open) = state.drafts.lock() {
            open.push(d);
        }
    })
}

/// "oo" / "hindi" to the draft the assistant just asked about. `None`: not an answer to it.
fn answer_draft(state: &State<'_, AppState>, text: &str, source: &str) -> Result<Option<AskReply>, String> {
    let mut asked = state.asked.lock().map_err(|_| "state poisoned")?;
    let Some(phrase) = asked.take() else { return Ok(None) };
    let said = budget_ai::voice::confirmation(text);
    let mut open = state.drafts.lock().map_err(|_| "state poisoned")?;
    let Some(at) = open.iter().rposition(|d| d.phrase == phrase) else { return Ok(None) };
    let reply = |t: &str, logged: bool| AskReply { text: t.into(), draft: None, items: Vec::new(), answered: Some(phrase.clone()), logged };
    match said {
        Some(true) => {
            let d = open.remove(at);
            drop(open);
            match log_open(state, &d.items, source) {
                Ok(n) => Ok(Some(reply(if n > 1 { "Logged all of them." } else { "Logged." }, true))),
                Err(e) => Ok(Some(AskReply { answered: None, ..reply(&format!("I couldn't log that: {e}."), false) })),
            }
        }
        Some(false) => {
            open.remove(at);
            Ok(Some(reply("Okay, I didn't log it.", false)))
        }
        None => Ok(None),
    }
}

/// One turn of the conversation, typed or spoken (§9A.5). Rules pick the data tool, the model
/// only what they miss; the answer is worded by the model behind the number guard, or is the
/// tool's own template. A spend becomes a draft that is saved only on a yes.
pub(crate) fn converse(app: &AppHandle, text: &str, source: &str, on_sentence: &mut dyn FnMut(&str)) -> Result<AskReply, String> {
    use budget_ai::intent::Ask;
    use budget_ai::runtime::TextModel as _;
    use budget_db::tools::{self, Period};
    let state = app.state::<AppState>();
    let feature = if source == "voice" { "voice" } else { "chat" };
    let _scope = diag::scope(feature);
    let t0 = std::time::Instant::now();
    let mut say = |r: AskReply| {
        for s in budget_ai::reply::sentences(&r.text) {
            on_sentence(&s);
        }
        r
    };
    let asked = state.asked.lock().map_err(|_| "state poisoned")?.clone();
    if let Some(r) = answer_draft(&state, text, if source == "voice" { "voice" } else { "manual" })? {
        return Ok(say(r));
    }
    let text = text.to_string();
    let mut model = patience::Patient::new(app, feature, if source == "voice" { patience::SPOKEN } else { patience::TYPED });
    let mut history = state.history.lock().map_err(|_| "state poisoned")?;
    // Rules pick the tool first; the model only for what they miss (§9A.1 rule 1).
    let pick = budget_ai::toolcall::choose(&mut model, &text);
    let tool = format!("{pick:?}");
    diag::emit(
        budget_db::diag::Event::new(feature, "route", if pick.is_some() { "ok" } else { "low_confidence" })
            .ms(t0.elapsed().as_millis() as i64)
            .data(serde_json::json!({ "tool": tool, "model": model.available() }))
            .text(serde_json::json!({ "question": text })),
    );
    let answer = with_db(&state, |db| {
        let c = db.conn();
        let n = now(db);
        let cal = calendar();
        let p = |t: &str| Period::from_token(t).ok_or_else(|| "unknown period".to_string());
        let a = match pick {
            Some(Ask::SpendTotal { period, group, category }) => tools::spend_total(c, n, &cal, p(period)?, group, category),
            Some(Ask::Compare { a, b }) => tools::compare_periods(c, n, &cal, p(a)?, p(b)?),
            Some(Ask::List { period }) => tools::list_transactions(c, n, &cal, p(period)?),
            Some(Ask::SafeToSpend) => tools::safe_to_spend(c, n, &cal),
            Some(Ask::BudgetStatus) => tools::budget_status(c, n, &cal),
            Some(Ask::LoanStatus) => tools::loan_status(c, n),
            Some(Ask::WhySafe) => tools::why_safe(c, n, &cal),
            Some(Ask::WhatIf { extra, each }) => tools::what_if(c, n, extra, each, &text),
            None => return Ok(None),
        };
        a.map(Some).map_err(|e| e.to_string())
    })?;
    let Some(answer) = answer else {
        // Not a question but a spend ("250 jollibee hati"): a draft for Quick add, where the
        // user checks it and taps Save. Nothing is saved from the chat itself (§9A.5).
        let items: Vec<QuickText> = with_db(&state, |db| {
            Ok(budget_ai::quickadd::split_items(&text).iter().map(|p| quick_text(db.conn(), &mut model, p)).collect())
        })?;
        if !items.is_empty() && items.iter().all(|i| !i.amount_text.is_empty() && i.category_id.is_some()) {
            let list: Vec<String> = items.iter().map(|i| format!("{} {}", i.amount_display, i.category_label.clone().unwrap_or_default())).collect();
            let text_out = format!("Got it. Log {}?", list.join(" and "));
            if let (Ok(mut open), Ok(mut asked)) = (state.drafts.lock(), state.asked.lock()) {
                open.retain(|d| d.phrase != text);
                open.push(OpenDraft { phrase: text.clone(), items: items.clone() });
                let extra = open.len().saturating_sub(10);
                open.drain(..extra);
                *asked = Some(text.clone());
            }
            return Ok(say(AskReply { text: text_out, draft: Some(text), items, answered: None, logged: false }));
        }
        // Not an answer to "Log these?" either (a misheard "oo"): ask once more, never guess.
        if let Some(phrase) = asked.filter(|p| state.drafts.lock().is_ok_and(|d| d.iter().any(|x| x.phrase == *p))) {
            if let Ok(mut a) = state.asked.lock() {
                *a = Some(phrase);
            }
            return Ok(say(AskReply { text: "I didn't catch that. Should I log it, yes or no?".into(), draft: None, items: Vec::new(), answered: None, logged: false }));
        }
        return Ok(say(AskReply {
            text: "I can answer about spending (today, this week, this month, by group), what's safe to spend, your budget today and your loans. To log a spend, type it like \"250 jollibee\".".into(),
            draft: None,
            items: Vec::new(),
            answered: None,
            logged: false,
        }));
    };
    // The model words the facts; the guard checks each sentence; the template is the fallback.
    let facts = answer.facts.clone().with(&budget_ai::guard::Facts::from_text(&answer.template));
    // Checked sentences stream to the chat as they are written (§9A.5).
    let t1 = std::time::Instant::now();
    let reply = budget_ai::reply::write(&mut model, &text, &facts, &answer.template, &history, on_sentence);
    diag::emit(reply_event(feature, "answer", &reply, model.available(), &answer.template, t1));
    let model_name = model.name().to_string();
    with_db(&state, |db| {
        budget_db::aimodels::log_turn(db.conn(), now(db), source, &model_name, &text, &tool, &reply.text, reply.by_model, reply.guarded).map_err(|e| e.to_string())
    })?;
    history.push(budget_ai::reply::Turn { user: text, reply: reply.text.clone() });
    let keep = history.len().saturating_sub(budget_ai::reply::HISTORY);
    history.drain(..keep);
    Ok(AskReply { text: reply.text, draft: None, items: Vec::new(), answered: None, logged: false })
}

#[tauri::command]
fn preview_spend(state: State<'_, AppState>, amount_text: String, share: String) -> Result<SpendPreview, String> {
    with_db(&state, |db| {
        views::preview_spend(db.conn(), now(db), &calendar(), &amount_text, share_bp(share_mode(&share))).map_err(|e| e.to_string())
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExpenseInput {
    amount_text: String,
    category_id: i64,
    account_id: i64,
    share: String,
    note: Option<String>,
    tag_key: Option<String>,
    place: Option<String>,
    fuel: Option<FuelInput>,
    online: Option<OnlineInput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FuelInput {
    liters_text: String,
    odometer_text: String,
    full_tank: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OnlineInput {
    platform_id: i64,
    shipping_text: String,
    discount_text: String,
    cod: bool,
    bnpl: Option<BnplInput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BnplInput {
    installment_text: String,
    term: u32,
}

/// Saves a confirmed Quick add entry (the user pressed Save). Returns "spent" or
/// "cod" (a COD order counted on delivery).
#[tauri::command]
fn add_expense(state: State<'_, AppState>, input: ExpenseInput) -> Result<String, String> {
    if let Some(k) = input.tag_key.as_deref() {
        if k != "pickup_run" && k != "weekend_outing" {
            return Err("unknown tag".into());
        }
    }
    let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_mut().ok_or("database not open")?;
    let at = now(db).timestamp();
    budget_db::repo::add_quick_expense(db.conn_mut(), &budget_db::repo::QuickExpense {
        occurred_at: at,
        amount_text: &input.amount_text,
        category_id: input.category_id,
        account_id: input.account_id,
        share: share_mode(&input.share),
        note: input.note.as_deref().filter(|n| !n.trim().is_empty()),
        tag_key: input.tag_key.as_deref(),
        place: input.place.as_deref(),
        fuel: input.fuel.as_ref().map(|f| budget_db::repo::FuelDetails { liters_text: &f.liters_text, odometer_text: &f.odometer_text, full_tank: f.full_tank }),
        online: input.online.as_ref().map(|o| budget_db::repo::OnlineDetails {
            platform_id: o.platform_id, shipping_text: &o.shipping_text, discount_text: &o.discount_text, cod: o.cod,
            bnpl: o.bnpl.as_ref().map(|b| budget_db::repo::BnplTerms { installment_text: &b.installment_text, term: b.term }),
        }),
    })
    .map(|s| match s {
        budget_db::repo::Saved::Transaction(_) => "spent".to_string(),
        budget_db::repo::Saved::CodOrder(_) => "cod".to_string(),
    })
    .inspect(|kind| {
        diag::emit(budget_db::diag::Event::new("quick_add", "save", "ok").data(serde_json::json!({
            "kind": kind, "share": input.share, "tag": input.tag_key, "fuel": input.fuel.is_some(), "online": input.online.is_some(), "note": input.note.as_deref().is_some_and(|n| !n.trim().is_empty())
        })))
    })
    .inspect_err(|e| diag::emit(budget_db::diag::Event::new("quick_add", "save", "validation_fail").error("save", e.to_string())))
    .map_err(|e| e.to_string())
}

/// Confirmed side income (commission, freelance, other); returns the event id for its plan.
#[tauri::command]
fn add_side_income(state: State<'_, AppState>, amount_text: String, account_id: i64, kind: String, note: Option<String>) -> Result<i64, String> {
    let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_mut().ok_or("database not open")?;
    let at = now(db).timestamp();
    let note = note.filter(|n| !n.trim().is_empty());
    budget_db::repo::add_side_income(db.conn_mut(), at, &amount_text, account_id, &kind, note.as_deref()).map_err(|e| e.to_string())
}

/// A confirmed transfer between my accounts (card payments included).
#[tauri::command]
fn add_transfer(state: State<'_, AppState>, amount_text: String, from: i64, to: i64) -> Result<i64, String> {
    with_db(&state, |db| budget_db::repo::add_transfer(db.conn(), now(db).timestamp(), &amount_text, from, to).map_err(|e| e.to_string()))
}

#[tauri::command]
fn cod_delivered(state: State<'_, AppState>, order_id: i64) -> Result<(), String> {
    let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_mut().ok_or("database not open")?;
    let at = now(db).timestamp();
    budget_db::repo::cod_delivered(db.conn_mut(), order_id, at).map(|_| ()).map_err(|e| e.to_string())
}

/// A confirmed refund on a paid online order (blank amount = the rest of it).
#[tauri::command]
fn refund_order(state: State<'_, AppState>, order_id: i64, amount_text: String) -> Result<(), String> {
    let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_mut().ok_or("database not open")?;
    let at = now(db).timestamp();
    budget_db::repo::refund_order(db.conn_mut(), order_id, &amount_text, at).map_err(|e| e.to_string())
}

#[tauri::command]
fn cod_cancelled(state: State<'_, AppState>, order_id: i64) -> Result<(), String> {
    with_db(&state, |db| budget_db::repo::cod_cancelled(db.conn(), order_id).map_err(|e| e.to_string()))
}

#[tauri::command]
fn settings_view(state: State<'_, AppState>) -> Result<budget_db::settings::SettingsView, String> {
    with_db(&state, |db| budget_db::settings::view_at(db.conn(), budget_core::time::local_date(now(db))).map_err(|e| e.to_string()))
}

#[tauri::command]
fn update_account(state: State<'_, AppState>, id: i64, name: String, purpose: String, insured: bool) -> Result<(), String> {
    with_db(&state, |db| budget_db::settings::update_account(db.conn(), id, &name, &purpose, insured).map_err(|e| e.to_string()))
}

#[tauri::command]
fn add_account(state: State<'_, AppState>, name: String, kind: String, purpose: String, insured: bool, balance_text: String) -> Result<i64, String> {
    with_db(&state, |db| budget_db::settings::add_account(db.conn(), &name, &kind, &purpose, insured, &balance_text).map_err(|e| e.to_string()))
}

#[tauri::command]
fn archive_account(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    with_db(&state, |db| budget_db::settings::archive_account(db.conn(), id).map_err(|e| e.to_string()))
}

#[tauri::command]
fn update_schedule(state: State<'_, AppState>, id: i64, start_day: u32, end_day: u32, amount_text: String) -> Result<(), String> {
    with_db(&state, |db| budget_db::settings::update_schedule(db.conn(), id, start_day, end_day, &amount_text).map_err(|e| e.to_string()))
}

#[tauri::command]
fn save_bill(state: State<'_, AppState>, id: Option<i64>, name: String, category_id: i64, amount_text: String, due_day: u32) -> Result<i64, String> {
    with_db(&state, |db| budget_db::settings::save_bill(db.conn(), id, &name, category_id, &amount_text, due_day).map_err(|e| e.to_string()))
}

#[tauri::command]
fn remove_bill(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    with_db(&state, |db| budget_db::settings::remove_bill(db.conn(), id).map_err(|e| e.to_string()))
}

#[tauri::command]
fn set_rate(state: State<'_, AppState>, id: i64, rate_text: String) -> Result<(), String> {
    with_db(&state, |db| budget_db::settings::set_rate(db.conn(), id, &rate_text, budget_core::time::local_date(now(db))).map_err(|e| e.to_string()))
}

#[tauri::command]
fn add_pocket(state: State<'_, AppState>, account_id: i64, name: String, target_text: String) -> Result<i64, String> {
    with_db(&state, |db| budget_db::settings::add_pocket(db.conn(), account_id, &name, &target_text).map_err(|e| e.to_string()))
}

#[tauri::command]
fn remove_pocket(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    with_db(&state, |db| budget_db::settings::remove_pocket(db.conn(), id).map_err(|e| e.to_string()))
}

#[tauri::command]
fn moto_view(state: State<'_, AppState>) -> Result<Option<budget_db::moto::MotoView>, String> {
    with_db(&state, |db| budget_db::moto::view(db.conn(), budget_core::time::local_date(now(db))).map_err(|e| e.to_string()))
}

#[tauri::command]
fn set_service_amount(state: State<'_, AppState>, id: i64, amount_text: String) -> Result<(), String> {
    with_db(&state, |db| budget_db::moto::set_service_amount(db.conn(), id, &amount_text).map_err(|e| e.to_string()))
}

#[tauri::command]
fn service_done(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    with_db(&state, |db| budget_db::moto::service_done(db.conn(), id, budget_core::time::local_date(now(db))).map_err(|e| e.to_string()))
}

#[tauri::command]
fn set_category_active(state: State<'_, AppState>, id: i64, active: bool) -> Result<(), String> {
    with_db(&state, |db| budget_db::settings::set_category_active(db.conn(), id, active).map_err(|e| e.to_string()))
}

#[tauri::command]
fn add_loan(state: State<'_, AppState>, input: budget_db::onboarding::LoanInput) -> Result<i64, String> {
    with_db(&state, |db| budget_db::loanbook::add_loan(db.conn(), &input, budget_core::time::local_date(now(db))).map_err(|e| e.to_string()))
}

#[tauri::command]
fn add_card(state: State<'_, AppState>, input: budget_db::onboarding::CardInput) -> Result<i64, String> {
    with_db(&state, |db| {
        let today = budget_core::time::local_date(now(db));
        budget_db::loanbook::add_card(db.conn(), &input, today).map_err(|e| e.to_string())
    })
}

#[tauri::command]
fn update_loan(state: State<'_, AppState>, id: i64, lender: String, purpose: String, installment_text: String, due_day: u32) -> Result<(), String> {
    with_db(&state, |db| budget_db::loanbook::update_loan(db.conn(), id, &lender, &purpose, &installment_text, due_day).map_err(|e| e.to_string()))
}

/// The user confirmed an installment was paid (amount blank = the installment).
#[tauri::command]
fn pay_installment(state: State<'_, AppState>, loan_id: i64, account_id: i64, amount_text: String) -> Result<(), String> {
    let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_mut().ok_or("database not open")?;
    let at = now(db).timestamp();
    budget_db::loanbook::pay_installment(db.conn_mut(), loan_id, account_id, &amount_text, at).map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn set_borrowed(state: State<'_, AppState>, loan_id: i64, amount_text: String) -> Result<(), String> {
    with_db(&state, |db| budget_db::loanbook::set_borrowed(db.conn(), loan_id, &amount_text).map_err(|e| e.to_string()))
}

#[tauri::command]
fn add_statement(state: State<'_, AppState>, card_id: i64, balance_text: String, minimum_text: String) -> Result<(), String> {
    with_db(&state, |db| budget_db::repo::add_statement(db.conn(), card_id, &balance_text, &minimum_text, budget_core::time::local_date(now(db))).map_err(|e| e.to_string()))
}

#[tauri::command]
fn mark_loan_paid(state: State<'_, AppState>, loan_id: i64) -> Result<(), String> {
    with_db(&state, |db| budget_db::loanbook::mark_paid(db.conn(), loan_id).map_err(|e| e.to_string()))
}

#[tauri::command]
fn goals_view(state: State<'_, AppState>) -> Result<budget_db::goals::GoalsView, String> {
    with_db(&state, |db| {
        let today = budget_core::time::local_date(now(db));
        // Score any finished month first (§5.4); events surface through the view's state.
        budget_db::ladder_run::run_monthly(db.conn(), today).map_err(|e| e.to_string())?;
        budget_db::goals::view(db.conn(), today).map_err(|e| e.to_string())
    })
}

/// The user took the smaller step offered after two misses.
#[tauri::command]
fn accept_smaller_step(state: State<'_, AppState>) -> Result<(), String> {
    with_db(&state, |db| budget_db::goals::accept_smaller_step(db.conn(), budget_core::time::local_date(now(db))).map_err(|e| e.to_string()))
}

/// The user confirmed every debt is entered (Level 0).
#[tauri::command]
fn confirm_debts(state: State<'_, AppState>) -> Result<(), String> {
    with_db(&state, |db| budget_db::goals::confirm_debts(db.conn()).map_err(|e| e.to_string()))
}

#[tauri::command]
fn needs_onboarding(state: State<'_, AppState>) -> Result<bool, String> {
    with_db(&state, |db| budget_db::onboarding::needs_onboarding(db.conn()).map_err(|e| e.to_string()))
}

/// Saves the onboarding answers (the user pressed "Save and start").
#[tauri::command]
fn finish_onboarding(state: State<'_, AppState>, input: budget_db::onboarding::OnboardingInput) -> Result<(), String> {
    let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_mut().ok_or("database not open")?;
    let today = budget_core::time::local_date(now(db));
    budget_db::onboarding::apply(db.conn_mut(), &input, today).map_err(|e| e.to_string())
}

/// Debug builds only: load the design fixtures into an empty database and pin the clock
/// to the design's moment (Fri 18 Dec 2026, 5:45 PM), for screenshots against the designs.
#[tauri::command]
fn load_demo_data(state: State<'_, AppState>) -> Result<bool, String> {
    if !cfg!(debug_assertions) {
        return Err("not available in release builds".into());
    }
    let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_mut().ok_or("database not open")?;
    let has: bool = db
        .conn()
        .query_row("SELECT EXISTS(SELECT 1 FROM transactions)", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if has {
        return Ok(false);
    }
    budget_db::fixtures::load_design_state(db).map_err(|e| e.to_string())?;
    let at = budget_core::time::manila_to_unix(budget_db::fixtures::design_today(), 17, 45).ok_or("bad time")?;
    budget_db::repo::set_setting(db.conn(), "demo_now", &at.to_string()).map_err(|e| e.to_string())?;
    budget_db::onboarding::mark_onboarded(db.conn()).map_err(|e| e.to_string())?;
    Ok(true)
}

/// A payment message from the capture plugin, a share, or pasted by the user.
/// Returns "auto", "pending", "duplicate" or "ignored".
#[tauri::command]
fn ingest_capture(state: State<'_, AppState>, source: String, sender: String, text: String) -> Result<String, String> {
    if !matches!(source.as_str(), "notification" | "sms" | "share") {
        return Err("unknown source".into());
    }
    let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_mut().ok_or("database not open")?;
    let at = now(db).timestamp();
    use budget_db::capture::Outcome;
    budget_db::capture::ingest(db.conn_mut(), &source, &sender, &text, at)
        .inspect(|o| diag::emit(capture_event(&source, &sender, &text, o)))
        .map(|o| match o {
            Outcome::AutoLogged { .. } => "auto",
            Outcome::Pending(_) => "pending",
            Outcome::Duplicate(_) => "duplicate",
            Outcome::Ignored => "ignored",
        }.to_string())
        .map_err(|e| e.to_string())
}

/// The capture parser's decision for one message (§9C).
fn capture_event(source: &str, sender: &str, text: &str, o: &budget_db::capture::Outcome) -> budget_db::diag::Event {
    use budget_db::capture::Outcome;
    let (outcome, status) = match o {
        Outcome::AutoLogged { .. } => ("auto_logged", "ok"),
        Outcome::Pending(_) => ("pending", "low_confidence"),
        Outcome::Duplicate(_) => ("duplicate_merged", "ok"),
        Outcome::Ignored => ("ignored", "ok"),
    };
    budget_db::diag::Event::new("capture", "ingest", status)
        .data(serde_json::json!({ "source": source, "sender": sender, "outcome": outcome }))
        .text(serde_json::json!({ "message": text }))
}

/// Takes everything the capture plugin queued while the app was closed and logs it.
/// Returns how many were auto-logged and how many wait for a tap.
#[tauri::command]
async fn drain_captures<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>) -> Result<(usize, usize, usize), String> {
    let items = capture::drain(&app).await?;
    let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_mut().ok_or("database not open")?;
    let at = now(db).timestamp();
    let (mut auto, mut pending, mut nothing) = (0, 0, 0);
    let mut unknown = Vec::new();
    for q in items {
        let source = if matches!(q.source.as_str(), "notification" | "sms" | "share") { q.source.as_str() } else { "share" };
        let o = budget_db::capture::ingest(db.conn_mut(), source, &q.sender, &q.text, at)
            .inspect_err(|e| diag::emit(budget_db::diag::Event::new("capture", "ingest", "error").error("db", e.to_string())))
            .map_err(|e| e.to_string())?;
        match o {
            budget_db::capture::Outcome::AutoLogged { .. } => auto += 1,
            budget_db::capture::Outcome::Pending(_) => pending += 1,
            budget_db::capture::Outcome::Ignored => {
                if let Some(u) = budget_core::capture::unknown(&q.sender, &q.text) {
                    unknown.push((source.to_string(), q, u));
                    continue;
                }
                // The user shared this on purpose, so say that nothing was found in it.
                nothing += usize::from(source == "share");
            }
            budget_db::capture::Outcome::Duplicate(_) => {}
        }
        diag::emit(capture_event(source, &q.sender, &q.text, &o));
    }
    drop(slot);
    if !unknown.is_empty() {
        read_unknown(app, unknown, at);
    }
    Ok((auto, pending, nothing))
}

/// Wordings the rules don't know (§9B.1): the model says which way the money went, on a
/// background thread because it can take seconds. The entry waits in the inbox either way.
fn read_unknown<R: Runtime>(app: AppHandle<R>, items: Vec<(String, capture::Queued, budget_core::capture::Unknown)>, at: i64) {
    std::thread::spawn(move || {
        let st = app.state::<AppState>();
        for (source, q, u) in items {
            let t0 = std::time::Instant::now();
            let (parsed, by) = match st.model.lock() {
                Ok(mut m) => budget_ai::capture::read(m.as_mut(), u, &q.text),
                Err(_) => budget_ai::capture::read(&mut budget_ai::runtime::NoModel, u, &q.text),
            };
            let o = match parsed {
                None => budget_db::capture::Outcome::Ignored,
                Some(p) => {
                    let Ok(mut slot) = st.db.lock() else { return };
                    let Some(db) = slot.as_mut() else { return };
                    match budget_db::capture::ingest_parsed(db.conn_mut(), &source, &q.sender, &q.text, at, p) {
                        Ok(o) => o,
                        Err(e) => {
                            diag::emit(budget_db::diag::Event::new("capture", "ingest", "error").error("db", e.to_string()));
                            continue;
                        }
                    }
                }
            };
            diag::emit(capture_event(&source, &q.sender, &q.text, &o));
            diag::emit(budget_db::diag::Event::new("capture", "unknown_wording", "ok")
                .data(serde_json::json!({ "source": source, "read_by": by, "ms": t0.elapsed().as_millis() as u64 })));
        }
        let _ = app.emit("captures", ());
    });
}

#[tauri::command]
async fn capture_status<R: Runtime>(app: AppHandle<R>) -> Result<capture::CaptureStatus, String> {
    capture::status(&app).await
}

#[tauri::command]
async fn allow_sms_capture<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    capture::request_sms(&app).await
}

#[tauri::command]
async fn open_capture_settings<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    capture::open_settings(&app).await
}

#[tauri::command]
fn inbox_view(state: State<'_, AppState>) -> Result<budget_db::capture::InboxView, String> {
    with_db(&state, |db| budget_db::capture::inbox(db.conn(), now(db).timestamp()).map_err(|e| e.to_string()))
}

#[tauri::command]
fn undo_auto(state: State<'_, AppState>, capture: i64) -> Result<(), String> {
    let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_mut().ok_or("database not open")?;
    budget_db::capture::undo_auto(db.conn_mut(), capture).map_err(|e| e.to_string())
}

#[tauri::command]
fn confirm_capture(state: State<'_, AppState>, capture: i64, category_id: i64, account_id: i64) -> Result<(), String> {
    let mut slot = state.db.lock().map_err(|_| "state poisoned")?;
    let db = slot.as_mut().ok_or("database not open")?;
    budget_db::capture::confirm_pending(db.conn_mut(), capture, category_id, account_id).map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn ignore_capture(state: State<'_, AppState>, capture: i64) -> Result<(), String> {
    with_db(&state, |db| budget_db::capture::ignore_pending(db.conn(), capture).map_err(|e| e.to_string()))
}

/// Recomputes the next two weeks of reminders and hands them to the alarm plugin.
/// Called when the app opens and after changes; reminder texts carry no amounts.
#[tauri::command]
async fn sync_reminders<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>) -> Result<usize, String> {
    let (list, home) = with_db(&state, |db| {
        let (c, n) = (db.conn(), now(db));
        // A finished month is scored here too, so a new level is celebrated on opening the app.
        budget_db::ladder_run::run_monthly(c, budget_core::time::local_date(n)).map_err(|e| e.to_string())?;
        let mut list = budget_db::reminders::upcoming(c, n, 14).map_err(|e| e.to_string())?;
        list.extend(budget_db::pushes::plan(c, n, &calendar(), &list).map_err(|e| e.to_string())?);
        Ok((list, views::home(c, n, &calendar()).map_err(|e| e.to_string())?))
    })?;
    let _ = widget(&app, &home).await;
    alarms::schedule(&app, &list)
        .await
        .inspect_err(|e| diag::emit(budget_db::diag::Event::new("reminders", "sync", "error").error("alarm_plugin", e.clone())))?;
    diag::emit(budget_db::diag::Event::new("reminders", "sync", "ok").data(serde_json::json!({ "count": list.len() })));
    Ok(list.len())
}

/// The widget's word for today and one line without amounts.
async fn widget<R: Runtime>(app: &AppHandle<R>, home: &views::HomeView) -> Result<(), String> {
    use budget_core::status::Status;
    if !home.has_data {
        return alarms::widget_status(app, "", "", "Budget", "Log your first spend").await;
    }
    let line = match home.status.key {
        Status::Act => "Something needs you today",
        Status::Over => "Over pace: open for one fix",
        Status::Watch => "A little ahead of pace",
        Status::Win => "Well under pace this pay period",
        _ => "On pace this pay period",
    };
    let key = serde_json::to_value(home.status.key).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    alarms::widget_status(app, &key, &home.status.icon, &home.status.word, line).await
}

/// What a tile, the widget or a notification asked for: "talk", "add" or a coach line,
/// which counts as acted on.
#[tauri::command]
async fn take_open<R: Runtime>(app: AppHandle<R>, state: State<'_, AppState>) -> Result<Option<String>, String> {
    let Some(target) = alarms::take_open(&app).await? else { return Ok(None) };
    if let Some(kind) = target.strip_prefix("nudge:") {
        with_db(&state, |db| budget_db::pushes::opened(db.conn(), now(db), kind).map_err(|e| e.to_string()))?;
    }
    Ok(matches!(target.as_str(), "talk" | "add").then_some(target))
}

#[tauri::command]
fn next_celebration(state: State<'_, AppState>) -> Result<Option<budget_db::journey::Celebration>, String> {
    with_db(&state, |db| budget_db::journey::next_celebration(db.conn()).map_err(|e| e.to_string()))
}

#[tauri::command]
fn celebration_seen(state: State<'_, AppState>, key: String) -> Result<(), String> {
    with_db(&state, |db| budget_db::journey::celebration_seen(db.conn(), &key).map_err(|e| e.to_string()))
}

#[tauri::command]
fn use_skip(state: State<'_, AppState>) -> Result<(), String> {
    with_db(&state, |db| budget_db::journey::use_skip(db.conn()).map_err(|e| e.to_string()))
}

#[tauri::command]
fn stop_rollover(state: State<'_, AppState>) -> Result<(), String> {
    with_db(&state, |db| budget_db::journey::stop_rollover(db.conn()).map_err(|e| e.to_string()))
}

/// Why the emergency fund was used; blank when it wasn't an emergency.
#[tauri::command]
fn answer_refill(state: State<'_, AppState>, reason: String) -> Result<(), String> {
    with_db(&state, |db| {
        let n = now(db);
        budget_db::journey::answer_refill(db.conn(), budget_core::time::local_date(n), n.timestamp(), &reason).map_err(|e| e.to_string())
    })
}

#[tauri::command]
async fn allow_notifications<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    alarms::request_permission(&app).await
}

#[tauri::command]
async fn lock_status<R: Runtime>(app: AppHandle<R>) -> Result<secure::LockStatus, String> {
    secure::lock_status(&app).await
}

#[tauri::command]
async fn unlock<R: Runtime>(app: AppHandle<R>) -> Result<secure::UnlockResult, String> {
    use budget_db::diag::Event;
    let r = secure::authenticate(&app).await;
    diag::emit(match &r {
        Ok(u) => {
            let e = Event::new("app_lock", "unlock", if u.ok { "ok" } else { "cancelled" }).data(serde_json::json!({ "method": u.method }));
            match &u.error {
                Some(m) => e.message(m.clone()),
                None => e,
            }
        }
        Err(e) => Event::new("app_lock", "unlock", "error").error("plugin", e.clone()),
    });
    r
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(secure::init())
        .plugin(alarms::init())
        .plugin(capture::init())
        .plugin(scanner::init())
        .plugin(voice::init())
        .plugin(diag::init())
        .plugin(files::init())
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![format_peso, app_info, open_db, lock_status, unlock, home_view, load_demo_data, quick_add_view, parse_quick_text, ask, log_draft, voice::voice_start, voice::voice_stop, voice::voice_mute, voice::voice_status, voice::voice_set_key, voice::voice_clear_key, voice::voice_set_cap, preview_spend, add_expense, loans_view, today_view, pickup_nothing_bought, settle_shared, cards_view, insights_view, transactions_view, delete_transaction, update_expense, mark_income_received, skip_income, payday_plan, needs_onboarding, finish_onboarding, add_loan, add_card, update_loan, pay_installment, mark_loan_paid, set_borrowed, add_statement, goals_view, confirm_debts, accept_smaller_step, add_side_income, add_transfer, cod_delivered, cod_cancelled, refund_order, settings_view, update_account, add_account, archive_account, update_schedule, save_bill, remove_bill, moto_view, service_done, set_service_amount, set_rate, add_pocket, remove_pocket, set_category_active, sync_reminders, take_open, next_celebration, celebration_seen, use_skip, stop_rollover, answer_refill, allow_notifications, files::backup_create, files::backup_status, files::backup_pick, files::backup_inspect, files::backup_restore, files::csv_export, files::csv_pick, files::csv_preview, files::csv_import, files::reports_view, files::payoff_view, files::annual_view, ingest_capture, drain_captures, capture_status, allow_sms_capture, open_capture_settings, inbox_view, undo_auto, confirm_capture, ignore_capture, coach_why, receipt_draft, save_receipt, scanner::scan_receipt, ai::models_view, ai::download_model, ai::pause_download, ai::remove_model, ai::use_model, diag::diag_log, diag::diag_view, diag::diag_clear, diag::diag_export, diag::diag_selftest])
        .run(tauri::generate_context!())
        .expect("error while running the app");
}
