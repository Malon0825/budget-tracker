//! The assistant's data tools (PLAN §9A.4, §9A.5): the model picks a tool and enum
//! arguments; Rust maps period tokens onto the pay calendar, runs the SQL and returns the
//! answer as facts plus a template sentence. The model may reword the sentence, but the
//! number guard only lets through numbers that are in `facts`.

use budget_ai::guard::Facts;
use budget_core::Centavos;
use budget_core::calendar::{BankCalendar, add_months, clamp_day};
use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{DbError, Result};
use crate::views::{MaxOk, context, day_bounds, peso, spent_between};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    Today,
    Yesterday,
    ThisWeek,
    LastWeekend,
    ThisPayPeriod,
    LastPayPeriod,
    ThisMonth,
    LastMonth,
}

impl Period {
    pub fn from_token(t: &str) -> Option<Period> {
        Some(match t {
            "today" => Period::Today,
            "yesterday" => Period::Yesterday,
            "this_week" => Period::ThisWeek,
            "last_weekend" => Period::LastWeekend,
            "this_pay_period" => Period::ThisPayPeriod,
            "last_pay_period" => Period::LastPayPeriod,
            "this_month" => Period::ThisMonth,
            "last_month" => Period::LastMonth,
            _ => return None,
        })
    }

    fn label(self) -> &'static str {
        match self {
            Period::Today => "today",
            Period::Yesterday => "yesterday",
            Period::ThisWeek => "this week",
            Period::LastWeekend => "last weekend",
            Period::ThisPayPeriod => "this pay period",
            Period::LastPayPeriod => "last pay period",
            Period::ThisMonth => "this month",
            Period::LastMonth => "last month",
        }
    }
}

/// Start (inclusive) and end (exclusive) Manila dates of a period.
pub fn range(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar, p: Period) -> Result<(NaiveDate, NaiveDate)> {
    let cx = context(conn, now, cal)?;
    let t = cx.today;
    let monday = t - Duration::days(t.weekday().num_days_from_monday() as i64);
    Ok(match p {
        Period::Today => (t, t + Duration::days(1)),
        Period::Yesterday => (t - Duration::days(1), t),
        Period::ThisWeek => (monday, t + Duration::days(1)),
        Period::LastWeekend => {
            let sat = if t.weekday().number_from_monday() >= 6 { monday - Duration::days(2) } else { monday - Duration::days(2) };
            (sat, sat + Duration::days(2))
        }
        Period::ThisPayPeriod => match cx.period {
            Some(pp) => (pp.start, t + Duration::days(1)),
            None => (clamp_day(t.year(), t.month(), 1), t + Duration::days(1)),
        },
        Period::LastPayPeriod => {
            let start = cx.period.map(|pp| pp.start).ok_or(DbError::NotFound("pay period"))?;
            let prev: Option<String> = conn
                .query_row(
                    "SELECT MAX(actual_date) FROM income_events WHERE type = 'payroll' AND actual_date < ?1",
                    [crate::repo::date_str(start)],
                    |r| r.get(0),
                )?;
            let prev = prev.as_deref().map(crate::repo::parse_date).transpose()?.ok_or(DbError::NotFound("previous pay period"))?;
            (prev, start)
        }
        Period::ThisMonth => (clamp_day(t.year(), t.month(), 1), t + Duration::days(1)),
        Period::LastMonth => {
            let (y, m) = add_months(t.year(), t.month(), -1);
            (clamp_day(y, m, 1), clamp_day(t.year(), t.month(), 1))
        }
    })
}

/// A tool's answer: facts for the guard and the template sentence (the safe fallback).
#[derive(Debug, Clone)]
pub struct Answer {
    pub facts: Facts,
    pub template: String,
}

fn bounds(a: NaiveDate, b: NaiveDate) -> (i64, i64) {
    (day_bounds(a).0, day_bounds(b).0)
}

/// Everyday spending (my share) in a period, optionally one category group.
pub fn spend_total(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar, p: Period, group: Option<&str>, category: Option<&str>) -> Result<Answer> {
    let (a, b) = range(conn, now, cal, p)?;
    let (from, to) = bounds(a, b);
    if let Some(k) = category {
        // One category ("sine" → Cinema), named as the app names it.
        let name: Option<String> = conn.query_row("SELECT name FROM categories WHERE key = ?1", [k], |r| r.get(0)).optional()?;
        let total = Centavos(conn.query_row(
            "SELECT COALESCE(SUM(t.my_share_amount), 0) FROM transactions t JOIN categories c ON c.id = t.category_id
             WHERE t.type = 'expense' AND t.loan_id IS NULL AND c.key = ?1 AND t.occurred_at >= ?2 AND t.occurred_at < ?3",
            params![k, from, to],
            |r| r.get(0),
        )?);
        let what = name.unwrap_or_else(|| k.replace('_', " ")).to_lowercase();
        return Ok(Answer { facts: Facts::default().amount(total), template: format!("You spent {} on {what} {}.", peso(total), p.label()) });
    }
    let total = match group {
        None => spent_between(conn, from, to)?,
        Some(g) => Centavos(conn.query_row(
            "SELECT COALESCE(SUM(t.my_share_amount), 0) FROM transactions t JOIN categories c ON c.id = t.category_id JOIN category_groups g ON g.id = c.group_id
             WHERE t.type = 'expense' AND t.loan_id IS NULL AND g.key = ?1 AND t.occurred_at >= ?2 AND t.occurred_at < ?3",
            params![g, from, to],
            |r| r.get(0),
        )?),
    };
    let what = group.map(|g| format!(" on {}", g.replace('_', " "))).unwrap_or_default();
    Ok(Answer { facts: Facts::default().amount(total), template: format!("You spent {}{what} {}.", peso(total), p.label()) })
}

/// Two periods side by side.
pub fn compare_periods(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar, a: Period, b: Period) -> Result<Answer> {
    let x = spend_total(conn, now, cal, a, None, None)?.facts.amounts[0];
    let y = spend_total(conn, now, cal, b, None, None)?.facts.amounts[0];
    let diff = if x >= y { x - y } else { y - x };
    let word = if x > y { "more" } else if x < y { "less" } else { "the same" };
    let template = if x == y {
        format!("{} {} and {}: the same.", peso(x), a.label(), b.label())
    } else {
        format!("{} {}, {} {} than {} ({}).", peso(x), a.label(), peso(diff), word, b.label(), peso(y))
    };
    Ok(Answer { facts: Facts::default().amount(x).amount(y).amount(diff), template })
}

/// The latest entries in a period (up to 5), for "what did I buy…".
pub fn list_transactions(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar, p: Period) -> Result<Answer> {
    let (a, b) = range(conn, now, cal, p)?;
    let (from, to) = bounds(a, b);
    let mut st = conn.prepare(
        "SELECT COALESCE(t.merchant, c.name, 'Expense'), t.my_share_amount FROM transactions t LEFT JOIN categories c ON c.id = t.category_id
         WHERE t.type = 'expense' AND t.loan_id IS NULL AND t.occurred_at >= ?1 AND t.occurred_at < ?2 ORDER BY t.occurred_at DESC LIMIT 5",
    )?;
    let rows = st.query_map(params![from, to], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?.collect::<std::result::Result<Vec<_>, _>>()?;
    let mut facts = Facts::default().number(rows.len() as i64);
    let parts: Vec<String> = rows
        .iter()
        .map(|(n, a)| {
            facts.amounts.push(Centavos(*a));
            format!("{n} {}", peso(Centavos(*a)))
        })
        .collect();
    let template = if parts.is_empty() { format!("Nothing logged {}.", p.label()) } else { format!("Latest {}: {}.", p.label(), parts.join(", ")) };
    Ok(Answer { facts, template })
}

/// Safe to spend now and per day to the next pay.
pub fn safe_to_spend(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar) -> Result<Answer> {
    let n = crate::views::numbers(conn, now, cal)?;
    let per_day = budget_core::budget::daily_allowance(n.safe, n.days_left);
    Ok(Answer {
        facts: Facts::default().amount(n.safe).amount(per_day).number(n.days_left),
        template: format!("{} is safe to spend: about {} a day for {} days.", peso(n.safe), peso(per_day), n.days_left),
    })
}

/// Today against today's allowance.
pub fn budget_status(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar) -> Result<Answer> {
    let n = crate::views::numbers(conn, now, cal)?;
    let st = budget_core::status::pace_status(n.spent_today, n.day_budget.max(Centavos(1))).max_ok();
    let left = n.day_budget - n.spent_today;
    let template = if left.is_negative() {
        format!("Today: {} of {} ({}), {} over.", peso(n.spent_today), peso(n.day_budget), st.word(), peso(-left))
    } else {
        format!("Today: {} of {} ({}), {} left.", peso(n.spent_today), peso(n.day_budget), st.word(), peso(left))
    };
    Ok(Answer { facts: Facts::default().amount(n.spent_today).amount(n.day_budget).amount(if left.is_negative() { -left } else { left }), template })
}

/// Loans: what's left in total and the debt-free month.
pub fn loan_status(conn: &Connection, now: DateTime<Utc>) -> Result<Answer> {
    let v = crate::views::loans(conn, now)?;
    let mut total = Centavos::ZERO;
    let mut st = conn.prepare("SELECT id FROM loans WHERE status = 'active'")?;
    let ids = st.query_map([], |r| r.get::<_, i64>(0))?.collect::<std::result::Result<Vec<_>, _>>()?;
    for id in &ids {
        total += crate::repo::loan_balance(conn, *id)?;
    }
    let burden: i64 = (v.burden_bp + 50) / 100;
    let year: i64 = v.debt_free_text.rsplit(' ').next().and_then(|y| y.parse().ok()).unwrap_or(0);
    let mut facts = Facts::default().amount(total).number(ids.len() as i64).number(burden);
    if year > 0 {
        facts = facts.number(year);
    }
    Ok(Answer {
        facts,
        template: if ids.is_empty() {
            "No loans running.".into()
        } else {
            format!("{} left on {} loans, {}% of take-home each month. Debt-free by {}.", peso(total), ids.len(), burden, v.debt_free_text)
        },
    })
}

/// "Why is safe-to-spend low?" (§9A.4): the balances, dues and orders behind the number.
pub fn why_safe(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar) -> Result<Answer> {
    let n = crate::views::numbers(conn, now, cal)?;
    let dues_total: Centavos = n.aside_dues.iter().map(|(_, a)| *a).sum();
    let mut facts = Facts::default().amount(n.safe).amount(n.spendable).amount(dues_total).number(n.aside_dues.len() as i64);
    let mut t = format!("Safe to spend is {}: your spendable balances are {}", peso(n.safe), peso(n.spendable));
    if n.aside_dues.is_empty() && n.cod.get() == 0 {
        t.push_str(", and nothing is set aside before payday.");
    } else {
        if !n.aside_dues.is_empty() {
            let named: Vec<String> = n
                .aside_dues
                .iter()
                .take(3)
                .map(|(name, a)| {
                    facts.amounts.push(*a);
                    format!("{name} {}", peso(*a))
                })
                .collect();
            let more = if n.aside_dues.len() > 3 { ", and more" } else { "" };
            t.push_str(&format!(", minus {} set aside for {} dues before payday ({}{more})", peso(dues_total), n.aside_dues.len(), named.join(", ")));
        }
        if !n.cod.get() == 0 {
            facts.amounts.push(n.cod);
            t.push_str(&format!(", minus {} for cash-on-delivery orders", peso(n.cod)));
        }
        t.push('.');
    }
    Ok(Answer { facts, template: t })
}

/// A loan a what-if can be about: its name and what's left.
struct WhatIfLoan {
    name: String,
    words: String,
    left: Centavos,
    installment: Centavos,
    freq: budget_core::loans::Frequency,
    due_day: u32,
}

fn active_loans(conn: &Connection) -> Result<Vec<WhatIfLoan>> {
    use budget_core::loans::{Frequency, remaining_balance};
    let mut st = conn.prepare(
        "SELECT l.lender, COALESCE(l.purpose, ''), l.total_payable, l.installment_amount, l.frequency, l.due_day,
                l.prior_paid + (SELECT COALESCE(SUM(amount), 0) FROM transactions t WHERE t.loan_id = l.id AND t.type = 'expense')
         FROM loans l WHERE l.status = 'active' ORDER BY l.id",
    )?;
    let rows = st
        .query_map([], |r| {
            let lender: String = r.get(0)?;
            let purpose: String = r.get(1)?;
            let freq: String = r.get(4)?;
            Ok(WhatIfLoan {
                name: if purpose.is_empty() { lender.clone() } else { format!("{purpose} · {lender}") },
                words: format!(" {} {} ", purpose.to_lowercase(), lender.to_lowercase()),
                left: remaining_balance(Centavos(r.get(2)?), &[Centavos(r.get(6)?)]),
                installment: Centavos(r.get(3)?),
                freq: if freq == "semi_monthly" { Frequency::SemiMonthly } else { Frequency::Monthly },
                due_day: r.get::<_, i64>(5)? as u32,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows.into_iter().filter(|l| l.left.get() > 0).collect())
}

/// "What if I add ₱2,000 to the laptop loan?" (§9A.4): Rust runs the payoff projection.
/// `extra` is the user's own amount; `each` means on top of every installment, otherwise once
/// now. `question` picks the loan by a word of its purpose or lender.
pub fn what_if(conn: &Connection, now: DateTime<Utc>, extra: Centavos, each: bool, question: &str) -> Result<Answer> {
    use budget_core::loans::{payoff_date, what_if};
    let loans = active_loans(conn)?;
    let q = format!(" {} ", question.to_lowercase());
    let named: Vec<&WhatIfLoan> = loans
        .iter()
        .filter(|l| l.words.split_whitespace().filter(|w| w.len() >= 3 && *w != "loan" && *w != "·").any(|w| q.contains(&format!(" {w}")) ))
        .collect();
    let loan = match (named.as_slice(), loans.as_slice()) {
        ([one], _) => *one,
        (_, [only]) => only,
        (_, []) => return Ok(Answer { facts: Facts::default(), template: "No loans running.".into() }),
        _ => {
            let names: Vec<&str> = loans.iter().map(|l| l.name.as_str()).collect();
            return Ok(Answer { facts: Facts::default(), template: format!("Which loan: {}?", names.join(", ")) });
        }
    };
    let today = now.with_timezone(&budget_core::time::manila()).date_naive();
    let (extra_now, extra_each) = if each { (Centavos::ZERO, extra) } else { (extra, Centavos::ZERO) };
    let (before, after) = what_if(loan.left, loan.installment, extra_now, extra_each);
    let end = |n| payoff_date(today, loan.due_day, loan.freq, n);
    let mut facts = Facts::default().amount(extra).amount(loan.left).number(before as i64).number(after as i64);
    let how = if each { format!("Paying {} more each time on {}", peso(extra), loan.name) } else { format!("Paying {} now on {}", peso(extra), loan.name) };
    let template = match (end(before), end(after)) {
        (_, None) => format!("{how} clears it: {} is all that's left.", peso(loan.left)),
        (Some(b), Some(a)) if after < before => {
            facts = facts.number(b.year() as i64).number(a.year() as i64).number((before - after) as i64);
            format!(
                "{how}: {after} payments left instead of {before}, done by {} instead of {} ({} fewer).",
                a.format("%B %Y"),
                b.format("%B %Y"),
                before - after
            )
        }
        (Some(b), Some(_)) => {
            facts = facts.number(b.year() as i64);
            format!("{how}: still {before} payments, done by {}; the last one gets smaller.", b.format("%B %Y"))
        }
        (None, Some(_)) => "No loans running.".into(),
    };
    Ok(Answer { facts, template })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Db, DbKey, fixtures};
    use budget_ai::guard::check;

    fn now() -> DateTime<Utc> {
        DateTime::<Utc>::from_timestamp(budget_core::time::manila_to_unix(fixtures::design_today(), 17, 45).unwrap(), 0).unwrap()
    }

    #[test]
    fn tools_answer_from_the_design_state() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([16; 32])).unwrap();
        fixtures::load_design_state(&mut db).unwrap();
        let c = db.conn();
        let cal = BankCalendar::default();
        let t = spend_total(c, now(), &cal, Period::Today, None, None).unwrap();
        assert_eq!(t.template, "You spent ₱735 today.");
        // One category, by key: fuel today in the design state; nothing on cinema.
        let f = spend_total(c, now(), &cal, Period::Today, None, Some("fuel")).unwrap();
        assert!(f.template.starts_with("You spent ₱") && f.template.ends_with(" today."), "{}", f.template);
        assert!(f.facts.amounts[0].get() > 0 && f.facts.amounts[0] < t.facts.amounts[0]);
        let k = spend_total(c, now(), &cal, Period::Today, None, Some("cinema")).unwrap();
        assert_eq!(k.template, "You spent ₱0 on cinema / movies today.", "named as the app names it");
        let y = compare_periods(c, now(), &cal, Period::Today, Period::Yesterday).unwrap();
        assert_eq!(y.template, "₱735 today, ₱445 less than yesterday (₱1,180).");
        let s = safe_to_spend(c, now(), &cal).unwrap();
        assert!(s.template.starts_with("₱9,622 is safe to spend"));
        let l = loan_status(c, now()).unwrap();
        assert!(l.template.contains("Debt-free by February 2028"), "{}", l.template);
        let lt = list_transactions(c, now(), &cal, Period::Today).unwrap();
        assert!(lt.template.starts_with("Latest today: Puregold ₱95"), "{}", lt.template);
        // The guard: a model's rewording with the same numbers passes; an invented one doesn't.
        assert!(check("Safe to spend is ₱9,622 right now.", &s.facts, &s.template).is_ok());
        assert!(check("You could spend ₱12,000.", &s.facts, &s.template).is_err());
        // Every template passes its own guard.
        for a in [&t, &y, &s, &l, &lt, &budget_status(c, now(), &cal).unwrap()] {
            assert!(check(&a.template, &a.facts, "").is_ok(), "{}", a.template);
        }
        let w = why_safe(c, now(), &cal).unwrap();
        assert!(w.template.starts_with("Safe to spend is ₱9,622: your spendable balances are"), "{}", w.template);
        let wi = what_if(c, now(), Centavos(2_000_00), false, "what if I add 2000 to the laptop loan?").unwrap();
        let wi2 = what_if(c, now(), Centavos(5_000_00), true, "paano kung dagdagan ko ng 5000 bawat hulog yung laptop").unwrap();
        for a in [&w, &wi, &wi2] {
            assert!(check(&a.template, &a.facts, "").is_ok(), "{}", a.template);
        }
        println!("{}\n{}\n{}", w.template, wi.template, wi2.template);
        assert_eq!(Period::from_token("last_month"), Some(Period::LastMonth));
        assert!(range(c, now(), &cal, Period::LastPayPeriod).is_ok());
    }
}
