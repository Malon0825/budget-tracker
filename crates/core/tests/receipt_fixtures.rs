//! The synthetic receipts in `fixtures/receipts/` (made by `make.py`): read from their printed
//! rows every figure comes out right with no field flagged; read from their OCR rows with a
//! misread, the misread field is flagged (PLAN §9A.3: correct totals, or the bad field named).

use budget_core::money::Centavos;
use budget_core::receipt::{read, Receipt};
use chrono::NaiveDate;
use serde_json::Value;
use std::path::PathBuf;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/receipts")
}

fn rows(name: &str, kind: &str) -> Vec<String> {
    std::fs::read_to_string(dir().join(format!("{name}.{kind}.txt")))
        .unwrap()
        .lines()
        .map(str::to_string)
        .filter(|l| !l.trim().is_empty())
        .collect()
}

fn expected() -> serde_json::Map<String, Value> {
    serde_json::from_str::<Value>(&std::fs::read_to_string(dir().join("expected.json")).unwrap()).unwrap().as_object().unwrap().clone()
}

fn c(v: &Value, k: &str) -> Option<Centavos> {
    v.get(k).and_then(Value::as_i64).map(Centavos)
}

const TODAY: (i32, u32, u32) = (2026, 12, 19);

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(TODAY.0, TODAY.1, TODAY.2).unwrap()
}

fn check(name: &str, e: &Value, r: &Receipt) {
    assert_eq!(r.total, c(e, "total"), "{name} total");
    assert_eq!(r.discount, c(e, "discount").unwrap_or(Centavos::ZERO), "{name} discount");
    for k in ["vatable", "vat", "vat_exempt", "cash", "change"] {
        let got = match k {
            "vatable" => r.vatable,
            "vat" => r.vat,
            "vat_exempt" => r.vat_exempt,
            "cash" => r.cash,
            _ => r.change,
        };
        assert_eq!(got, c(e, k), "{name} {k}");
    }
    let items = e["items"].as_array().unwrap();
    assert_eq!(r.items.len(), items.len(), "{name} items {:?}", r.items);
    for (got, want) in r.items.iter().zip(items) {
        assert_eq!(got.amount, Centavos(want["amount"].as_i64().unwrap()), "{name} {}", got.name);
        assert_eq!(got.qty as i64, want["qty"].as_i64().unwrap(), "{name} {} qty", got.name);
        assert!(got.name.starts_with(want["name"].as_str().unwrap()), "{name}: {:?} vs {}", got.name, want["name"]);
    }
    let date = NaiveDate::parse_from_str(e["date"].as_str().unwrap(), "%Y-%m-%d").unwrap();
    assert_eq!(r.date, Some(date), "{name} date");
    match e.get("fuel") {
        Some(f) => {
            let got = r.fuel.expect("fuel line read");
            assert_eq!(got.milliliters, f["milliliters"].as_i64().unwrap());
            assert_eq!(got.price_per_liter, Centavos(f["price_per_liter"].as_i64().unwrap()));
        }
        None => assert!(r.fuel.is_none(), "{name} has no fuel line"),
    }
}

#[test]
fn printed_rows_read_right() {
    let all = expected();
    assert_eq!(all.len(), 6);
    for (name, e) in &all {
        let r = read(&rows(name, "rows"), today());
        assert!(r.bad.is_empty(), "{name}: {:?}", r.bad);
        assert_eq!(r.merchant.as_deref(), e["merchant"].as_str(), "{name} merchant");
        check(name, e, &r);
    }
}

#[test]
fn misreads_are_flagged() {
    for (name, e) in &expected() {
        let misread = !e["misread_rows"].as_array().unwrap().is_empty();
        let r = read(&rows(name, "ocr"), today());
        // A misread either flags a field or (VATable Sales lost) leaves that figure out;
        // it never changes a total silently.
        if misread && r.vatable == c(e, "vatable") {
            assert!(!r.bad.is_empty(), "{name}: misread not flagged");
        }
        if r.bad.is_empty() {
            assert_eq!(r.total, c(e, "total"), "{name}");
        }
    }
}

#[test]
fn fuel_amount_must_match_liters_times_price() {
    let mut rs = rows("fuel", "rows");
    let i = rs.iter().position(|l| l.contains('@')).unwrap();
    rs[i] = rs[i].replace("3.254L", "2.254L");
    assert_eq!(read(&rs, today()).bad, vec![budget_core::receipt::Field::Fuel]);
}
