//! Reports (PLAN §10 Phase 3, §4A): month on month, pay, weekdays against weekends, outings,
//! motorcycle, online orders, and paying debts off. Rust adds everything up and words it; the
//! screen only draws. A section with nothing to say is `None` or empty.

use std::collections::BTreeMap;

use budget_core::Centavos;
use budget_core::budget::share_bp;
use budget_core::calendar::{add_months, clamp_day};
use budget_core::fuel::{Fill, legs, total};
use budget_core::payoff::{Debt, Order, plan};
use budget_core::status::{Status, loan_burden_status};
use budget_core::time::{local_date_unix, manila, manila_to_unix};
use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::error::{DbError, Result};
use crate::repo::parse_date;
use crate::views::{StatusView, peso};

const MONTHS: i32 = 6;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bar {
    pub label: String,
    pub text: String,
    /// Length against the longest in its group.
    pub bp: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonthRow {
    pub label: String,
    /// This month isn't over yet.
    pub partial: bool,
    pub income: String,
    pub spent: String,
    /// Needs, motorcycle, wants, loans: heights against the biggest month.
    pub needs_bp: i64,
    pub moto_bp: i64,
    pub wants_bp: i64,
    pub loans_bp: i64,
    pub needs: String,
    pub moto: String,
    pub wants: String,
    pub loans: String,
    pub saved: String,
    /// Shares of the month's income; empty without income.
    pub burden_text: String,
    pub burden_status: StatusView,
    pub savings_rate_text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PayRow {
    pub label: String,
    pub text: String,
    pub status: StatusView,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outings {
    pub name: String,
    pub count_text: String,
    pub average_text: String,
    pub free_text: String,
    pub trend_text: String,
    pub parts: Vec<Bar>,
    pub places: Vec<Bar>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Moto {
    pub month_text: String,
    pub parts: Vec<Bar>,
    pub economy_text: String,
    pub warning: Option<String>,
    pub prices: Vec<Bar>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Online {
    pub share_text: String,
    pub platforms: Vec<Bar>,
    pub months: Vec<Bar>,
    pub shipping_text: String,
    pub pending_text: Option<String>,
    pub top: Vec<Bar>,
    pub spike_text: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fund {
    pub name: String,
    pub text: String,
    pub bp: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportsView {
    pub months: Vec<MonthRow>,
    pub month_note: String,
    pub income_mix: Vec<Bar>,
    pub pay: Vec<PayRow>,
    pub pay_note: String,
    pub week: Vec<Bar>,
    pub week_note: String,
    pub outings: Vec<Outings>,
    pub moto: Option<Moto>,
    pub online: Option<Online>,
    pub funds: Vec<Fund>,
}

fn at(d: NaiveDate) -> i64 {
    manila_to_unix(d, 0, 0).unwrap_or(0)
}

fn month_start(today: NaiveDate, back: i32) -> NaiveDate {
    let (y, m) = add_months(today.year(), today.month(), -back);
    clamp_day(y, m, 1)
}

fn one(conn: &Connection, sql: &str, from: i64, to: i64) -> Result<Centavos> {
    Ok(Centavos(conn.query_row(sql, params![from, to], |r| r.get(0))?))
}

fn pairs(conn: &Connection, sql: &str, from: i64, to: i64) -> Result<Vec<(String, Centavos)>> {
    let mut st = conn.prepare(sql)?;
    Ok(st.query_map(params![from, to], |r| Ok((r.get(0)?, Centavos(r.get(1)?))))?.collect::<std::result::Result<Vec<_>, _>>()?)
}

fn bars(rows: Vec<(String, Centavos)>) -> Vec<Bar> {
    let top = rows.iter().map(|r| r.1).max().unwrap_or(Centavos::ZERO);
    rows.into_iter().map(|(label, a)| Bar { label, text: peso(a), bp: share_bp(a, top) }).collect()
}

fn pct(bp: i64) -> String {
    format!("{}%", (bp + 50) / 100)
}

fn plural(n: i64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "₱1,100 more than" / "₱300 less than" / "the same as".
fn against(now: Centavos, before: Centavos) -> String {
    match now.cmp(&before) {
        std::cmp::Ordering::Greater => format!("{} more than", peso(now - before)),
        std::cmp::Ordering::Less => format!("{} less than", peso(before - now)),
        std::cmp::Ordering::Equal => "the same as".into(),
    }
}

const GROUPS: &str = "SELECT CASE WHEN t.loan_id IS NOT NULL OR g.key IN ('cash_loans','product_loans') THEN 'loans' WHEN g.key = 'motorcycle' THEN 'moto'
        WHEN c.kind = 'want' THEN 'wants' ELSE 'needs' END, SUM(t.my_share_amount)
    FROM transactions t LEFT JOIN categories c ON c.id = t.category_id LEFT JOIN category_groups g ON g.id = c.group_id
    WHERE t.type = 'expense' AND t.occurred_at >= ?1 AND t.occurred_at < ?2 GROUP BY 1";
const INCOME: &str = "SELECT COALESCE(SUM(amount), 0) FROM transactions WHERE type = 'income' AND online_order_id IS NULL AND occurred_at >= ?1 AND occurred_at < ?2";
const SAVED: &str = "SELECT COALESCE(SUM(t.amount), 0) FROM transactions t JOIN accounts a ON a.id = t.to_account_id
    WHERE t.type = 'transfer' AND a.type <> 'credit' AND a.purpose IN ('emergency','sinking','goal') AND t.occurred_at >= ?1 AND t.occurred_at < ?2";

fn groups(conn: &Connection, from: i64, to: i64) -> Result<BTreeMap<String, Centavos>> {
    Ok(pairs(conn, GROUPS, from, to)?.into_iter().collect())
}

/// The same days of last month, so a month in progress is compared fairly.
fn last_month_to_date(today: NaiveDate) -> (i64, i64) {
    let start = month_start(today, 1);
    let end = clamp_day(start.year(), start.month(), today.day()) + Duration::days(1);
    (at(start), at(end))
}

fn months(conn: &Connection, today: NaiveDate) -> Result<(Vec<MonthRow>, String)> {
    let mut raw = Vec::new();
    for back in (0..MONTHS).rev() {
        let start = month_start(today, back);
        let (from, to) = (at(start), at(month_start(today, back - 1)));
        let g = groups(conn, from, to)?;
        let v = |k: &str| g.get(k).copied().unwrap_or(Centavos::ZERO);
        raw.push((start, back == 0, [v("needs"), v("moto"), v("wants"), v("loans")], one(conn, INCOME, from, to)?, one(conn, SAVED, from, to)?));
    }
    // Months before the first entry aren't zero, they're unknown.
    while raw.len() > 1 && raw[0].2.iter().all(|a| a.get() == 0) && raw[0].3.get() == 0 && raw[0].4.get() == 0 {
        raw.remove(0);
    }
    let top = raw.iter().map(|r| r.2.iter().copied().sum::<Centavos>()).max().unwrap_or(Centavos::ZERO);
    let rows = raw
        .iter()
        .map(|(start, partial, [needs, moto, wants, loans], income, saved)| {
            let has = income.get() > 0;
            let burden = share_bp(*loans, *income);
            MonthRow {
                label: start.format("%b").to_string(),
                partial: *partial,
                income: peso(*income),
                spent: peso(*needs + *moto + *wants + *loans),
                needs_bp: share_bp(*needs, top),
                moto_bp: share_bp(*moto, top),
                wants_bp: share_bp(*wants, top),
                loans_bp: share_bp(*loans, top),
                needs: peso(*needs),
                moto: peso(*moto),
                wants: peso(*wants),
                loans: peso(*loans),
                saved: peso(*saved),
                burden_text: if has { pct(burden) } else { String::new() },
                burden_status: if has { loan_burden_status(burden).into() } else { Status::Learn.into() },
                savings_rate_text: if has { pct(share_bp(*saved, *income)) } else { String::new() },
            }
        })
        .collect();
    let (from, to) = last_month_to_date(today);
    let before = groups(conn, from, to)?;
    let now = groups(conn, at(month_start(today, 0)), at(today + Duration::days(1)))?;
    let note = if before.is_empty() {
        "Month-on-month changes show once there's a second month.".to_string()
    } else {
        let v = |m: &BTreeMap<String, Centavos>, k: &str| m.get(k).copied().unwrap_or(Centavos::ZERO);
        let (name, a, b) = [("Needs", "needs"), ("Motorcycle", "moto"), ("Wants", "wants"), ("Loan payments", "loans")]
            .into_iter()
            .map(|(n, k)| (n, v(&now, k), v(&before, k)))
            .max_by_key(|(_, a, b)| (a.get() - b.get()).abs())
            .unwrap_or(("Needs", Centavos::ZERO, Centavos::ZERO));
        format!("By day {}, the biggest change is {name}: {}, {} by this day in {}.", today.day(), peso(a), against(a, b), month_start(today, 1).format("%B"))
    };
    Ok((rows, note))
}

fn pay(conn: &Connection, today: NaiveDate) -> Result<(Vec<PayRow>, String)> {
    let mut st = conn.prepare(
        "SELECT s.name, e.expected_date, e.actual_date, e.actual_amount FROM income_events e JOIN income_schedules s ON s.id = e.schedule_id
         WHERE e.expected_date IS NOT NULL AND e.actual_date IS NOT NULL AND e.actual_date >= ?1 ORDER BY e.actual_date DESC LIMIT 24",
    )?;
    let raw = st
        .query_map([crate::repo::date_str(today - Duration::days(365))], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<i64>>(3)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let (mut rows, mut late, mut late_days) = (Vec::new(), 0, 0);
    for (name, exp, act, amount) in &raw {
        let (e, a) = (parse_date(exp)?, parse_date(act)?);
        let days = (a - e).num_days();
        if days > 0 {
            late += 1;
            late_days += days;
        }
        let when = match days {
            0 => "on time".to_string(),
            d if d > 0 => format!("{} late", plural(d, "day", "days")),
            d => format!("{} early", plural(-d, "day", "days")),
        };
        if rows.len() < 6 {
            rows.push(PayRow {
                label: format!("{name} · {}", a.format("%b %-d")),
                text: format!("{} · {when}", peso(Centavos(amount.unwrap_or(0)))),
                status: if days > 0 { Status::Watch } else { Status::Ok }.into(),
            });
        }
    }
    let n = raw.len() as i64;
    let note = if n == 0 {
        "Pay history shows here after you mark a payday received.".into()
    } else if late == 0 {
        format!("{} in the past year, none late.", plural(n, "payday", "paydays"))
    } else {
        let tenths = (late_days * 10 + late / 2) / late;
        format!("{late} of {} came late, by {}.{} days on average.", plural(n, "payday", "paydays"), tenths / 10, tenths % 10)
    };
    Ok((rows, note))
}

fn week(conn: &Connection, today: NaiveDate) -> Result<(Vec<Bar>, String)> {
    let first: Option<i64> = conn.query_row("SELECT MIN(occurred_at) FROM transactions WHERE type = 'expense' AND loan_id IS NULL", [], |r| r.get(0))?;
    let Some(first) = first.and_then(local_date_unix) else { return Ok((Vec::new(), String::new())) };
    let from = first.max(today - Duration::days(83));
    let (mut sums, mut days) = ([0_i64; 7], [0_i64; 7]);
    let mut d = from;
    while d <= today {
        days[d.weekday().num_days_from_monday() as usize] += 1;
        d += Duration::days(1);
    }
    let mut st = conn.prepare("SELECT occurred_at, my_share_amount FROM transactions WHERE type = 'expense' AND loan_id IS NULL AND occurred_at >= ?1 AND occurred_at < ?2")?;
    let mut rows = st.query(params![at(from), at(today + Duration::days(1))])?;
    while let Some(r) = rows.next()? {
        if let Some(d) = local_date_unix(r.get(0)?) {
            sums[d.weekday().num_days_from_monday() as usize] += r.get::<_, i64>(1)?;
        }
    }
    let avg = |r: std::ops::Range<usize>| {
        let n: i64 = days[r.clone()].iter().sum();
        Centavos(if n > 0 { sums[r].iter().sum::<i64>() / n } else { 0 })
    };
    let names = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let out = bars((0..7).map(|i| (names[i].to_string(), avg(i..i + 1))).collect());
    let (wd, we) = (avg(0..5), avg(5..7));
    let note = if days.iter().any(|n| *n == 0) {
        "Shows a full picture after one week of logging.".into()
    } else {
        format!("A weekend day costs {} on average, a weekday {}. Loan payments aren't counted.", peso(we), peso(wd))
    };
    Ok((out, note))
}

fn outing_part(key: &str) -> &'static str {
    match key {
        "cinema" => "Cinema",
        "restaurant" | "meal" => "Restaurants",
        "snacks" | "coffee" | "food_delivery" => "Snacks & coffee",
        "mall_shopping" | "online_shop" | "gadgets" | "groceries" | "household" => "Shopping",
        "fuel" | "parking" | "commute" => "Transport",
        _ => "Other",
    }
}

fn outings(conn: &Connection, today: NaiveDate, key: &str, name: &str) -> Result<Option<Outings>> {
    let from = today - Duration::days(89);
    let (a, b) = (crate::repo::date_str(from), crate::repo::date_str(today));
    // Spent outings by place, with what was tagged to each.
    let mut st = conn.prepare(
        "SELECT o.status, o.place, COALESCE((SELECT SUM(t.my_share_amount) FROM transaction_tags tt JOIN transactions t ON t.id = tt.transaction_id WHERE tt.outing_id = o.id AND t.type = 'expense'), 0)
         FROM outings o JOIN tags g ON g.id = o.tag_id WHERE g.key = ?1 AND o.date >= ?2 AND o.date <= ?3 AND o.status IN ('spent','no_spend')",
    )?;
    let raw = st
        .query_map(params![key, a, b], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, i64>(2)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if raw.is_empty() {
        return Ok(None);
    }
    let paid: Vec<_> = raw.iter().filter(|r| r.2 > 0).collect();
    let free = (raw.len() - paid.len()) as i64;
    let sum: i64 = paid.iter().map(|r| r.2).sum();
    let mut places: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for (_, p, amt) in &raw {
        if let Some(p) = p.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            let e = places.entry(p.to_string()).or_default();
            e.0 += 1;
            e.1 += amt;
        }
    }
    let mut places: Vec<_> = places.into_iter().collect();
    places.sort_by_key(|(_, (n, amt))| (-n, -amt));
    let most = places.first().map(|p| p.1.0).unwrap_or(1);
    let by_part = |from: i64, to: i64| -> Result<BTreeMap<&'static str, Centavos>> {
        let mut st = conn.prepare(
            "SELECT COALESCE(c.key, ''), SUM(t.my_share_amount) FROM transactions t JOIN transaction_tags tt ON tt.transaction_id = t.id JOIN tags g ON g.id = tt.tag_id
             LEFT JOIN categories c ON c.id = t.category_id WHERE g.key = ?1 AND t.type = 'expense' AND t.occurred_at >= ?2 AND t.occurred_at < ?3 GROUP BY 1",
        )?;
        let mut m = BTreeMap::new();
        let mut rows = st.query(params![key, from, to])?;
        while let Some(r) = rows.next()? {
            *m.entry(outing_part(&r.get::<_, String>(0)?)).or_insert(Centavos::ZERO) += Centavos(r.get(1)?);
        }
        Ok(m)
    };
    let mut parts: Vec<(String, Centavos)> = by_part(at(from), at(today + Duration::days(1)))?.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    parts.sort_by_key(|p| -p.1.get());
    let now = by_part(at(month_start(today, 0)), at(today + Duration::days(1)))?;
    let (lf, lt) = last_month_to_date(today);
    let last: Centavos = by_part(lf, lt)?.values().copied().sum();
    let this: Centavos = now.values().copied().sum();
    let mostly = now.iter().max_by_key(|(_, v)| **v).filter(|(_, v)| v.get() * 2 > this.get()).map(|(k, _)| format!(", mostly {}", k.to_lowercase())).unwrap_or_default();
    Ok(Some(Outings {
        name: name.into(),
        count_text: format!("{} in the last 90 days", plural(raw.len() as i64, "outing", "outings")),
        average_text: if paid.is_empty() { "Nothing spent".into() } else { format!("{} each when you spend", peso(Centavos(sum / paid.len() as i64))) },
        free_text: format!("{free} free"),
        trend_text: format!("{} this month{mostly}: {} by this day last month.", peso(this), against(this, last)),
        parts: bars(parts),
        places: places
            .into_iter()
            .take(4)
            .map(|(label, (n, amt))| Bar { label, text: format!("{} · {} each", plural(n, "visit", "visits"), peso(Centavos(amt / n))), bp: n * 10_000 / most.max(1) })
            .collect(),
    }))
}

fn moto(conn: &Connection, today: NaiveDate) -> Result<Option<Moto>> {
    let Some((vid, loan)): Option<(i64, Option<i64>)> =
        conn.query_row("SELECT id, loan_id FROM vehicles WHERE active = 1 ORDER BY id LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).optional()?
    else {
        return Ok(None);
    };
    let first: Option<i64> = conn.query_row(
        "SELECT MIN(t.occurred_at) FROM transactions t JOIN categories c ON c.id = t.category_id JOIN category_groups g ON g.id = c.group_id WHERE g.key = 'motorcycle' AND t.type = 'expense'",
        [],
        |r| r.get(0),
    )?;
    let Some(first) = first.and_then(local_date_unix) else { return Ok(None) };
    // The last 90 days (or since the first entry, at least a month) as a monthly average.
    let from = first.max(today - Duration::days(89));
    let days = ((today - from).num_days() + 1).max(30);
    let monthly = |c: Centavos| Centavos((c.get() as i128 * 30 / days as i128) as i64);
    let mut parts: Vec<(String, Centavos)> = pairs(
        conn,
        "SELECT CASE c.key WHEN 'fuel' THEN 'Fuel' WHEN 'parking' THEN 'Parking & tolls' WHEN 'moto_gear' THEN 'Gear' ELSE 'Maintenance & repairs' END, SUM(t.my_share_amount)
         FROM transactions t JOIN categories c ON c.id = t.category_id JOIN category_groups g ON g.id = c.group_id
         WHERE g.key = 'motorcycle' AND c.key NOT IN ('moto_registration','moto_insurance') AND t.type = 'expense' AND t.loan_id IS NULL AND t.occurred_at >= ?1 AND t.occurred_at < ?2 GROUP BY 1 ORDER BY 2 DESC",
        at(from),
        at(today + Duration::days(1)),
    )?
    .into_iter()
    .map(|(k, v)| (k, monthly(v)))
    .collect();
    // Yearly renewals, a twelfth a month: the cost set for them, else what was paid in a year.
    let set: i64 = conn.query_row("SELECT COALESCE(SUM(amount), 0) FROM service_items WHERE vehicle_id = ?1 AND interval_km IS NULL AND interval_months = 12", [vid], |r| r.get(0))?;
    let paid = one(
        conn,
        "SELECT COALESCE(SUM(t.my_share_amount), 0) FROM transactions t JOIN categories c ON c.id = t.category_id WHERE c.key IN ('moto_registration','moto_insurance') AND t.type = 'expense' AND t.occurred_at >= ?1 AND t.occurred_at < ?2",
        at(today - Duration::days(364)),
        at(today + Duration::days(1)),
    )?;
    let yearly = if set > 0 { Centavos(set) } else { paid };
    if yearly.get() > 0 {
        parts.push(("Registration & insurance".into(), Centavos(yearly.get() / 12)));
    }
    if let Some(l) = loan {
        let inst: Option<i64> = conn
            .query_row("SELECT installment_amount * CASE frequency WHEN 'semi_monthly' THEN 2 ELSE 1 END FROM loans WHERE id = ?1 AND status = 'active'", [l], |r| r.get(0))
            .optional()?;
        if let Some(i) = inst {
            parts.push(("Loan payment".into(), Centavos(i)));
        }
    }
    let all: Centavos = parts.iter().map(|p| p.1).sum();
    let mut st = conn.prepare("SELECT t.occurred_at, t.amount, f.milliliters, f.odometer_km, f.full_tank, f.price_per_liter FROM fuel_logs f JOIN transactions t ON t.id = f.transaction_id WHERE f.vehicle_id = ?1 ORDER BY t.occurred_at, t.id")?;
    let logs = st
        .query_map([vid], |r| {
            Ok((r.get::<_, i64>(0)?, Fill { cost: Centavos(r.get(1)?), milliliters: r.get(2)?, odometer_km: r.get(3)?, full: r.get(4)? }, r.get::<_, Option<i64>>(5)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let legs = legs(&logs.iter().map(|l| l.1).collect::<Vec<_>>());
    let x10 = |v: i64| format!("{}.{}", v / 10, v % 10);
    let (economy_text, warning) = match (total(&legs), legs.last()) {
        (Some(t), Some(last)) => {
            let text = format!("{} km per liter · {} per km, over {} full tanks", x10(t.km_per_liter_x10()), t.cost_per_km().format_peso(), legs.len() + 1);
            let worse = total(&legs[..legs.len() - 1]).filter(|b| last.km_per_liter_x10() * 100 < b.km_per_liter_x10() * 88);
            let warning = worse.map(|b| format!("The last tank gave {} km per liter, down from {}. A check-up may be due.", x10(last.km_per_liter_x10()), x10(b.km_per_liter_x10())));
            (text, warning)
        }
        _ => ("Log two full tanks with liters and odometer to see km per liter.".into(), None),
    };
    let mut by_month: BTreeMap<(i32, u32), (i64, i64)> = BTreeMap::new();
    for (ts, _, price) in &logs {
        if let (Some(d), Some(p)) = (local_date_unix(*ts), price) {
            let e = by_month.entry((d.year(), d.month())).or_default();
            e.0 += p;
            e.1 += 1;
        }
    }
    let prices = by_month
        .into_iter()
        .rev()
        .take(MONTHS as usize)
        .map(|((y, m), (s, n))| (clamp_day(y, m, 1).format("%b").to_string(), Centavos((s + n / 2) / n)))
        .collect::<Vec<_>>();
    let mut prices: Vec<Bar> = bars(prices.iter().cloned().collect()).into_iter().zip(&prices).map(|(b, p)| Bar { text: format!("{}/L", p.1.format_peso()), ..b }).collect();
    prices.reverse();
    Ok(Some(Moto { month_text: format!("About {} a month to own", peso(all)), parts: bars(parts), economy_text, warning, prices }))
}

fn online(conn: &Connection, today: NaiveDate) -> Result<Option<Online>> {
    const KEPT: &str = "o.status NOT IN ('cancelled','returned','refunded')";
    let start = month_start(today, MONTHS - 1);
    let (from, to) = (at(start), at(today + Duration::days(1)));
    let count: i64 = conn.query_row(&format!("SELECT count(*) FROM online_orders o WHERE {KEPT} AND o.ordered_at >= ?1 AND o.ordered_at < ?2"), params![from, to], |r| r.get(0))?;
    if count == 0 {
        return Ok(None);
    }
    let this = at(month_start(today, 0));
    let platforms = pairs(conn, &format!("SELECT p.name, SUM(o.amount_paid) FROM online_orders o JOIN platforms p ON p.id = o.platform_id WHERE {KEPT} AND o.ordered_at >= ?1 AND o.ordered_at < ?2 GROUP BY 1 ORDER BY 2 DESC"), this, to)?;
    // Orders per month.
    let mut per: Vec<(String, i64)> = Vec::new();
    for back in (0..MONTHS).rev() {
        let s = month_start(today, back);
        let n: i64 = conn.query_row(&format!("SELECT count(*) FROM online_orders o WHERE {KEPT} AND o.ordered_at >= ?1 AND o.ordered_at < ?2"), params![at(s), at(month_start(today, back - 1))], |r| r.get(0))?;
        if n > 0 || !per.is_empty() {
            per.push((s.format("%b").to_string(), n));
        }
    }
    let most = per.iter().map(|p| p.1).max().unwrap_or(1).max(1);
    // A sale month: at least 4 orders and twice the average of the others.
    let spike_text = per.iter().find(|p| p.1 == most).filter(|_| per.len() > 1 && most >= 4).and_then(|(m, n)| {
        let others: i64 = per.iter().map(|p| p.1).sum::<i64>() - n;
        (n * (per.len() as i64 - 1) >= others * 2).then(|| format!("{m} stands out with {n} orders. Sale season adds up."))
    });
    let (ship, off): (i64, i64) = conn.query_row(
        &format!("SELECT COALESCE(SUM(o.shipping_fee), 0), COALESCE(SUM(o.discount), 0) FROM online_orders o WHERE {KEPT} AND o.ordered_at >= ?1 AND o.ordered_at < ?2"),
        params![from, to],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let spent = one(conn, "SELECT COALESCE(SUM(my_share_amount), 0) FROM transactions WHERE type = 'expense' AND loan_id IS NULL AND occurred_at >= ?1 AND occurred_at < ?2", this, to)?;
    let bought = one(conn, "SELECT COALESCE(SUM(my_share_amount), 0) FROM transactions WHERE type = 'expense' AND loan_id IS NULL AND online_order_id IS NOT NULL AND occurred_at >= ?1 AND occurred_at < ?2", this, to)?;
    let waiting: i64 = conn.query_row("SELECT count(*) FROM online_orders WHERE status IN ('ordered','shipped')", [], |r| r.get(0))?;
    let cod = crate::repo::pending_cod(conn)?;
    let top = pairs(
        conn,
        "SELECT c.name, SUM(t.my_share_amount) FROM transactions t JOIN categories c ON c.id = t.category_id WHERE t.type = 'expense' AND t.online_order_id IS NOT NULL AND t.occurred_at >= ?1 AND t.occurred_at < ?2 GROUP BY 1 ORDER BY 2 DESC LIMIT 4",
        from,
        to,
    )?;
    Ok(Some(Online {
        share_text: format!("{} online this month, {} of your spending", peso(bought), pct(share_bp(bought, spent))),
        platforms: bars(platforms),
        months: per.into_iter().map(|(label, n)| Bar { label, text: n.to_string(), bp: n * 10_000 / most }).collect(),
        shipping_text: format!("Shipping {} · vouchers saved {}, since {}", peso(Centavos(ship)), peso(Centavos(off)), start.format("%B")),
        pending_text: (waiting > 0).then(|| {
            let cod = if cod.get() > 0 { format!(", {} to pay on delivery", peso(cod)) } else { String::new() };
            format!("{} on the way{cod}", plural(waiting, "parcel", "parcels"))
        }),
        top: bars(top),
        spike_text,
    }))
}

fn funds(conn: &Connection) -> Result<Vec<Fund>> {
    // What each savings account holds against its goal, else against its pockets' targets.
    let mut st = conn.prepare(
        "SELECT a.name, a.opening_balance
              + COALESCE((SELECT SUM(amount) FROM transactions t WHERE t.account_id = a.id AND t.type = 'income'), 0)
              - COALESCE((SELECT SUM(amount) FROM transactions t WHERE t.account_id = a.id AND t.type IN ('expense','transfer')), 0)
              + COALESCE((SELECT SUM(amount) FROM transactions t WHERE t.to_account_id = a.id AND t.type = 'transfer'), 0),
                (SELECT g.name FROM goals g WHERE g.account_id = a.id AND g.status = 'active' AND g.target_amount > 0 ORDER BY g.id LIMIT 1),
                (SELECT g.target_amount FROM goals g WHERE g.account_id = a.id AND g.status = 'active' AND g.target_amount > 0 ORDER BY g.id LIMIT 1),
                (SELECT SUM(p.target_amount) FROM pockets p WHERE p.account_id = a.id)
         FROM accounts a WHERE a.active = 1 AND a.purpose IN ('emergency','sinking','goal') ORDER BY a.id",
    )?;
    let raw = st
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<i64>>(3)?, r.get::<_, Option<i64>>(4)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(raw
        .into_iter()
        .map(|(account, held, goal, target, pockets)| {
            let held = Centavos(held.max(0));
            let target = target.or(pockets).filter(|t| *t > 0).map(Centavos);
            Fund {
                name: goal.map(|g| format!("{g} · {account}")).unwrap_or(account),
                text: match target {
                    Some(t) if held >= t => format!("{} · target reached", peso(held)),
                    Some(t) => format!("{} of {}", peso(held), peso(t)),
                    None => format!("{} · no target set", peso(held)),
                },
                bp: target.map(|t| share_bp(held, t).min(10_000)).unwrap_or(0),
            }
        })
        .collect())
}

pub fn view(conn: &Connection, now: DateTime<Utc>) -> Result<ReportsView> {
    let today = now.with_timezone(&manila()).date_naive();
    let (months, month_note) = months(conn, today)?;
    let from = at(month_start(today, MONTHS - 1));
    let mix = pairs(
        conn,
        "SELECT COALESCE(e.type, 'other'), SUM(t.amount) FROM transactions t LEFT JOIN income_events e ON e.id = t.income_event_id
         WHERE t.type = 'income' AND t.online_order_id IS NULL AND t.occurred_at >= ?1 AND t.occurred_at < ?2 GROUP BY 1 ORDER BY 2 DESC",
        from,
        at(today + Duration::days(1)),
    )?;
    let (pay, pay_note) = pay(conn, today)?;
    let (week, week_note) = week(conn, today)?;
    let mut out = Vec::new();
    for (k, n) in [("weekend_outing", "Going out"), ("pickup_run", "Pickup runs")] {
        out.extend(outings(conn, today, k, n)?);
    }
    Ok(ReportsView {
        months,
        month_note,
        income_mix: bars(mix.into_iter().map(|(k, v)| (crate::csvio::income_word(&k).to_string(), v)).collect()),
        pay,
        pay_note,
        week,
        week_note,
        outings: out,
        moto: moto(conn, today)?,
        online: online(conn, today)?,
        funds: funds(conn)?,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Freed {
    pub when: String,
    pub name: String,
    pub freed: String,
    /// Payments freed so far, against all of them.
    pub bp: i64,
    pub so_far: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanRow {
    pub name: String,
    pub what: String,
    pub done_text: String,
    /// "October 2027"; `None` when the debts never clear at this rate.
    pub when: Option<String>,
    pub interest_text: String,
    /// Card interest avoided against the schedule, when both end.
    pub saves_text: Option<String>,
    pub order: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PayoffView {
    pub freed: Vec<Freed>,
    pub plans: Vec<PlanRow>,
    pub note: String,
}

/// Loans still being paid, and cards that carry a balance from month to month.
fn debts(conn: &Connection) -> Result<Vec<Debt>> {
    let mut st = conn.prepare(
        "SELECT l.lender, l.purpose, l.principal, l.total_payable, l.installment_amount, l.frequency, l.term_count,
                l.prior_paid + (SELECT COALESCE(SUM(amount), 0) FROM transactions t WHERE t.loan_id = l.id AND t.type = 'expense')
         FROM loans l WHERE l.status = 'active' ORDER BY l.id",
    )?;
    let mut out = Vec::new();
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let (lender, purpose, principal, payable, inst, freq, term, paid): (String, Option<String>, i64, i64, i64, String, u32, i64) =
            (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?);
        let per = if freq == "semi_monthly" { 2 } else { 1 };
        let balance = budget_core::loans::remaining_balance(Centavos(payable), &[Centavos(paid)]);
        if balance.get() <= 0 {
            continue;
        }
        let rate = budget_core::loans::effective_monthly_rate_bp(Centavos(principal), Centavos(inst), term).unwrap_or(0) * per;
        out.push(Debt { name: purpose.filter(|p| !p.is_empty()).unwrap_or(lender), balance, payment: Centavos(inst * per), rate_bp: rate, accrues: false });
    }
    let mut st = conn.prepare(
        "SELECT a.name, s.statement_balance, s.minimum_due, c.monthly_rate_bp,
                (SELECT status FROM card_statements p WHERE p.account_id = c.account_id AND p.status <> 'open' ORDER BY p.statement_date DESC LIMIT 1)
         FROM credit_cards c JOIN accounts a ON a.id = c.account_id JOIN card_statements s ON s.id = (SELECT id FROM card_statements x WHERE x.account_id = c.account_id ORDER BY x.statement_date DESC LIMIT 1)
         WHERE a.active = 1 AND s.status <> 'paid_in_full' ORDER BY a.id",
    )?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let last: Option<String> = r.get(4)?;
        if matches!(last.as_deref(), Some("revolving" | "late")) {
            out.push(Debt { name: r.get(0)?, balance: Centavos(r.get(1)?), payment: Centavos(r.get(2)?), rate_bp: r.get(3)?, accrues: true });
        }
    }
    out.retain(|d| d.balance.get() > 0);
    Ok(out)
}

/// One debt in the "Costliest first" list on Cards (§5.4 Level 4 order).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RankRow {
    pub name: String,
    pub sub: String,
    pub rate: String,
    pub status: StatusView,
}

/// Every debt by what it costs a month, dearest first; cards paid in full cost nothing.
pub fn costliest_first(conn: &Connection) -> Result<Vec<RankRow>> {
    let mut ds = debts(conn)?;
    ds.sort_by_key(|d| (-d.rate_bp, d.balance));
    let mut out: Vec<RankRow> = ds
        .iter()
        .map(|d| {
            let tenths = (d.rate_bp + 5) / 10;
            RankRow {
                name: d.name.clone(),
                sub: format!("{} {}", peso(d.balance), if d.accrues { "revolving" } else { "left" }),
                // A loan's rate is worked out from its installments, so it is approximate.
                rate: if d.rate_bp <= 0 { "0%".into() } else { format!("{}{}.{}%", if d.accrues { "" } else { "~" }, tenths / 10, tenths % 10) },
                status: if d.rate_bp >= 300 { Status::Over } else if d.rate_bp > 0 { Status::Watch } else { Status::Ok }.into(),
            }
        })
        .collect();
    let mut st = conn.prepare(
        "SELECT a.name FROM credit_cards c JOIN accounts a ON a.id = c.account_id WHERE a.active = 1
           AND (SELECT status FROM card_statements p WHERE p.account_id = c.account_id AND p.status <> 'open' ORDER BY p.statement_date DESC LIMIT 1) = 'paid_in_full'
         ORDER BY a.id",
    )?;
    for name in st.query_map([], |r| r.get::<_, String>(0))? {
        out.push(RankRow { name: name?, sub: "Paid in full · no interest".into(), rate: "0%".into(), status: Status::Ok.into() });
    }
    Ok(out)
}

/// Card interest and fees logged this year.
pub fn card_interest_this_year(conn: &Connection, today: NaiveDate) -> Result<Centavos> {
    let from = clamp_day(today.year(), 1, 1);
    one(
        conn,
        "SELECT COALESCE(SUM(t.my_share_amount), 0) FROM transactions t JOIN categories c ON c.id = t.category_id
         WHERE t.type = 'expense' AND c.key = 'card_interest' AND t.occurred_at >= ?1 AND t.occurred_at < ?2",
        at(from),
        at(today + Duration::days(1)),
    )
}

/// Saved share of take-home for the last six months, oldest first, from the first month with
/// pay. A month without logged pay has no rate rather than 0%.
pub fn savings_rates(conn: &Connection, today: NaiveDate) -> Result<Vec<(String, Option<i64>)>> {
    let mut out = Vec::new();
    for back in (0..6).rev() {
        let start = month_start(today, back);
        let (from, to) = (at(start), at(month_start(today, back - 1)));
        let income = one(conn, INCOME, from, to)?;
        let rate = if income.get() > 0 { Some(share_bp(one(conn, SAVED, from, to)?, income)) } else { None };
        if rate.is_some() || !out.is_empty() {
            out.push((start.format("%b").to_string(), rate));
        }
    }
    Ok(out)
}

pub fn payoff(conn: &Connection, now: DateTime<Utc>, extra_text: &str) -> Result<Option<PayoffView>> {
    let today = now.with_timezone(&manila()).date_naive();
    let extra = if extra_text.trim().is_empty() {
        Centavos::ZERO
    } else {
        budget_core::money::parse_amount(extra_text).ok_or_else(|| DbError::Invalid("check the extra amount".into()))?
    };
    let ds = debts(conn)?;
    if ds.is_empty() {
        return Ok(None);
    }
    let month = |m: u32| {
        let (y, mo) = add_months(today.year(), today.month(), m.saturating_sub(1) as i32);
        clamp_day(y, mo, 1).format("%b %Y").to_string()
    };
    let base = plan(&ds, Centavos::ZERO, Order::AsIs);
    let all: Centavos = ds.iter().map(|d| d.payment).sum();
    let mut ends: Vec<(u32, &Debt)> = base.cleared.iter().zip(&ds).filter_map(|(c, d)| c.map(|c| (c, d))).collect();
    ends.sort_by_key(|e| e.0);
    let mut so_far = Centavos::ZERO;
    let freed = ends
        .into_iter()
        .map(|(m, d)| {
            so_far += d.payment;
            Freed { when: month(m), name: d.name.clone(), freed: format!("+{} a month", peso(d.payment)), bp: share_bp(so_far, all), so_far: peso(so_far) }
        })
        .collect();
    let mut plans = Vec::new();
    for (name, what, order) in [
        ("As scheduled", "Each debt gets only its own payment", Order::AsIs),
        ("Avalanche", "Dearest first: costs the least", Order::Avalanche),
        ("Snowball", "Smallest first: quick wins", Order::Snowball),
    ] {
        let p = if order == Order::AsIs { base.clone() } else { plan(&ds, extra, order) };
        let mut seq: Vec<(u32, &str)> = p.cleared.iter().zip(&ds).filter_map(|(c, d)| c.map(|c| (c, d.name.as_str()))).collect();
        seq.sort_by_key(|s| s.0);
        plans.push(PlanRow {
            name: name.into(),
            what: what.into(),
            when: p.months.map(|m| {
                let (y, mo) = add_months(today.year(), today.month(), m.saturating_sub(1) as i32);
                clamp_day(y, mo, 1).format("%B %Y").to_string()
            }),
            saves_text: (order != Order::AsIs && base.months.is_some() && p.months.is_some() && base.interest > p.interest)
                .then(|| format!("saves {} card interest", peso(base.interest - p.interest))),
            done_text: p.months.map(|m| format!("Debt-free {}", month(m))).unwrap_or_else(|| "Never ends at this rate".into()),
            interest_text: if p.months.is_none() { "Interest keeps growing".into() } else { format!("{} more card interest", peso(p.interest)) },
            order: if order == Order::AsIs { Vec::new() } else { seq.iter().map(|(m, n)| format!("{n} · {}", month(*m))).collect() },
        });
    }
    Ok(Some(PayoffView {
        freed,
        plans,
        note: "Loan interest is already in what you owe, so paying a loan early frees its payment sooner but saves interest only if the lender gives a rebate. This is arithmetic on your numbers, not advice.".into(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::load_design_state;
    use crate::repo::{NewTransaction, category_id, insert_transaction, tag_id};
    use crate::{Db, DbKey};

    fn t(y: i32, m: u32, d: u32) -> i64 {
        manila_to_unix(NaiveDate::from_ymd_opt(y, m, d).unwrap(), 12, 0).unwrap()
    }

    fn now() -> DateTime<Utc> {
        DateTime::<Utc>::from_timestamp(t(2026, 12, 18) + 6 * 3600, 0).unwrap()
    }

    fn db() -> (Db, crate::fixtures::FixtureIds) {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        let ids = load_design_state(&mut db).unwrap();
        (db, ids)
    }

    #[test]
    fn an_empty_database_has_nothing_to_report() {
        let db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        let v = view(db.conn(), now()).unwrap();
        assert_eq!(v.months.len(), 1);
        assert!(v.income_mix.is_empty() && v.week.is_empty() && v.outings.is_empty() && v.moto.is_none() && v.online.is_none() && v.funds.is_empty());
        assert!(payoff(db.conn(), now(), "").unwrap().is_none());
    }

    #[test]
    fn months_agree_with_the_ledger() {
        let (db, _) = db();
        let v = view(db.conn(), now()).unwrap();
        let dec = v.months.last().unwrap();
        assert!(dec.partial);
        let (from, to) = (t(2026, 12, 1) - 12 * 3600, t(2026, 12, 19) - 12 * 3600);
        let spent = one(db.conn(), "SELECT SUM(my_share_amount) FROM transactions WHERE type = 'expense' AND occurred_at >= ?1 AND occurred_at < ?2", from, to).unwrap();
        assert_eq!(dec.spent, peso(spent));
        assert_eq!(dec.moto, "₱300");
        let tallest = v.months.iter().map(|m| m.needs_bp + m.moto_bp + m.wants_bp + m.loans_bp).max().unwrap();
        assert!((9_990..=10_000).contains(&tallest), "{tallest}");
        assert!(v.month_note.contains("November"), "{}", v.month_note);
    }

    #[test]
    fn weekends_are_averaged_over_days_not_purchases() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        let ids = crate::repo::insert_account(db.conn(), &crate::repo::NewAccount { name: "Cash", kind: "cash", purpose: "spending", institution: None, insured: false, opening_balance: Centavos::ZERO }).unwrap();
        let snacks = category_id(db.conn(), "snacks").unwrap();
        let tx = db.conn_mut();
        // Fri 4 Dec to Fri 18 Dec: two weekends, one of them spent ₱1,000 in two purchases.
        for (d, p) in [(4, 110), (5, 600), (5, 400)] {
            insert_transaction(tx, &NewTransaction::expense(t(2026, 12, d), Centavos::from_pesos(p), ids, snacks)).unwrap();
        }
        let (bars, note) = week(db.conn(), NaiveDate::from_ymd_opt(2026, 12, 18).unwrap()).unwrap();
        assert_eq!(bars[5].text, "₱500");
        assert_eq!(bars[5].bp, 10_000);
        assert_eq!(note, "A weekend day costs ₱250 on average, a weekday ₱10. Loan payments aren't counted.");
    }

    #[test]
    fn outings_count_places_and_free_days() {
        let (db, ids) = db();
        let c = db.conn();
        let tag = tag_id(c, "weekend_outing").unwrap();
        for (d, place, cat, pesos) in [(5, "SM North", "cinema", 800), (12, "SM North", "restaurant", 1_200), (13, "Luneta", "", 0)] {
            c.execute("INSERT INTO outings (tag_id, date, place, status) VALUES (?1, ?2, ?3, ?4)", params![tag, format!("2026-12-{d:02}"), place, if pesos > 0 { "spent" } else { "no_spend" }]).unwrap();
            let o = c.last_insert_rowid();
            if pesos > 0 {
                let id = insert_transaction(c, &NewTransaction::expense(t(2026, 12, d), Centavos::from_pesos(pesos), ids.cash, category_id(c, cat).unwrap())).unwrap();
                c.execute("INSERT INTO transaction_tags VALUES (?1, ?2, ?3)", params![id, tag, o]).unwrap();
            }
        }
        let v = view(c, now()).unwrap();
        let g = &v.outings[0];
        assert_eq!((g.name.as_str(), g.count_text.as_str(), g.free_text.as_str()), ("Going out", "3 outings in the last 90 days", "1 free"));
        assert_eq!(g.average_text, "₱1,000 each when you spend");
        assert_eq!((g.places[0].label.as_str(), g.places[0].text.as_str()), ("SM North", "2 visits · ₱1,000 each"));
        assert_eq!(g.parts.iter().map(|p| p.label.as_str()).collect::<Vec<_>>(), ["Restaurants", "Cinema"]);
        assert_eq!(g.trend_text, "₱2,000 this month, mostly restaurants: ₱2,000 more than by this day last month.");
    }

    #[test]
    fn motorcycle_and_online() {
        let (db, ids) = db();
        let c = db.conn();
        let vid: i64 = c.query_row("SELECT id FROM vehicles", [], |r| r.get(0)).unwrap();
        let fuel = category_id(c, "fuel").unwrap();
        for (m, d, odo, ml, pesos) in [(11, 1, 18_300, 4_000, 400), (11, 15, 18_460, 4_000, 400), (12, 1, 18_580, 4_000, 420)] {
            let id = insert_transaction(c, &NewTransaction::expense(t(2026, m, d), Centavos::from_pesos(pesos), ids.cash, fuel)).unwrap();
            c.execute("INSERT INTO fuel_logs VALUES (?1, ?2, ?3, ?4, ?5, 1)", params![id, vid, ml, pesos * 100_000 / ml, odo]).unwrap();
        }
        c.execute("INSERT INTO service_items (vehicle_id, name, interval_months, amount) VALUES (?1, 'Insurance', 12, 240000)", [vid]).unwrap();
        for (d, status, ship, off, paid) in [(2, "delivered", 5_000, 10_000, 45_000), (12, "ordered", 0, 0, 30_000), (12, "cancelled", 9_900, 0, 99_900)] {
            c.execute(
                "INSERT INTO online_orders (platform_id, ordered_at, items_total, shipping_fee, discount, amount_paid, payment_method, status) VALUES (1, ?1, ?2, ?3, ?4, ?2, 'cod', ?5)",
                params![t(2026, 12, d), paid, ship, off, status],
            ).unwrap();
        }
        let v = view(c, now()).unwrap();
        let m = v.moto.unwrap();
        // 160 km then 120 km on 4 L each.
        assert_eq!(m.economy_text, "35.0 km per liter · ₱2.93 per km, over 3 full tanks");
        assert_eq!(m.warning.as_deref(), Some("The last tank gave 30.0 km per liter, down from 40.0. A check-up may be due."));
        assert!(m.parts.iter().any(|p| p.label == "Registration & insurance" && p.text == "₱200"));
        assert_eq!(m.prices.iter().map(|p| p.label.as_str()).collect::<Vec<_>>(), ["Nov", "Dec"]);
        let o = v.online.unwrap();
        assert_eq!(o.platforms[0].text, "₱750");
        assert_eq!(o.shipping_text, "Shipping ₱50 · vouchers saved ₱100, since July");
        assert_eq!(o.pending_text.as_deref(), Some("1 parcel on the way, ₱300 to pay on delivery"));
        assert_eq!(o.months.last().unwrap().text, "2");
    }

    #[test]
    fn payoff_plans_and_freed_cash() {
        let (db, _) = db();
        let v = payoff(db.conn(), now(), "2,000").unwrap().unwrap();
        // Four loans and the revolving RCBC card; the BPI card is paid in full.
        assert_eq!(v.plans[1].order.len(), 5);
        assert!(v.freed.iter().any(|f| f.name == "Emergency cash" && f.freed == "+₱2,100 a month"));
        assert!(v.freed.iter().all(|f| f.name != "BPI Mastercard"));
        assert!(payoff(db.conn(), now(), "lots").is_err());
        assert_ne!(v.plans[0].done_text, v.plans[1].done_text);
    }

    #[test]
    fn pay_history_counts_late_paydays() {
        let (db, _) = db();
        let c = db.conn();
        c.execute("UPDATE income_events SET actual_date = NULL", []).unwrap();
        let s: i64 = c.query_row("SELECT id FROM income_schedules LIMIT 1", [], |r| r.get(0)).unwrap();
        for (e, a) in [("2026-10-02", "2026-10-02"), ("2026-11-02", "2026-11-05")] {
            c.execute("INSERT OR REPLACE INTO income_events (schedule_id, type, expected_date, actual_date, actual_amount, status) VALUES (?1, 'payroll', ?2, ?3, 1750000, 'received')", params![s, e, a]).unwrap();
        }
        let (rows, note) = pay(c, NaiveDate::from_ymd_opt(2026, 12, 18).unwrap()).unwrap();
        assert!(rows[0].text.ends_with("3 days late"));
        assert_eq!(note, "1 of 2 paydays came late, by 3.0 days on average.");
    }
}
