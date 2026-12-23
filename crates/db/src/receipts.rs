//! Receipts into spending (PLAN §9A.3): OCR rows → `budget_core::receipt` → category per
//! item → buckets (discount spread to the centavo) → a confirm screen → one expense per
//! bucket. Every saved receipt keeps its rows, the rules' reading and what the user confirmed
//! in `ai_extractions`, so corrections become training examples (§9A.1 rule 4).

use std::collections::HashMap;

use budget_core::Centavos;
use budget_core::receipt::{Field, Receipt, read, spread_discount};
use budget_core::time::{manila, manila_to_unix};
use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc, Weekday};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::error::Result;
use crate::repo::{self, NewTransaction};
use crate::views::peso;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemView {
    pub row: usize,
    pub name: String,
    pub qty: u32,
    pub amount_text: String,
    pub category_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bucket {
    pub category_id: Option<i64>,
    pub label: String,
    pub amount_text: String,
    /// The amount as keypad text, for editing.
    pub amount_input: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftView {
    pub merchant: String,
    pub date: Option<String>,
    /// The day it will be saved on (YYYY-MM-DD): the receipt's, or today when none was read
    /// or it failed its check. The user can change it.
    pub date_input: String,
    /// The latest day the date field allows.
    pub today: String,
    pub total_text: String,
    pub discount_text: Option<String>,
    pub items: Vec<ItemView>,
    pub buckets: Vec<Bucket>,
    /// Fields that failed a check (total, items, vat, change, date), to highlight.
    pub bad: Vec<&'static str>,
    /// pickup_run on a weekday 4–7 PM, weekend_outing on a weekend (§9A.3), else none.
    pub tag_key: Option<&'static str>,
    /// "3.254 L at ₱61.45/L" on a fuel receipt; saved to the fuel log with the expense.
    pub fuel_text: Option<String>,
    /// The account the receipt says it was paid from (a GCash or Maya line, or cash
    /// tendered), when there is one; else the user's default stays.
    pub account_id: Option<i64>,
}

fn field_key(f: Field) -> &'static str {
    match f {
        Field::Total => "total",
        Field::Items => "items",
        Field::Vat => "vat",
        Field::Change => "change",
        Field::Date => "date",
        Field::Fuel => "fuel",
    }
}

fn input_text(c: Centavos) -> String {
    let (w, f) = (c.get() / 100, c.get() % 100);
    if f == 0 { w.to_string() } else { format!("{w}.{f:02}") }
}

/// The category for an item: the merchant's when it is a single-purpose shop (a gas station,
/// a fast-food chain, a pharmacy), else the item's own words, else none (the user picks).
/// A supermarket's rice and coffee are groceries, not a meal or a coffee out.
fn category_for(conn: &Connection, merchant: &str, item: &str) -> Option<i64> {
    let shop = budget_core::capture::guess_category(merchant);
    let key = shop
        .filter(|k| *k != "groceries" && *k != "snacks")
        .or_else(|| budget_ai::quickadd::parse(item).category.filter(|k| shop != Some("groceries") || !matches!(*k, "meal" | "coffee" | "restaurant")))
        .or(shop);
    key.and_then(|k| repo::category_id(conn, k).ok())
}

fn label(conn: &Connection, id: Option<i64>) -> String {
    id.and_then(|i| conn.query_row("SELECT name FROM categories WHERE id = ?1", [i], |r| r.get::<_, String>(0)).ok())
        .unwrap_or_else(|| "Pick a category".into())
}

pub fn tag_for(at: DateTime<Utc>) -> Option<&'static str> {
    let l = at.with_timezone(&manila());
    match l.weekday() {
        Weekday::Sat | Weekday::Sun => Some("weekend_outing"),
        _ if (16..19).contains(&l.hour()) => Some("pickup_run"),
        _ => None,
    }
}

/// Reads OCR rows into a draft for the confirm screen. Nothing is saved.
pub fn draft(conn: &Connection, rows: &[String], now: DateTime<Utc>) -> Result<DraftView> {
    let today = now.with_timezone(&manila()).date_naive();
    draft_from(conn, read(rows, today), now, &HashMap::new())
}

/// A draft from a reading made elsewhere (the vision chain's, after the number rule).
/// `placed`: category keys the model gave for items the rules can't place, by item name.
pub fn draft_from(conn: &Connection, r: Receipt, now: DateTime<Utc>, placed: &HashMap<String, &str>) -> Result<DraftView> {
    let merchant = r.merchant.clone().unwrap_or_else(|| "Receipt".into());
    let items: Vec<ItemView> = r
        .items
        .iter()
        .map(|i| ItemView {
            row: i.row,
            name: i.name.clone(),
            qty: i.qty,
            amount_text: peso(i.amount),
            category_id: category_for(conn, &merchant, &i.name).or_else(|| placed.get(&i.name).and_then(|k| repo::category_id(conn, k).ok())),
        })
        .collect();
    // Buckets: items after the discount, summed per category, in order of first appearance.
    let mut buckets: Vec<(Option<i64>, Centavos)> = Vec::new();
    if r.items.is_empty() {
        if let Some(t) = r.total {
            buckets.push((category_for(conn, &merchant, ""), t));
        }
    } else {
        let paid = spread_discount(&r.items.iter().map(|i| i.amount).collect::<Vec<_>>(), r.discount);
        for (it, amt) in items.iter().zip(paid) {
            match buckets.iter_mut().find(|b| b.0 == it.category_id) {
                Some(b) => b.1 += amt,
                None => buckets.push((it.category_id, amt)),
            }
        }
    }
    let date = r.date.map(|d| d.format("%b %-d, %Y").to_string());
    let today = now.with_timezone(&manila()).date_naive();
    let day = r.date.filter(|_| !r.bad.contains(&Field::Date)).unwrap_or(today);
    Ok(DraftView {
        date_input: day.to_string(),
        today: today.to_string(),
        merchant,
        date,
        total_text: r.total.map(peso).unwrap_or_else(|| "—".into()),
        discount_text: (r.discount.get() > 0).then(|| peso(r.discount)),
        buckets: buckets
            .into_iter()
            .filter(|b| b.1.get() > 0)
            .map(|(id, a)| Bucket { category_id: id, label: label(conn, id), amount_text: peso(a), amount_input: input_text(a) })
            .collect(),
        items,
        bad: r.bad.iter().map(|f| field_key(*f)).collect(),
        // Receipts are scanned soon after paying, so the scan time stands in for the purchase time.
        tag_key: tag_for(now),
        fuel_text: r.fuel.filter(|_| !r.bad.contains(&Field::Fuel)).map(|f| {
            let p = f.price_per_liter.get();
            format!("{}.{:03} L at ₱{}.{:02}/L", f.milliliters / 1000, f.milliliters % 1000, p / 100, p % 100)
        }),
        account_id: r.payment.and_then(|p| paid_from(conn, p)),
    })
}

/// The account a payment line points to: the only active account of that kind (by name for
/// e-wallets, by type for cash). None when it is ambiguous.
fn paid_from(conn: &Connection, payment: &str) -> Option<i64> {
    let ids: Vec<i64> = match payment {
        "cash" => {
            let mut st = conn.prepare("SELECT id FROM accounts WHERE active = 1 AND type = 'cash'").ok()?;
            st.query_map([], |r| r.get(0)).ok()?.filter_map(|r| r.ok()).collect()
        }
        "gcash" | "maya" | "shopeepay" => {
            let mut st = conn.prepare("SELECT id FROM accounts WHERE active = 1 AND type = 'ewallet' AND lower(replace(name, ' ', '')) LIKE '%' || ?1 || '%'").ok()?;
            st.query_map([payment], |r| r.get(0)).ok()?.filter_map(|r| r.ok()).collect()
        }
        _ => Vec::new(),
    };
    (ids.len() == 1).then(|| ids[0])
}

/// A bucket as the user confirmed it.
pub struct Confirmed {
    pub category_id: i64,
    pub amount: Centavos,
}

/// Saves the confirmed buckets as expenses and keeps the whole reading for training.
/// `day` is the purchase day the user confirmed; None or today means now.
pub fn save(
    conn: &mut Connection,
    now: DateTime<Utc>,
    day: Option<NaiveDate>,
    rows: &[String],
    merchant: &str,
    account_id: i64,
    buckets: &[Confirmed],
    tag_key: Option<&str>,
    model_name: &str,
) -> Result<Vec<i64>> {
    let draft = draft(conn, rows, now)?;
    let today = now.with_timezone(&manila()).date_naive();
    let read_back = read(rows, today);
    // Only a fuel line that passed its check, and only once (the first fuel bucket).
    let mut fuel = read_back.fuel.filter(|_| !read_back.bad.contains(&Field::Fuel));
    let fuel_cat = repo::category_id(conn, "fuel").ok();
    // An earlier day has no known hour: noon, and the tag that fits that day rather than the
    // hour of the scan.
    let (spent_at, tag_key) = match day.filter(|d| *d < today).and_then(|d| manila_to_unix(d, 12, 0)) {
        Some(s) => (s, DateTime::from_timestamp(s, 0).and_then(tag_for)),
        None => (now.timestamp(), tag_key),
    };
    let tx = conn.transaction()?;
    let at = now.timestamp();
    let mut ids = Vec::new();
    for b in buckets.iter().filter(|b| b.amount.get() > 0) {
        let mut t = NewTransaction::expense(spent_at, b.amount, account_id, b.category_id);
        t.merchant = Some(merchant);
        t.source = "receipt";
        let id = repo::insert_transaction(&tx, &t)?;
        if let Some(k) = tag_key {
            if let Ok(tag) = repo::tag_id(&tx, k) {
                tx.execute("INSERT INTO transaction_tags (transaction_id, tag_id) VALUES (?1, ?2)", params![id, tag])?;
            }
        }
        // A fuel receipt's liters and pump price go to the fuel log (km/L, cost per km, §4A.4).
        if let Some(f) = (Some(b.category_id) == fuel_cat).then(|| fuel.take()).flatten() {
            let vehicle: i64 = match tx.query_row("SELECT id FROM vehicles WHERE active = 1 ORDER BY id LIMIT 1", [], |r| r.get(0)).optional()? {
                Some(v) => v,
                None => {
                    tx.execute("INSERT INTO vehicles (name) VALUES ('Motorcycle')", [])?;
                    tx.last_insert_rowid()
                }
            };
            tx.execute(
                "INSERT INTO fuel_logs (transaction_id, vehicle_id, milliliters, price_per_liter, full_tank) VALUES (?1, ?2, ?3, ?4, 0)",
                params![id, vehicle, f.milliliters, f.price_per_liter.get()],
            )?;
        }
        ids.push(id);
    }
    let rules = serde_json::to_string(&draft).unwrap_or_default();
    let fin = serde_json::json!({
        "merchant": merchant,
        "account_id": account_id,
        "buckets": buckets.iter().map(|b| serde_json::json!({"category_id": b.category_id, "amount": b.amount.get()})).collect::<Vec<_>>(),
    })
    .to_string();
    tx.execute(
        "INSERT INTO ai_extractions (source, ocr_rows_json, model_name, model_output_json, validation_errors_json, final_record_json, transaction_ids, created_at)
         VALUES ('receipt', ?1, ?7, ?2, ?3, ?4, ?5, ?6)",
        params![
            serde_json::to_string(rows).unwrap_or_default(),
            rules,
            serde_json::to_string(&draft.bad).unwrap_or_default(),
            fin,
            serde_json::to_string(&ids).unwrap_or_default(),
            at,
            model_name
        ],
    )?;
    tx.commit()?;
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::load_design_state;
    use crate::{Db, DbKey};

    fn at(d: u32, h: u32) -> DateTime<Utc> {
        let s = manila_to_unix(chrono::NaiveDate::from_ymd_opt(2026, 12, d).unwrap(), h, 0).unwrap();
        DateTime::from_timestamp(s, 0).unwrap()
    }

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
    }

    #[test]
    fn receipt_to_buckets_and_saved_with_its_reading() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([8; 32])).unwrap();
        let ids = load_design_state(&mut db).unwrap();
        let rows = lines(
            "MERCURY DRUG
             12/17/2026
             Biogesic 500mg 10s 45.00
             Ascof Forte 120.00
             SC/PWD Discount 33.00
             TOTAL 132.00",
        );
        let d = draft(db.conn(), &rows, at(18, 17)).unwrap();
        assert!(d.bad.is_empty(), "{:?}", d.bad);
        assert_eq!(d.buckets.len(), 1);
        assert_eq!((d.buckets[0].label.as_str(), d.buckets[0].amount_text.as_str()), ("Medicine", "₱132"));
        assert_eq!(d.discount_text.as_deref(), Some("₱33"));
        assert_eq!(d.tag_key, Some("pickup_run"));

        // A supermarket isn't single-purpose: item words decide (ice cream → snacks), the
        // rest falls back to the shop (groceries).
        let g = lines("PUREGOLD QI CENTRAL\n12/18/2026\nCoke 1.5L 85.00\nIce cream 120.00\nTOTAL 205.00");
        let gd = draft(db.conn(), &g, at(18, 12)).unwrap();
        assert_eq!(gd.buckets.iter().map(|b| b.label.as_str()).collect::<Vec<_>>().len(), 2);

        // A supermarket's rice and 3-in-1 are groceries, not a meal and a coffee out.
        let s = draft(db.conn(), &lines("PUREGOLD PRICE CLUB\n12/18/2026\nRICE DINORADO 5KG 325.00\nCOFFEE 3IN1 10S 138.00\nTOTAL 463.00"), at(18, 12)).unwrap();
        assert_eq!(s.buckets.iter().map(|b| b.amount_text.as_str()).collect::<Vec<_>>(), ["₱463"]);
        assert_eq!(s.buckets[0].category_id, repo::category_id(db.conn(), "groceries").ok());

        // Items the rules can't place take the model's category; their figures don't move.
        let odd = lines("ZXQ TRADING\n12/18/2026\nWidgetron 85.00\nFlimflam 120.00\nTOTAL 205.00");
        let today = at(18, 12).with_timezone(&manila()).date_naive();
        let none = draft(db.conn(), &odd, at(18, 12)).unwrap();
        assert!(none.items.iter().all(|i| i.category_id.is_none()));
        let placed = HashMap::from([(none.items[0].name.clone(), "household")]);
        let some = draft_from(db.conn(), read(&odd, today), at(18, 12), &placed).unwrap();
        assert_eq!(some.buckets.iter().map(|b| (b.label.as_str(), b.amount_text.as_str())).collect::<Vec<_>>(), [("Household supplies", "₱85"), ("Pick a category", "₱120")]);

        // Saving: one expense per bucket, tagged, and the reading kept for training.
        let cat = d.buckets[0].category_id.unwrap();
        let tids = save(db.conn_mut(), at(18, 17), None, &rows, &d.merchant, ids.gcash, &[Confirmed { category_id: cat, amount: Centavos(13_200) }], d.tag_key, "rules").unwrap();
        assert_eq!(tids.len(), 1);
        let c = db.conn();
        let (src, amt): (String, i64) = c.query_row("SELECT source, amount FROM transactions WHERE id = ?1", [tids[0]], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((src.as_str(), amt), ("receipt", 13_200));
        let n: i64 = c.query_row("SELECT COUNT(*) FROM ai_extractions WHERE source = 'receipt' AND ocr_rows_json LIKE '%Biogesic%'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn a_receipt_is_saved_on_its_own_day() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([8; 32])).unwrap();
        let ids = load_design_state(&mut db).unwrap();
        let rows = lines("PUREGOLD\n12/16/2026\nCoke 1.5L 85.00\nTOTAL 85.00");
        let d = draft(db.conn(), &rows, at(18, 17)).unwrap();
        assert_eq!((d.date_input.as_str(), d.today.as_str()), ("2026-12-16", "2026-12-18"));
        let cat = d.buckets[0].category_id.unwrap();
        let mut put = |day: Option<NaiveDate>| -> (i64, i64) {
            let t = save(db.conn_mut(), at(18, 17), day, &rows, "PUREGOLD", ids.gcash, &[Confirmed { category_id: cat, amount: Centavos(8_500) }], d.tag_key, "rules").unwrap();
            db.conn()
                .query_row("SELECT t.occurred_at, (SELECT COUNT(*) FROM transaction_tags g WHERE g.transaction_id = t.id) FROM transactions t WHERE id = ?1", [t[0]], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
        };
        // Wednesday noon, and not the pickup run just because it was scanned at 5 PM.
        assert_eq!(put(NaiveDate::from_ymd_opt(2026, 12, 16)), (at(16, 12).timestamp(), 0));
        // Today keeps the time of the scan and its tag; a future day is never saved.
        assert_eq!(put(NaiveDate::from_ymd_opt(2026, 12, 18)), (at(18, 17).timestamp(), 1));
        assert_eq!(put(NaiveDate::from_ymd_opt(2026, 12, 30)), (at(18, 17).timestamp(), 1));
        // No date, or one that fails its check: today.
        for r in ["PUREGOLD\nCoke 85.00\nTOTAL 85.00", "PUREGOLD\n12/16/2020\nCoke 85.00\nTOTAL 85.00"] {
            assert_eq!(draft(db.conn(), &lines(r), at(18, 17)).unwrap().date_input, "2026-12-18");
        }
    }

    #[test]
    fn fuel_receipt_fills_the_fuel_log_and_the_account() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([8; 32])).unwrap();
        let ids = load_design_state(&mut db).unwrap();
        let rows: Vec<String> = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/receipts/fuel.rows.txt"))
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        let d = draft(db.conn(), &rows, at(18, 8)).unwrap();
        assert!(d.bad.is_empty(), "{:?}", d.bad);
        assert_eq!(d.fuel_text.as_deref(), Some("3.254 L at ₱61.45/L"));
        assert_eq!((d.buckets.len(), d.buckets[0].label.as_str()), (1, "Motorcycle fuel"));
        // Paid in cash: the design state has one cash wallet.
        let cash: i64 = db.conn().query_row("SELECT id FROM accounts WHERE type = 'cash' AND active = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(d.account_id, Some(cash));
        let cat = d.buckets[0].category_id.unwrap();
        let t = save(db.conn_mut(), at(18, 8), None, &rows, &d.merchant, cash, &[Confirmed { category_id: cat, amount: Centavos(20_000) }], None, "lfm3-vl-2b").unwrap();
        let (ml, ppl): (i64, i64) =
            db.conn().query_row("SELECT milliliters, price_per_liter FROM fuel_logs WHERE transaction_id = ?1", [t[0]], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((ml, ppl), (3_254, 6_145));
        // A GCash line points at the GCash wallet.
        let g = lines("JOLLIBEE\n12/18/2026\nYUMBURGER 45.00\nTOTAL 45.00\nGCASH 45.00");
        assert_eq!(draft(db.conn(), &g, at(18, 12)).unwrap().account_id, Some(ids.gcash));
    }
}
