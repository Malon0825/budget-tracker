//! Settings (PLAN §10 Phase 1): accounts, pay schedules, category groups and categories.
//! Balances are derived from transactions, never stored (PLAN §8).

use budget_core::Centavos;
use budget_core::money::parse_amount;
use rusqlite::{Connection, params};
use serde::Serialize;

use crate::error::{DbError, Result};
use crate::views::{ordinal, peso};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRow {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub purpose: String,
    pub insured: bool,
    pub balance: String,
    /// The emergency fund sits somewhere that isn't an insured bank deposit (§11 #22),
    /// e-wallet savings (not PDIC-insured), or more than ₱1M at one bank (§7.2).
    pub warn: Option<String>,
    /// "2.5% a year · as of Dec 18, 2026" (§7.3); flagged when over 6 months old.
    pub rate_text: Option<String>,
    pub rate_stale: bool,
    pub pockets: Vec<PocketRow>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PocketRow {
    pub id: i64,
    pub name: String,
    pub target: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleRow {
    pub id: i64,
    pub name: String,
    /// Learned from the last two credits (§11 #2, #3): what to change, if anything.
    pub suggestion: Option<String>,
    pub suggest_start: u32,
    pub suggest_end: u32,
    pub suggest_amount: String,
    pub start_day: u32,
    pub end_day: u32,
    pub amount: String,
    pub line: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryRow {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupRow {
    pub key: String,
    pub name: String,
    pub categories: Vec<CategoryRow>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillRow {
    pub id: i64,
    pub name: String,
    pub category_id: i64,
    pub amount: String,
    pub due_day: u32,
    pub line: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillSuggestion {
    pub name: String,
    pub amount_text: String,
    pub due_day: u32,
    pub category_id: i64,
    pub line: String,
}

fn bill_suggestions(conn: &Connection, today: chrono::NaiveDate) -> Result<Vec<BillSuggestion>> {
    let from = budget_core::time::manila_to_unix(today - chrono::Duration::days(183), 0, 0).unwrap_or(0);
    let mut st = conn.prepare(
        "SELECT t.occurred_at, t.merchant, t.amount, t.category_id FROM transactions t
         WHERE t.type = 'expense' AND t.loan_id IS NULL AND t.merchant IS NOT NULL AND t.occurred_at >= ?1",
    )?;
    let rows = st
        .query_map([from], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, Option<i64>>(3)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let items: Vec<(chrono::NaiveDate, String, Centavos)> = rows
        .iter()
        .filter_map(|(ts, m, a, _)| budget_core::time::local_date_unix(*ts).map(|d| (d, m.clone(), Centavos(*a))))
        .collect();
    let mut st = conn.prepare("SELECT name FROM recurring_bills WHERE active = 1")?;
    let existing: Vec<String> = st
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?
        .iter()
        .map(|n| budget_core::capture::merchant_key(n))
        .collect();
    let mut out = Vec::new();
    for g in budget_core::capture::recurring_bills(&items) {
        let key = budget_core::capture::merchant_key(&g.merchant);
        if existing.contains(&key) {
            continue;
        }
        // The category most used for this merchant.
        let cat = rows.iter().filter(|r| budget_core::capture::merchant_key(&r.1) == key).find_map(|r| r.3);
        let Some(cat) = cat else { continue };
        out.push(BillSuggestion {
            line: format!("{} around the {} · seen {} months", peso(g.amount), ordinal(g.due_day), g.months),
            name: g.merchant,
            amount_text: g.amount.format_peso(),
            due_day: g.due_day,
            category_id: cat,
        });
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillCategory {
    pub id: i64,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    pub accounts: Vec<AccountRow>,
    pub schedules: Vec<ScheduleRow>,
    /// Recurring bills and which pay covers each (§5.1 bills calendar).
    pub bills: Vec<BillRow>,
    pub bill_categories: Vec<BillCategory>,
    /// Monthly payments spotted in the last 6 months that aren't bills yet (§9B.1).
    pub bill_suggestions: Vec<BillSuggestion>,
    pub groups: Vec<GroupRow>,
}

/// Balance of one account: opening + income + transfers in − expenses − transfers out.
pub fn account_balance(conn: &Connection, id: i64) -> Result<Centavos> {
    let v: i64 = conn.query_row(
        "SELECT a.opening_balance
            + COALESCE((SELECT SUM(amount) FROM transactions t WHERE t.account_id = a.id AND t.type = 'income'), 0)
            - COALESCE((SELECT SUM(amount) FROM transactions t WHERE t.account_id = a.id AND t.type IN ('expense','transfer')), 0)
            + COALESCE((SELECT SUM(amount) FROM transactions t WHERE t.to_account_id = a.id AND t.type = 'transfer'), 0)
         FROM accounts a WHERE a.id = ?1",
        [id],
        |r| r.get(0),
    )?;
    Ok(Centavos(v))
}

pub fn view(conn: &Connection) -> Result<SettingsView> {
    view_at(conn, chrono::Utc::now().date_naive())
}

/// PDIC cover per depositor per bank (§7.2, from 15 March 2025).
const PDIC_COVER: Centavos = Centavos(100_000_000);

pub fn view_at(conn: &Connection, today: chrono::NaiveDate) -> Result<SettingsView> {
    let mut st = conn.prepare(
        "SELECT id, name, type, purpose, insured, COALESCE(institution, name), interest_rate_bp, rate_as_of FROM accounts WHERE active = 1 AND type <> 'credit' ORDER BY id",
    )?;
    let raw = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, bool>(4)?,
                r.get::<_, String>(5)?, r.get::<_, Option<i64>>(6)?, r.get::<_, Option<String>>(7)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut per_bank: std::collections::HashMap<String, Centavos> = std::collections::HashMap::new();
    let mut balances = Vec::new();
    for (id, _, kind, _, _, bank, _, _) in &raw {
        let b = account_balance(conn, *id)?;
        if matches!(kind.as_str(), "bank" | "savings") {
            *per_bank.entry(bank.to_lowercase()).or_insert(Centavos::ZERO) += b;
        }
        balances.push(b);
    }
    let mut pst = conn.prepare("SELECT id, name, target_amount FROM pockets WHERE account_id = ?1 ORDER BY id")?;
    let mut accounts = Vec::new();
    for ((id, name, kind, purpose, insured, bank, rate, as_of), bal) in raw.into_iter().zip(balances) {
        let saving = matches!(purpose.as_str(), "emergency" | "sinking" | "goal");
        let warn = if purpose == "emergency" && !(insured && matches!(kind.as_str(), "bank" | "savings")) {
            Some("Keep the emergency fund in an insured bank deposit.".to_string())
        } else if kind == "ewallet" && saving {
            Some("E-wallet balances are e-money, not PDIC-insured deposits.".to_string())
        } else if matches!(kind.as_str(), "bank" | "savings") && per_bank.get(&bank.to_lowercase()).is_some_and(|t| *t > PDIC_COVER) {
            Some("Over ₱1,000,000 at this bank: PDIC covers up to ₱1M per depositor per bank.".to_string())
        } else {
            None
        };
        let as_of_d = as_of.as_deref().map(crate::repo::parse_date).transpose()?;
        let rate_text = rate.map(|bp| {
            let pct = if bp % 100 == 0 { format!("{}", bp / 100) } else if bp % 10 == 0 { format!("{}.{}", bp / 100, (bp % 100) / 10) } else { format!("{}.{:02}", bp / 100, bp % 100) };
            match as_of_d {
                Some(d) => format!("{pct}% a year · as of {}", d.format("%b %-d, %Y")),
                None => format!("{pct}% a year"),
            }
        });
        let rate_stale = rate.is_some() && as_of_d.is_none_or(|d| (today - d).num_days() > 183);
        let pockets = pst
            .query_map([id], |r| Ok(PocketRow { id: r.get(0)?, name: r.get(1)?, target: r.get::<_, Option<i64>>(2)?.map(|t| peso(Centavos(t))) }))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        accounts.push(AccountRow { id, balance: peso(bal), name, kind, purpose, insured, warn, rate_text, rate_stale, pockets });
    }
    let mut st = conn.prepare(
        "SELECT id, name, type, window_start_day, window_end_day, expected_amount FROM income_schedules WHERE active = 1 ORDER BY window_start_day",
    )?;
    let mut schedules = st
        .query_map([], |r| {
            let (s, e): (u32, u32) = (r.get(3)?, r.get(4)?);
            let ty: String = r.get(2)?;
            let amount = Centavos(r.get(5)?);
            let days = if s == e { format!("the {}", ordinal(s)) } else { format!("the {}–{}", ordinal(s), ordinal(e)) };
            Ok(ScheduleRow {
                id: r.get(0)?,
                name: r.get(1)?,
                suggestion: None,
                suggest_start: s,
                suggest_end: e,
                suggest_amount: amount.format_peso(),
                start_day: s,
                end_day: e,
                amount: amount.format_peso(),
                line: format!("{}{} · {days}", if ty == "incentive" { "Usually " } else { "About " }, peso(amount)),
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut cst = conn.prepare(
        "SELECT actual_date, actual_amount FROM income_events WHERE schedule_id = ?1 AND actual_date IS NOT NULL AND actual_amount IS NOT NULL ORDER BY actual_date",
    )?;
    for sch in schedules.iter_mut() {
        let credits = cst
            .query_map([sch.id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .filter_map(|(d, a)| crate::repo::parse_date(&d).ok().map(|d| (chrono::Datelike::day(&d), Centavos(a))))
            .collect::<Vec<_>>();
        let expected = budget_core::money::parse_amount(&sch.amount).unwrap_or(Centavos::ZERO);
        let (w, a) = budget_core::payday::learn_schedule(&credits, (sch.start_day, sch.end_day), expected);
        let mut parts = Vec::new();
        if let Some((lo, hi)) = w {
            sch.suggest_start = lo;
            sch.suggest_end = hi;
            parts.push(if lo == hi { format!("lands on the {}", ordinal(lo)) } else { format!("lands on the {}–{}", ordinal(lo), ordinal(hi)) });
        }
        if let Some(a) = a {
            sch.suggest_amount = a.format_peso();
            parts.push(format!("is {}", peso(a)));
        }
        if !parts.is_empty() {
            sch.suggestion = Some(format!("The last two credits: it {}.", parts.join(" and ")));
        }
    }
    let mut st = conn.prepare("SELECT id, key, name FROM category_groups ORDER BY sort, id")?;
    let groups_raw = st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut st = conn.prepare("SELECT id, name, kind, active FROM categories WHERE group_id = ?1 ORDER BY sort, id")?;
    let mut groups = Vec::new();
    for (gid, key, name) in groups_raw {
        let categories = st
            .query_map([gid], |r| Ok(CategoryRow { id: r.get(0)?, name: r.get(1)?, kind: r.get(2)?, active: r.get(3)? }))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        groups.push(GroupRow { key, name, categories });
    }
    let mut st = conn.prepare(
        "SELECT b.id, b.name, b.category_id, b.amount, b.due_day, s.name FROM recurring_bills b
         LEFT JOIN income_schedules s ON s.id = b.pay_event_schedule_id WHERE b.active = 1 ORDER BY b.due_day",
    )?;
    let bills = st
        .query_map([], |r| {
            let day: u32 = r.get(4)?;
            let amount = Centavos(r.get(3)?);
            let from: Option<String> = r.get(5)?;
            Ok(BillRow {
                id: r.get(0)?,
                name: r.get(1)?,
                category_id: r.get(2)?,
                amount: amount.format_peso(),
                due_day: day,
                line: format!("{} · due the {}{}", peso(amount), ordinal(day), from.map(|f| format!(" · from {}", f.to_lowercase())).unwrap_or_default()),
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut st = conn.prepare(
        "SELECT c.id, c.name FROM categories c JOIN category_groups g ON g.id = c.group_id
         WHERE c.active = 1 AND (g.key IN ('needs','subscriptions','family','work','tax') OR c.key IN ('moto_registration','moto_insurance')) ORDER BY g.sort, c.sort",
    )?;
    let bill_categories = st
        .query_map([], |r| Ok(BillCategory { id: r.get(0)?, label: r.get(1)? }))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let bill_suggestions = bill_suggestions(conn, today)?;
    Ok(SettingsView { accounts, schedules, bills, bill_categories, bill_suggestions, groups })
}

/// Adds or edits a recurring bill (`id` None = new). It is matched to the payroll whose
/// window starts on or before its due day (§5.1).
pub fn save_bill(conn: &Connection, id: Option<i64>, name: &str, category_id: i64, amount_text: &str, due_day: u32) -> Result<i64> {
    let name = name.trim();
    if name.is_empty() {
        return Err(DbError::Invalid("the bill needs a name".into()));
    }
    if !(1..=31).contains(&due_day) {
        return Err(DbError::Invalid("the due day must be from 1 to 31".into()));
    }
    let amount = parse_amount(amount_text).filter(|a| a.get() > 0).ok_or_else(|| DbError::Invalid("check the amount".into()))?;
    let mut st = conn.prepare("SELECT id, window_start_day FROM income_schedules WHERE active = 1 AND type = 'payroll'")?;
    let payrolls = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<Vec<(i64, u32)>, _>>()?;
    let sched = crate::onboarding::funding_payroll(&payrolls, due_day);
    match id {
        Some(id) => {
            let n = conn.execute(
                "UPDATE recurring_bills SET name = ?1, category_id = ?2, amount = ?3, due_day = ?4, pay_event_schedule_id = ?5 WHERE id = ?6",
                params![name, category_id, amount.get(), due_day, sched, id],
            )?;
            if n == 0 { Err(DbError::NotFound("bill")) } else { Ok(id) }
        }
        None => {
            conn.execute(
                "INSERT INTO recurring_bills (name, category_id, amount, due_day, pay_event_schedule_id) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![name, category_id, amount.get(), due_day, sched],
            )?;
            Ok(conn.last_insert_rowid())
        }
    }
}

pub fn remove_bill(conn: &Connection, id: i64) -> Result<()> {
    conn.execute("UPDATE recurring_bills SET active = 0 WHERE id = ?1", [id])?;
    Ok(())
}

fn check<'a>(v: &'a str, allowed: &[&str], what: &str) -> Result<&'a str> {
    if allowed.contains(&v) { Ok(v) } else { Err(DbError::Invalid(format!("unknown {what}"))) }
}

/// Edits an account's name, purpose and insured flag (balances come from transactions).
pub fn update_account(conn: &Connection, id: i64, name: &str, purpose: &str, insured: bool) -> Result<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(DbError::Invalid("the account needs a name".into()));
    }
    let purpose = check(purpose, &["spending", "bills", "emergency", "sinking", "goal"], "purpose")?;
    let n = conn.execute("UPDATE accounts SET name = ?1, purpose = ?2, insured = ?3 WHERE id = ?4", params![name, purpose, insured, id])?;
    if n == 0 { Err(DbError::NotFound("account")) } else { Ok(()) }
}

/// Sets or clears an account's interest rate (typed percent), dated today (§7.3).
pub fn set_rate(conn: &Connection, id: i64, rate_text: &str, today: chrono::NaiveDate) -> Result<()> {
    if rate_text.trim().is_empty() {
        conn.execute("UPDATE accounts SET interest_rate_bp = NULL, rate_as_of = NULL WHERE id = ?1", [id])?;
        return Ok(());
    }
    let bp = budget_core::money::parse_percent_bp(rate_text).ok_or_else(|| DbError::Invalid("check the rate (e.g. 2.5)".into()))?;
    conn.execute("UPDATE accounts SET interest_rate_bp = ?1, rate_as_of = ?2 WHERE id = ?3", params![bp, crate::repo::date_str(today), id])?;
    Ok(())
}

/// A named pocket (envelope) inside an account, e.g. the registration fund in savings (§7.1).
pub fn add_pocket(conn: &Connection, account_id: i64, name: &str, target_text: &str) -> Result<i64> {
    let name = name.trim();
    if name.is_empty() {
        return Err(DbError::Invalid("the pocket needs a name".into()));
    }
    let target = if target_text.trim().is_empty() {
        None
    } else {
        Some(parse_amount(target_text).filter(|a| a.get() > 0).ok_or_else(|| DbError::Invalid("check the target".into()))?.get())
    };
    conn.execute("INSERT INTO pockets (account_id, name, target_amount) VALUES (?1, ?2, ?3)", params![account_id, name, target])?;
    Ok(conn.last_insert_rowid())
}

pub fn remove_pocket(conn: &Connection, id: i64) -> Result<()> {
    conn.execute("DELETE FROM pockets WHERE id = ?1 AND goal_id IS NULL", [id])?;
    Ok(())
}

/// Adds an account with today's balance as its opening balance.
pub fn add_account(conn: &Connection, name: &str, kind: &str, purpose: &str, insured: bool, balance_text: &str) -> Result<i64> {
    let name = name.trim();
    if name.is_empty() {
        return Err(DbError::Invalid("the account needs a name".into()));
    }
    let kind = check(kind, &["bank", "ewallet", "cash", "savings"], "account type")?;
    let purpose = check(purpose, &["spending", "bills", "emergency", "sinking", "goal"], "purpose")?;
    let bal = if balance_text.trim().is_empty() {
        Centavos::ZERO
    } else {
        parse_amount(balance_text).filter(|a| !a.is_negative()).ok_or_else(|| DbError::Invalid("check the balance".into()))?
    };
    crate::repo::insert_account(conn, &crate::repo::NewAccount { name, kind, institution: None, insured, purpose, opening_balance: bal })
}

/// Hides an account from lists; its history stays.
pub fn archive_account(conn: &Connection, id: i64) -> Result<()> {
    conn.execute("UPDATE accounts SET active = 0 WHERE id = ?1", [id])?;
    Ok(())
}

/// Edits a pay schedule's window and rough amount (§2.1, §11 #3).
pub fn update_schedule(conn: &Connection, id: i64, start_day: u32, end_day: u32, amount_text: &str) -> Result<()> {
    if !(1..=31).contains(&start_day) || !(1..=31).contains(&end_day) {
        return Err(DbError::Invalid("payday must be a day from 1 to 31".into()));
    }
    let amount = parse_amount(amount_text).filter(|a| !a.is_negative()).ok_or_else(|| DbError::Invalid("check the amount".into()))?;
    let n = conn.execute(
        "UPDATE income_schedules SET window_start_day = ?1, window_end_day = ?2, expected_amount = ?3 WHERE id = ?4",
        params![start_day, end_day.max(start_day), amount.get(), id],
    )?;
    if n == 0 { return Err(DbError::NotFound("pay schedule")); }
    // Expected (not yet received) events follow the new schedule next time they're generated.
    conn.execute("DELETE FROM income_events WHERE schedule_id = ?1 AND actual_date IS NULL AND status <> 'skipped'", [id])?;
    Ok(())
}

/// Shows or hides a category in pickers (history keeps it).
pub fn set_category_active(conn: &Connection, id: i64, active: bool) -> Result<()> {
    conn.execute("UPDATE categories SET active = ?1 WHERE id = ?2", params![active, id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Db, DbKey};

    #[test]
    fn settings_from_the_design_fixture() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        let ids = crate::fixtures::load_design_state(&mut db).unwrap();
        let c = db.conn();
        let v = view(c).unwrap();
        assert_eq!(v.accounts.len(), 5); // cards are listed under Cards
        let savings = v.accounts.iter().find(|a| a.id == ids.savings).unwrap();
        assert_eq!(savings.balance, "₱5,760");
        assert!(savings.warn.is_none());
        assert_eq!(v.schedules.len(), 3);
        assert_eq!(v.schedules[0].line, "About ₱17,500 · the 2nd–3rd");
        assert!(v.groups.iter().any(|g| g.key == "needs" && g.categories.iter().any(|k| k.name == "Groceries")));

        let today = crate::fixtures::design_today();
        set_rate(c, ids.savings, "2.5", today).unwrap();
        add_pocket(c, ids.savings, "Registration fund", "1,800").unwrap();
        let v = view_at(c, today).unwrap();
        let sv = v.accounts.iter().find(|a| a.id == ids.savings).unwrap();
        assert_eq!(sv.rate_text.as_deref(), Some("2.5% a year · as of Dec 18, 2026"));
        assert!(!sv.rate_stale);
        assert_eq!(sv.pockets[0].target.as_deref(), Some("₱1,800"));
        assert!(view_at(c, today + chrono::Duration::days(200)).unwrap().accounts.iter().find(|a| a.id == ids.savings).unwrap().rate_stale);
        assert!(set_rate(c, ids.savings, "abc", today).is_err());
        update_account(c, ids.gcash, "GCash", "emergency", false).unwrap();
        let v = view(c).unwrap();
        assert!(v.accounts.iter().find(|a| a.id == ids.gcash).unwrap().warn.is_some());

        // The design's 2nd payroll arrived on the 17th (window 17–18): nothing to learn.
        assert!(view(c).unwrap().schedules.iter().all(|s| s.suggestion.is_none()));
        update_schedule(c, 1, 2, 3, "18,000").unwrap();
        assert_eq!(view(c).unwrap().schedules[0].amount, "₱18,000");
        assert!(update_schedule(c, 1, 0, 3, "1").is_err());
        let id = add_account(c, "Cash jar", "cash", "spending", false, "500").unwrap();
        assert_eq!(account_balance(c, id).unwrap(), Centavos::from_pesos(500));

        // Bills: the fixture's internet bill (22nd) is covered by the 2nd payroll.
        let v = view(c).unwrap();
        assert_eq!(v.bills[0].line, "₱1,499 · due the 22nd · from 2nd payroll");
        let elec = crate::repo::category_id(c, "electricity").unwrap();
        let b = save_bill(c, None, "Meralco", elec, "2,350", 5).unwrap();
        let v = view(c).unwrap();
        assert_eq!(v.bills[0].line, "₱2,350 · due the 5th · from 1st payroll");
        save_bill(c, Some(b), "Meralco", elec, "2,400", 6).unwrap();
        remove_bill(c, b).unwrap();
        assert_eq!(view(c).unwrap().bills.len(), 1);
        assert!(save_bill(c, None, "", elec, "1", 5).is_err());
        // Paying the internet bill (an expense in its category) takes it off this month's dues.
        let today = crate::fixtures::design_today();
        let has = |c: &Connection| crate::views::upcoming_dues(c, today, today + chrono::Duration::days(14)).unwrap().iter().any(|d| d.name == "Home internet");
        assert!(has(c));
        let net = crate::repo::category_id(c, "internet").unwrap();
        let ts = budget_core::time::manila_to_unix(today, 9, 0).unwrap();
        crate::repo::insert_transaction(c, &crate::repo::NewTransaction::expense(ts, Centavos::from_pesos(1_499), ids.payroll_account, net)).unwrap();
        assert!(!has(c));

        // Three months of the same Meralco payment become a suggested bill.
        for (m, d) in [(10u32, 4u32), (11, 5), (12, 6)] {
            let ts = budget_core::time::manila_to_unix(chrono::NaiveDate::from_ymd_opt(2026, m, d).unwrap(), 10, 0).unwrap();
            let mut t = crate::repo::NewTransaction::expense(ts, Centavos::from_pesos(2_350), ids.payroll_account, elec);
            t.merchant = Some("MERALCO");
            crate::repo::insert_transaction(c, &t).unwrap();
        }
        let s = view_at(c, today).unwrap().bill_suggestions;
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].line, "₱2,350 around the 5th · seen 3 months");
        save_bill(c, None, &s[0].name, s[0].category_id, &s[0].amount_text, s[0].due_day).unwrap();
        assert!(view_at(c, today).unwrap().bill_suggestions.is_empty());
    }
}
