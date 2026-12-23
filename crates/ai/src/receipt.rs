//! Receipt reading chain (PLAN §9A.3). ML Kit reads every receipt and the Rust rules check
//! it; a vision model (LFM3-VL-2B first, Qwen3.5-2B as the fallback) reads the image with
//! ML Kit's rows as a hint and returns JSON.
//!
//! **The number rule:** a figure a model read is accepted only if ML Kit read the same
//! digits for it, or if Rust's checks pass with the model's figures. Anything else is
//! flagged on the confirm screen; a model never fills in a number on its own. With no model
//! (or every model failing) the rules' reading stands, with its bad fields named.

use std::time::Instant;

use budget_core::Centavos;
use budget_core::money::parse_amount;
use budget_core::receipt::{self, Field, Fuel, Item, Receipt};
use chrono::NaiveDate;
use serde_json::Value;

use crate::runtime::{GenStats, ModelError, Request, TextModel, VisionModel, VisionRequest};

pub const SYSTEM: &str = "You read Philippine store receipts from a photo. Copy what is printed; never calculate, round or guess a figure. \
Amounts are written as on the receipt with two decimals, e.g. \"1,250.00\". Use null for anything not printed. \
items: one entry per purchased line (not totals, VAT, payment or change lines), qty 1 unless a quantity is printed. \
discount: the sum of every discount or LESS line (senior citizen, PWD, LESS VAT). \
payment: how it was paid when printed (cash, gcash, maya, card). \
fuel_liters and fuel_price: only on a fuel receipt, the liters and the price per liter as printed. \
The OCR rows below come from a text reader and may contain misreads; the photo wins.";

/// What a store receipt can hold, with the meaning spelled out: with bare keys from the full
/// list Qwen3.5-2B filed a notebook under fuel (22 Dec, `examples/place.rs`).
const PLACE_KEYS: &[&str] = &["groceries", "snacks", "meal", "coffee", "medicine", "household", "mobile_load", "moto_maintenance", "gadgets", "mall_shopping", "hobbies"];

const PLACE: &str = "You sort items from a Philippine store receipt. For each item give one category, or null when the text doesn't say what it is.
groceries: rice, meat, fish, vegetables, eggs, canned goods, noodles, cooking ingredients
snacks: chips, biscuits, candy, ice cream, bread, soft drinks, juice
meal: cooked food, rice meals
coffee: coffee, milk tea
medicine: medicine, vitamins, bandages
household: soap, shampoo, detergent, tissue, batteries, light bulbs, kitchen things
mobile_load: phone load, SIM
moto_maintenance: engine oil, spark plugs, motorcycle parts
gadgets: chargers, cables, earphones, electronics
mall_shopping: clothes, shoes, bags, school and office supplies, toys
hobbies: sports, books, games
Reply with JSON only.
Example items:
i0: Corned beef 175g
i1: Ballpen black
i2: QT-0091
i3: Tide powder 60g
Answer: {\"i0\":\"groceries\",\"i1\":\"mall_shopping\",\"i2\":null,\"i3\":\"household\"}";

/// Items asked about in one go; the rest wait for the user's pick.
const PLACE_MAX: usize = 12;

/// Categories for items the keyword rules can't place (PLAN §9A.3 step 4). Only a category
/// key from the list can come back, never a figure, and the user still confirms every bucket.
/// No model, a timeout or a bad answer: `None`, and the screen asks.
pub fn place(model: &mut dyn TextModel, merchant: &str, items: &[&str]) -> Vec<Option<&'static str>> {
    let mut out = vec![None; items.len()];
    let n = items.len().min(PLACE_MAX);
    if n == 0 || !model.available() {
        return out;
    }
    let list = PLACE_KEYS.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(",");
    let props = (0..n).map(|i| format!("\"i{i}\":{{\"enum\":[{list},null]}}")).collect::<Vec<_>>().join(",");
    let req = (0..n).map(|i| format!("\"i{i}\"")).collect::<Vec<_>>().join(",");
    let schema = format!("{{\"type\":\"object\",\"properties\":{{{props}}},\"required\":[{req}],\"additionalProperties\":false}}");
    let lines = items[..n].iter().enumerate().map(|(i, t)| format!("i{i}: {}", t.chars().take(60).collect::<String>())).collect::<Vec<_>>().join("\n");
    let prompt = format!("Store: {merchant}\nItems:\n{lines}\nAnswer:");
    let r = Request { system: PLACE, prompt: &prompt, json_schema: Some(&schema), max_tokens: 24 * n as u32 + 8, max_ms: 15_000 };
    let Some(v) = model.complete(&r, &mut |_| {}).ok().and_then(|o| serde_json::from_str::<Value>(o.trim()).ok()) else { return out };
    for (i, slot) in out.iter_mut().enumerate().take(n) {
        *slot = v[format!("i{i}")].as_str().and_then(|k| PLACE_KEYS.iter().find(|c| **c == k).copied());
    }
    out
}

/// The reading the model must return (grammar-constrained). Every key is required, null
/// allowed, so a small model can't skip one (the M6 bake-off lesson).
pub const SCHEMA: &str = r#"{"type":"object","properties":{
"merchant":{"type":["string","null"]},
"date":{"type":["string","null"],"description":"YYYY-MM-DD"},
"items":{"type":"array","items":{"type":"object","properties":{"label":{"type":"string"},"qty":{"type":"integer"},"amount":{"type":"string","pattern":"^[0-9,]+\\.[0-9]{2}$"}},"required":["label","qty","amount"]}},
"subtotal":{"type":["string","null"]},
"discount":{"type":["string","null"]},
"total":{"type":["string","null"]},
"vatable":{"type":["string","null"]},
"vat":{"type":["string","null"]},
"vat_exempt":{"type":["string","null"]},
"cash":{"type":["string","null"]},
"change":{"type":["string","null"]},
"payment":{"enum":["cash","gcash","maya","card",null]},
"fuel_liters":{"type":["string","null"]},
"fuel_price":{"type":["string","null"]}
},"required":["merchant","date","items","subtotal","discount","total","vatable","vat","vat_exempt","cash","change","payment","fuel_liters","fuel_price"]}"#;

/// Per-step time limit. A 2B vision model on a phone CPU needs several seconds for the image
/// alone; past this the chain moves on. On a real phone an 8-item receipt takes 21 s to read
/// the image and about 30 s to write, so 45 s always cut it off.
pub const MAX_MS: u64 = 90_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strategy {
    /// The owner's chain (§9A.3): the vision model reads every receipt, ML Kit cross-checks.
    VisionFirst,
    /// For the bake-off: ML Kit + rules first, vision only when a check fails.
    RulesFirst,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StepStatus {
    /// The reading passed every check.
    Ok,
    /// Read, but checks failed for these fields even after the number rule.
    ChecksFailed(Vec<Field>),
    /// The output wasn't the JSON asked for.
    BadOutput(String),
    Error(String),
    Timeout,
    /// No model for this step (not downloaded, or not loaded).
    Unavailable,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// "rules" or the model's name.
    pub by: String,
    pub status: StepStatus,
    pub ms: u64,
    pub stats: Option<GenStats>,
    /// The model's raw output, for the diagnostics log (owner's text: redactable).
    pub raw: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// The figures to show; `bad` names every field to fix on the confirm screen.
    pub receipt: Receipt,
    /// Who the accepted figures come from: "rules" or a model's name.
    pub source: String,
    /// Fields where a model's figure was taken because ML Kit read the same digits.
    pub from_model: Vec<&'static str>,
    pub steps: Vec<Step>,
}

/// The prompt: ML Kit's rows, numbered.
pub fn prompt(rows: &[String]) -> String {
    let mut p = String::from("OCR rows:\n");
    for (i, r) in rows.iter().enumerate() {
        p.push_str(&format!("{}. {}\n", i + 1, r));
    }
    p.push_str("\nReturn the receipt as JSON.");
    p
}

/// Digits only: "1,250.00" → "125000".
fn digits(s: &str) -> String {
    s.chars().filter(char::is_ascii_digit).collect()
}

fn digits_of(c: Centavos) -> String {
    let v = c.get().abs();
    format!("{}{:02}", v / 100, v % 100)
}

/// Every digit string ML Kit read (per token), for the number rule.
fn ocr_digits(rows: &[String]) -> Vec<String> {
    rows.iter().flat_map(|r| r.split_whitespace().map(digits)).filter(|d| !d.is_empty()).collect()
}

fn amount(v: &Value) -> Option<Centavos> {
    v.as_str().and_then(|s| parse_amount(s.trim().trim_start_matches(['₱', 'P'])))
}

/// "3.254" → 3254 mL.
fn liters(v: &Value) -> Option<i64> {
    let s = v.as_str()?.trim().trim_end_matches(['L', 'l']).trim();
    let (w, f) = s.split_once('.').unwrap_or((s, ""));
    if f.len() > 3 || !w.chars().chain(f.chars()).all(|c| c.is_ascii_digit()) || w.is_empty() {
        return None;
    }
    Some(w.parse::<i64>().ok()? * 1000 + format!("{f:0<3}").parse::<i64>().ok()?)
}

/// The model's JSON as a receipt (no checks run yet). A printed or invented "0.00" VAT line
/// counts as no line, as the rules read it. Item rows point at the OCR row that
/// shows the same amount, else past the end (still unique, for the confirm screen's list).
pub fn parse_reading(json: &str, rows: &[String]) -> Result<Receipt, String> {
    let v: Value = serde_json::from_str(json.trim()).map_err(|e| e.to_string())?;
    let o = v.as_object().ok_or("not an object")?;
    let mut items = Vec::new();
    for (i, it) in o.get("items").and_then(Value::as_array).cloned().unwrap_or_default().iter().enumerate() {
        let label = it["label"].as_str().unwrap_or("");
        // LFM3-VL-2B copied TOTAL, CASH and VAT lines into the items on the host run.
        if receipt::is_summary_label(label) {
            continue;
        }
        let a = amount(&it["amount"]).ok_or("item amount")?;
        let d = digits_of(a);
        let row = rows.iter().position(|r| r.split_whitespace().any(|t| digits(t) == d)).filter(|r| !items.iter().any(|x: &Item| x.row == *r)).unwrap_or(rows.len() + i);
        items.push(Item { row, name: label.trim().to_string(), qty: it["qty"].as_u64().unwrap_or(1).clamp(1, 999) as u32, amount: a });
    }
    let date = o.get("date").and_then(Value::as_str).and_then(|d| NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").ok().or_else(|| receipt::date_in(d)));
    let total = o.get("total").and_then(amount).or_else(|| {
        let sub = o.get("subtotal").and_then(amount)?;
        Some(sub - o.get("discount").and_then(amount).unwrap_or(Centavos::ZERO))
    });
    let fuel = match (o.get("fuel_liters").and_then(liters), o.get("fuel_price").and_then(amount)) {
        (Some(ml), Some(p)) if !items.is_empty() => Some(Fuel { row: items[0].row, milliliters: ml, price_per_liter: p, amount: items[0].amount }),
        _ => None,
    };
    Ok(Receipt {
        merchant: o.get("merchant").and_then(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        date,
        receipt_no: None,
        items,
        total,
        vatable: o.get("vatable").and_then(amount).filter(|a| a.get() != 0),
        vat: o.get("vat").and_then(amount).filter(|a| a.get() != 0),
        vat_exempt: o.get("vat_exempt").and_then(amount).filter(|a| a.get() != 0),
        discount: o.get("discount").and_then(amount).unwrap_or(Centavos::ZERO),
        cash: o.get("cash").and_then(amount),
        change: o.get("change").and_then(amount),
        fuel,
        payment: match o.get("payment").and_then(Value::as_str) {
            Some("cash") => Some("cash"),
            Some("gcash") => Some("gcash"),
            Some("maya") => Some("maya"),
            Some("card") => Some("card"),
            _ => None,
        },
        bad: Vec::new(),
    })
}

/// The rules' reading with every model figure that ML Kit read too (same digits somewhere on
/// the receipt) put in; returns the fields taken from the model.
fn merge(ocr: &Receipt, m: &Receipt, seen: &[String]) -> (Receipt, Vec<&'static str>) {
    let read_by_ocr = |c: Centavos| seen.iter().any(|d| *d == digits_of(c));
    let mut f = ocr.clone();
    let mut took = Vec::new();
    let mut take = |name: &'static str, dst: &mut Option<Centavos>, src: Option<Centavos>| {
        if let Some(v) = src {
            if *dst != Some(v) && read_by_ocr(v) {
                *dst = Some(v);
                took.push(name);
            }
        }
    };
    take("total", &mut f.total, m.total);
    take("vatable", &mut f.vatable, m.vatable);
    take("vat", &mut f.vat, m.vat);
    take("vat_exempt", &mut f.vat_exempt, m.vat_exempt);
    take("cash", &mut f.cash, m.cash);
    take("change", &mut f.change, m.change);
    if m.discount != f.discount && m.discount.get() > 0 && read_by_ocr(m.discount) {
        f.discount = m.discount;
        took.push("discount");
    }
    // Items as a set: the model's list when ML Kit read every one of its amounts.
    if m.items != f.items && !m.items.is_empty() && m.items.iter().all(|i| read_by_ocr(i.amount)) {
        f.items = m.items.clone();
        took.push("items");
    }
    if f.date.is_none() {
        f.date = m.date;
    }
    if f.merchant.is_none() {
        f.merchant = m.merchant.clone();
    }
    f.payment = f.payment.or(m.payment);
    (f, took)
}

fn status_of(e: &ModelError) -> StepStatus {
    match e {
        ModelError::Timeout => StepStatus::Timeout,
        ModelError::Unavailable => StepStatus::Unavailable,
        ModelError::Failed(s) => StepStatus::Error(s.clone()),
    }
}

/// Reads a receipt: `rows` are ML Kit's rows, `image` the photo, `models` the vision chain in
/// order (LFM3-VL-2B, then Qwen3.5-2B). A model missing from the chain is simply skipped.
pub fn read(rows: &[String], image: &[u8], models: &mut [&mut dyn VisionModel], today: NaiveDate, strategy: Strategy) -> Reading {
    let t0 = Instant::now();
    let ocr = receipt::read(rows, today);
    let mut steps = vec![Step {
        by: "rules".into(),
        status: if ocr.bad.is_empty() { StepStatus::Ok } else { StepStatus::ChecksFailed(ocr.bad.clone()) },
        ms: t0.elapsed().as_millis() as u64,
        stats: None,
        raw: None,
    }];
    let rules_only = Reading { receipt: ocr.clone(), source: "rules".into(), from_model: Vec::new(), steps: Vec::new() };
    // A date alone isn't worth a minute of the vision model: the owner picks it on the screen.
    if strategy == Strategy::RulesFirst && ocr.bad.iter().all(|f| *f == Field::Date) {
        return Reading { steps, ..rules_only };
    }
    let seen = ocr_digits(rows);
    let p = prompt(rows);
    let mut best = rules_only;
    for m in models.iter_mut() {
        let t = Instant::now();
        let req = VisionRequest { system: SYSTEM, prompt: &p, image, json_schema: SCHEMA, max_tokens: 700, max_ms: MAX_MS };
        let out = m.read(&req);
        let ms = t.elapsed().as_millis() as u64;
        let stats = m.last_stats();
        let by = m.name().to_string();
        let raw = match out {
            Ok(s) => s,
            Err(e) => {
                steps.push(Step { by, status: status_of(&e), ms, stats, raw: None });
                continue;
            }
        };
        let mut c = match parse_reading(&raw, rows) {
            Ok(c) => c,
            Err(e) => {
                steps.push(Step { by, status: StepStatus::BadOutput(e), ms, stats, raw: Some(raw) });
                continue;
            }
        };
        receipt::check(&mut c, today);
        // The model's own figures pass every check: accepted (the number rule's second arm).
        if c.bad.is_empty() && c.total.is_some() {
            steps.push(Step { by: by.clone(), status: StepStatus::Ok, ms, stats, raw: Some(raw) });
            if c.merchant.is_none() {
                c.merchant = ocr.merchant.clone();
            }
            c.receipt_no = ocr.receipt_no.clone();
            return Reading { receipt: c, source: by, from_model: vec!["all"], steps };
        }
        // Otherwise only the figures ML Kit read too (the first arm), then the checks again.
        let (mut f, took) = merge(&ocr, &c, &seen);
        receipt::check(&mut f, today);
        let ok = f.bad.is_empty();
        steps.push(Step { by: by.clone(), status: if ok { StepStatus::Ok } else { StepStatus::ChecksFailed(f.bad.clone()) }, ms, stats, raw: Some(raw) });
        if f.bad.len() < best.receipt.bad.len() || ok {
            best = Reading { receipt: f, source: if took.is_empty() { "rules".into() } else { by }, from_model: took, steps: Vec::new() };
        }
        if ok {
            break;
        }
    }
    Reading { steps, ..best }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::Scripted;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 19).unwrap()
    }

    fn rows(s: &str) -> Vec<String> {
        s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
    }

    const GOOD: &str = r#"{"merchant":"JOLLIBEE","date":"2026-12-18","items":[{"label":"Chickenjoy","qty":2,"amount":"198.00"},{"label":"Coke","qty":1,"amount":"30.00"}],"subtotal":null,"discount":null,"total":"228.00","vatable":null,"vat":null,"vat_exempt":null,"cash":"500.00","change":"272.00","payment":"cash","fuel_liters":null,"fuel_price":null}"#;

    #[test]
    fn rules_first_skips_the_model_when_the_checks_pass() {
        let r = rows("JOLLIBEE\n12/18/2026\nChickenjoy 2 @ 99.00 198.00\nCoke 30.00\nTOTAL 228.00\nCASH 500.00\nCHANGE 272.00");
        let mut m = Scripted::new([GOOD]);
        let out = read(&r, b"img", &mut [&mut m], day(), Strategy::RulesFirst);
        assert_eq!((out.source.as_str(), out.receipt.bad.clone()), ("rules", vec![]));
        assert!(m.seen.is_empty());
        // Vision first reads it anyway (and agrees).
        let mut m = Scripted::new([GOOD]);
        let out = read(&r, b"img", &mut [&mut m], day(), Strategy::VisionFirst);
        assert_eq!(out.source, "scripted");
        assert_eq!(out.receipt.total, Some(Centavos(22_800)));
        assert!(m.seen[0].contains("5. TOTAL 228.00"), "{}", m.seen[0]);
    }

    #[test]
    fn a_missing_date_alone_does_not_wake_the_model() {
        let r = rows("JOLLIBEE\nChickenjoy 2 @ 99.00 198.00\nCoke 30.00\nTOTAL 228.00\nCASH 500.00\nCHANGE 272.00");
        let mut m = Scripted::new([GOOD]);
        let out = read(&r, b"img", &mut [&mut m], day(), Strategy::RulesFirst);
        assert!(m.seen.is_empty());
        assert_eq!(out.receipt.bad, vec![Field::Date], "still flagged for the owner");
        assert_eq!(out.receipt.total, Some(Centavos(22_800)));
    }

    #[test]
    fn a_misread_total_is_fixed_by_the_model_when_ml_kit_saw_the_digits() {
        // ML Kit lost the decimal point: the rules can't find a total.
        let r = rows("JOLLIBEE\n12/18/2026\nChickenjoy 2 @ 99.00 198.00\nCoke 30.00\nTOTAL 22800\nCASH 500.00\nCHANGE 272.00");
        assert!(receipt::read(&r, day()).bad.contains(&Field::Total));
        // The model reads 228.00, but also invents a wrong change: the checks fail on its
        // figures, so only the digits ML Kit read (22800) are taken.
        let wrong_change = GOOD.replace("\"272.00\"", "\"262.00\"");
        let mut m = Scripted::new([wrong_change.as_str()]);
        let out = read(&r, b"img", &mut [&mut m], day(), Strategy::VisionFirst);
        assert_eq!(out.receipt.total, Some(Centavos(22_800)));
        assert_eq!(out.receipt.change, Some(Centavos(27_200)), "the model's 262.00 was never read by ML Kit");
        assert_eq!(out.from_model, vec!["total"]);
        assert!(out.receipt.bad.is_empty(), "{:?}", out.receipt.bad);
    }

    #[test]
    fn the_model_places_items_but_only_in_known_categories() {
        let mut m = Scripted::new([r#"{"i0":"household","i1":"lottery","i2":null}"#, "not json"]);
        assert_eq!(place(&mut m, "ACE", &["Hammer", "Ticket", "???"]), [Some("household"), None, None]);
        assert_eq!(place(&mut m, "ACE", &["Hammer"]), [None]);
        assert_eq!(place(&mut crate::runtime::NoModel, "ACE", &["Hammer"]), [None]);
    }

    #[test]
    fn a_figure_no_one_can_back_is_flagged_never_filled_in() {
        // No total printed in a readable way, and the model makes one up that doesn't add up.
        let r = rows("SARI-SARI\n12/18/2026\nCoke 30.00\nBread 20.00\nTOTAL ?");
        let made_up = r#"{"merchant":"SARI-SARI","date":"2026-12-18","items":[{"label":"Coke","qty":1,"amount":"30.00"},{"label":"Bread","qty":1,"amount":"20.00"}],"subtotal":null,"discount":null,"total":"55.00","vatable":null,"vat":null,"vat_exempt":null,"cash":null,"change":null,"payment":null,"fuel_liters":null,"fuel_price":null}"#;
        let mut a = Scripted::new([made_up]);
        let mut b = Scripted::new(["TIMEOUT"]);
        let out = read(&r, b"img", &mut [&mut a, &mut b], day(), Strategy::VisionFirst);
        assert_eq!(out.receipt.total, None);
        assert!(out.receipt.bad.contains(&Field::Total));
        assert_eq!(out.source, "rules");
        let st: Vec<_> = out.steps.iter().map(|s| s.status.clone()).collect();
        assert_eq!(st[2], StepStatus::Timeout);
        assert!(matches!(st[1], StepStatus::ChecksFailed(_)));
    }

    #[test]
    fn the_fallback_model_reads_what_the_first_got_wrong() {
        let r = rows("JOLLIBEE\n12/18/2026\nChickenjoy 2 @ 99.00 198.00\nCoke 3O.00\nTOTAL 228.00");
        let mut a = Scripted::new(["not json"]);
        let mut b = Scripted::new([GOOD.replace("\"500.00\"", "null").replace("\"272.00\"", "null")]);
        let out = read(&r, b"img", &mut [&mut a, &mut b], day(), Strategy::RulesFirst);
        assert!(matches!(out.steps[1].status, StepStatus::BadOutput(_)));
        assert_eq!(out.steps[2].status, StepStatus::Ok);
        assert_eq!(out.receipt.items.len(), 2);
        assert!(out.receipt.bad.is_empty());
        // The schema keeps every key required.
        let s: Value = serde_json::from_str(SCHEMA).unwrap();
        assert_eq!(s["required"].as_array().unwrap().len(), s["properties"].as_object().unwrap().len());
    }

    #[test]
    fn reading_json_parses_fuel_and_points_items_at_rows() {
        let r = rows("PETRON\n12/16/2026\nXTRA ADVANCE 3.254L @ 61.45 200.00\nTOTAL 200.00");
        let j = r#"{"merchant":"PETRON","date":"2026-12-16","items":[{"label":"XTRA ADVANCE","qty":1,"amount":"200.00"}],"subtotal":null,"discount":null,"total":"200.00","vatable":null,"vat":null,"vat_exempt":null,"cash":null,"change":null,"payment":null,"fuel_liters":"3.254","fuel_price":"61.45"}"#;
        let m = parse_reading(j, &r).unwrap();
        assert_eq!(m.items[0].row, 2);
        // Summary lines the model copies into the items are dropped.
        let j2 = j.replace(r#"}],"subtotal""#, r#"},{"label":"TOTAL","qty":1,"amount":"200.00"},{"label":"CASH","qty":1,"amount":"200.00"}],"subtotal""#);
        assert_eq!(parse_reading(&j2, &r).unwrap().items.len(), 1);
        assert_eq!(m.fuel.map(|f| (f.milliliters, f.price_per_liter)), Some((3_254, Centavos(6_145))));
    }
}
