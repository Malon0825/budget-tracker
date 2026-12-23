//! First-launch onboarding (PLAN §11): pay schedules with rough amounts, accounts (incl.
//! where the emergency fund lives), cards, loans and BNPL, the motorcycle, and a rough
//! essentials figure. Everything is saved in one transaction when the user confirms.
//! Amounts arrive as typed text and are parsed here; the frontend never does money math.

use budget_core::Centavos;
use budget_core::money::parse_amount;
use chrono::NaiveDate;
use rusqlite::{Connection, params};
use serde::Deserialize;

use crate::error::{DbError, Result};
use crate::repo::{NewAccount, date_str, get_setting, insert_account, set_setting};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayInput {
    pub start_day: u32,
    pub end_day: u32,
    pub amount_text: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountInput {
    pub name: String,
    /// bank, ewallet, cash or savings
    pub kind: String,
    pub balance_text: String,
    /// spending, bills, emergency, sinking or goal
    pub purpose: String,
    pub insured: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardInput {
    pub issuer: String,
    pub last_digits: Option<String>,
    pub limit_text: String,
    pub statement_day: u32,
    pub due_day: u32,
    /// Balance on the latest statement (0 or blank: nothing owed).
    pub balance_text: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoanInput {
    /// cash, product or bnpl
    pub kind: String,
    pub lender: String,
    pub purpose: Option<String>,
    pub installment_text: String,
    /// monthly or semi_monthly
    pub frequency: String,
    pub due_day: u32,
    /// Installments in the whole loan, and how many are still to pay.
    pub term: u32,
    pub left: u32,
    /// A card installment plan ("convert to installment"): the card it sits on (§4B.1).
    #[serde(default)]
    pub card_account_id: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnboardingInput {
    /// One or two payrolls a month (PLAN §2.1).
    pub payrolls: Vec<PayInput>,
    pub incentive: Option<PayInput>,
    pub accounts: Vec<AccountInput>,
    /// Index into `accounts` of the account pay lands in.
    pub payroll_account: usize,
    pub cards: Vec<CardInput>,
    pub loans: Vec<LoanInput>,
    /// none, paid or installment
    pub motorcycle: String,
    pub motorcycle_loan: Option<LoanInput>,
    pub essentials_text: String,
}

fn invalid(msg: impl Into<String>) -> DbError {
    DbError::Invalid(msg.into())
}

/// Blank means zero; anything else must parse and not be negative.
fn amount(text: &str, what: &str) -> Result<Centavos> {
    if text.trim().is_empty() {
        return Ok(Centavos::ZERO);
    }
    parse_amount(text).filter(|a| !a.is_negative()).ok_or_else(|| invalid(format!("check the amount for {what}")))
}

fn day(d: u32, what: &str) -> Result<u32> {
    if (1..=31).contains(&d) { Ok(d) } else { Err(invalid(format!("{what} must be a day from 1 to 31"))) }
}

/// True until onboarding is finished. A database that already has accounts (made before
/// onboarding existed, or loaded with demo data) counts as onboarded.
pub fn needs_onboarding(conn: &Connection) -> Result<bool> {
    if get_setting(conn, "onboarded")?.is_some() {
        return Ok(false);
    }
    let has: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM accounts)", [], |r| r.get(0))?;
    Ok(!has)
}

pub fn mark_onboarded(conn: &Connection) -> Result<()> {
    set_setting(conn, "onboarded", "true")
}

/// The payroll that funds a due on `due_day`: the latest payroll window starting on or
/// before that day, or the last one of the month before (PLAN §5.1).
pub(crate) fn funding_payroll(payrolls: &[(i64, u32)], due_day: u32) -> Option<i64> {
    payrolls
        .iter()
        .filter(|(_, start)| *start <= due_day)
        .max_by_key(|(_, start)| *start)
        .or_else(|| payrolls.iter().max_by_key(|(_, start)| *start))
        .map(|(id, _)| *id)
}

pub(crate) fn insert_loan(conn: &Connection, l: &LoanInput, today: NaiveDate, payrolls: &[(i64, u32)]) -> Result<i64> {
    let kind = match l.kind.as_str() {
        k @ ("cash" | "product" | "bnpl") => k,
        _ => return Err(invalid("unknown loan type")),
    };
    let freq = if l.frequency == "semi_monthly" { "semi_monthly" } else { "monthly" };
    let lender = l.lender.trim();
    if lender.is_empty() {
        return Err(invalid("enter who the loan is from"));
    }
    let inst = amount(&l.installment_text, lender)?;
    if inst.get() == 0 {
        return Err(invalid(format!("enter the installment for {lender}")));
    }
    if l.term == 0 || l.left == 0 || l.left > l.term {
        return Err(invalid(format!("payments left for {lender} must be between 1 and the total")));
    }
    let due_day = day(l.due_day, "The due day")?;
    let (total, prior) = budget_core::loans::from_installments(inst, l.term, l.left).ok_or_else(|| invalid("amount too large"))?;
    let purpose = l.purpose.as_deref().map(str::trim).filter(|p| !p.is_empty());
    // The amount borrowed isn't asked; the total payable stands in until the user edits it.
    conn.execute(
        "INSERT INTO loans (type, lender, purpose, principal, total_payable, installment_amount, frequency, due_day,
           pay_event_schedule_id, term_count, start_date, prior_payments, prior_paid, card_account_id)
         VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            kind, lender, purpose, total.get(), inst.get(), freq, due_day,
            funding_payroll(payrolls, due_day), l.term, date_str(today), l.term - l.left, prior.get(), l.card_account_id
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub(crate) fn insert_card(c: &Connection, k: &CardInput, today: NaiveDate, payrolls: &[(i64, u32)]) -> Result<i64> {
    let issuer = k.issuer.trim();
    if issuer.is_empty() {
        return Err(invalid("enter the card's bank"));
    }
    let digits = k.last_digits.as_deref().map(str::trim).filter(|d| !d.is_empty());
    if digits.is_some_and(|d| d.len() > 4 || !d.chars().all(|c| c.is_ascii_digit())) {
        return Err(invalid("last digits: up to 4 numbers"));
    }
    let name = match digits {
        Some(d) => format!("{issuer} card ··{d}"),
        None => format!("{issuer} card"),
    };
    let account = insert_account(c, &NewAccount {
        name: &name, kind: "credit", institution: Some(issuer), insured: false, purpose: "spending", opening_balance: Centavos::ZERO,
    })?;
    let (sd, dd) = (day(k.statement_day, "Statement day")?, day(k.due_day, "Due day")?);
    c.execute(
        "INSERT INTO credit_cards (account_id, issuer, last_digits, credit_limit, statement_day, due_day, pay_event_schedule_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![account, issuer, digits, amount(&k.limit_text, &name)?.get(), sd, dd, funding_payroll(payrolls, dd)],
    )?;
    let bal = amount(&k.balance_text, &name)?;
    if bal.get() > 0 {
        let (stmt, due) = budget_core::cards::latest_statement(today, sd, dd);
        let min = budget_core::cards::minimum_due(bal, 300, Centavos::from_pesos(500));
        c.execute(
            "INSERT INTO card_statements (account_id, statement_date, due_date, statement_balance, minimum_due, status)
             VALUES (?1, ?2, ?3, ?4, ?5, 'open')",
            params![account, date_str(stmt), date_str(due), bal.get(), min.get()],
        )?;
    }
    Ok(account)
}

/// Saves the onboarding answers. Fails without saving anything if an answer is invalid.
pub fn apply(conn: &mut Connection, input: &OnboardingInput, today: NaiveDate) -> Result<()> {
    if input.payrolls.is_empty() || input.payrolls.len() > 2 {
        return Err(invalid("add one or two payrolls"));
    }
    if input.accounts.is_empty() {
        return Err(invalid("add the account your pay lands in"));
    }
    if input.payroll_account >= input.accounts.len() {
        return Err(invalid("choose the account your pay lands in"));
    }
    let tx = conn.transaction()?;
    let c = &*tx;

    let mut account_ids = Vec::with_capacity(input.accounts.len());
    for a in &input.accounts {
        let name = a.name.trim();
        if name.is_empty() {
            return Err(invalid("every account needs a name"));
        }
        let kind = match a.kind.as_str() {
            k @ ("bank" | "ewallet" | "cash" | "savings") => k,
            _ => return Err(invalid("unknown account type")),
        };
        let purpose = match a.purpose.as_str() {
            p @ ("spending" | "bills" | "emergency" | "sinking" | "goal") => p,
            _ => return Err(invalid("unknown account purpose")),
        };
        account_ids.push(insert_account(c, &NewAccount {
            name,
            kind,
            institution: None,
            insured: a.insured,
            purpose,
            opening_balance: amount(&a.balance_text, name)?,
        })?);
    }
    let pay_account = account_ids[input.payroll_account];

    let mut payrolls = Vec::new();
    let n = input.payrolls.len();
    for (i, p) in input.payrolls.iter().enumerate() {
        let (s, e) = (day(p.start_day, "Payday")?, day(p.end_day, "Payday")?);
        let name = if n == 1 { "Payroll".to_string() } else if i == 0 { "1st payroll".to_string() } else { "2nd payroll".to_string() };
        c.execute(
            "INSERT INTO income_schedules (name, type, window_start_day, window_end_day, expected_amount, amount_is_variable, account_id)
             VALUES (?1, 'payroll', ?2, ?3, ?4, 0, ?5)",
            params![name, s, e.max(s), amount(&p.amount_text, &name)?.get(), pay_account],
        )?;
        payrolls.push((c.last_insert_rowid(), s));
    }
    if let Some(p) = &input.incentive {
        let (s, e) = (day(p.start_day, "Incentive day")?, day(p.end_day, "Incentive day")?);
        c.execute(
            "INSERT INTO income_schedules (name, type, window_start_day, window_end_day, expected_amount, amount_is_variable, account_id)
             VALUES ('Incentives', 'incentive', ?1, ?2, ?3, 1, ?4)",
            params![s, e.max(s), amount(&p.amount_text, "incentives")?.get(), pay_account],
        )?;
    }

    for k in &input.cards {
        insert_card(c, k, today, &payrolls)?;
    }

    for l in &input.loans {
        insert_loan(c, l, today, &payrolls)?;
    }

    match input.motorcycle.as_str() {
        "none" => {}
        "paid" => {
            c.execute("INSERT INTO vehicles (name) VALUES ('Motorcycle')", [])?;
        }
        "installment" => {
            let l = input.motorcycle_loan.as_ref().ok_or_else(|| invalid("enter the motorcycle installment"))?;
            let l = LoanInput { kind: "product".into(), purpose: Some("Motorcycle".into()), ..l.clone() };
            let loan = insert_loan(c, &l, today, &payrolls)?;
            c.execute("INSERT INTO vehicles (name, loan_id) VALUES ('Motorcycle', ?1)", [loan])?;
        }
        _ => return Err(invalid("unknown motorcycle answer")),
    }

    let essentials = amount(&input.essentials_text, "essentials")?;
    set_setting(c, "essentials_monthly", &essentials.get().to_string())?;
    set_setting(c, "pay_since", &date_str(today))?;
    mark_onboarded(c)?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Db, DbKey, repo};

    fn input() -> OnboardingInput {
        let loan = |kind: &str, lender: &str, inst: &str, due, term, left| LoanInput {
            kind: kind.into(), lender: lender.into(), purpose: None, installment_text: inst.into(),
            frequency: "monthly".into(), due_day: due, term, left, card_account_id: None,
        };
        OnboardingInput {
            payrolls: vec![
                PayInput { start_day: 2, end_day: 3, amount_text: "17,500".into() },
                PayInput { start_day: 17, end_day: 18, amount_text: "17500".into() },
            ],
            incentive: Some(PayInput { start_day: 8, end_day: 10, amount_text: "3200".into() }),
            accounts: vec![
                AccountInput { name: "BPI payroll".into(), kind: "bank".into(), balance_text: "8,000".into(), purpose: "spending".into(), insured: true },
                AccountInput { name: "GCash".into(), kind: "ewallet".into(), balance_text: "".into(), purpose: "spending".into(), insured: false },
                AccountInput { name: "RCBC savings".into(), kind: "savings".into(), balance_text: "5760".into(), purpose: "emergency".into(), insured: true },
            ],
            payroll_account: 0,
            cards: vec![CardInput {
                issuer: "RCBC".into(), last_digits: Some("42".into()), limit_text: "50000".into(),
                statement_day: 10, due_day: 30, balance_text: "26,300".into(),
            }],
            loans: vec![loan("product", "Home Credit", "3000", 20, 12, 3)],
            motorcycle: "installment".into(),
            motorcycle_loan: Some(loan("cash", "Motortrade", "4,100", 5, 36, 20)),
            essentials_text: "12000".into(),
        }
    }

    fn db() -> Db {
        Db::open_in_memory(&DbKey::from_bytes([7; 32])).unwrap()
    }

    #[test]
    fn saves_everything_and_derives_balances() {
        let mut db = db();
        assert!(needs_onboarding(db.conn()).unwrap());
        let today = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        apply(db.conn_mut(), &input(), today).unwrap();
        let c = db.conn();
        assert!(!needs_onboarding(c).unwrap());
        let q = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(q("SELECT count(*) FROM income_schedules"), 3);
        assert_eq!(q("SELECT count(*) FROM accounts"), 4); // 3 + the card
        // Home Credit: 12 × ₱3,000 with 3 left → ₱9,000 left, mapped to the 2nd payroll.
        let hc = q("SELECT id FROM loans WHERE lender = 'Home Credit'");
        assert_eq!(repo::loan_balance(c, hc).unwrap(), Centavos::from_pesos(9_000));
        assert_eq!(q("SELECT pay_event_schedule_id FROM loans WHERE lender = 'Home Credit'"), 2);
        // Motorcycle loan is a product loan linked to the vehicle; due on the 5th → 1st payroll.
        let moto = q("SELECT loan_id FROM vehicles");
        assert_eq!(repo::loan_balance(c, moto).unwrap(), Centavos::from_pesos(82_000));
        assert_eq!(q("SELECT pay_event_schedule_id FROM loans WHERE type = 'product' AND purpose = 'Motorcycle'"), 1);
        // Card: the 10 Dec statement, due 30 Dec, minimum 3% = ₱789.
        assert_eq!(q("SELECT minimum_due FROM card_statements"), Centavos::from_pesos(789).get());
        assert_eq!(repo::get_setting(c, "essentials_monthly").unwrap().as_deref(), Some("1200000"));
        // Spendable: only the payroll account and GCash.
        assert_eq!(crate::views::spendable_balance(c).unwrap(), Centavos::from_pesos(8_000));
    }

    #[test]
    fn a_card_can_be_added_after_setup() {
        let mut db = db();
        let mut i = input();
        i.cards.clear();
        let today = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        apply(db.conn_mut(), &i, today).unwrap();
        let mut k = CardInput { issuer: "BPI".into(), last_digits: Some("17".into()), limit_text: "30,000".into(), statement_day: 10, due_day: 30, balance_text: "2,500".into() };
        crate::loanbook::add_card(db.conn(), &k, today).unwrap();
        let (n, funded): (i64, bool) = db.conn().query_row("SELECT count(*), pay_event_schedule_id IS NOT NULL FROM credit_cards", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((n, funded), (1, true));
        assert_eq!(db.conn().query_row("SELECT statement_balance FROM card_statements", [], |r| r.get::<_, i64>(0)).unwrap(), 250_000);
        // A bad answer leaves no half-made account behind.
        k.statement_day = 40;
        assert!(crate::loanbook::add_card(db.conn(), &k, today).is_err());
        assert_eq!(db.conn().query_row("SELECT count(*) FROM accounts WHERE type = 'credit'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    }

    #[test]
    fn paydays_before_setup_are_not_late() {
        let mut db = db();
        let today = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        apply(db.conn_mut(), &input(), today).unwrap();
        repo::ensure_expected_income(db.conn(), today, &Default::default()).unwrap();
        let c = db.conn();
        let n = |w: &str| c.query_row(&format!("SELECT count(*) FROM income_events WHERE {w}"), [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(n("expected_date < '2026-12-24'"), 0);
        assert!(n("status = 'expected'") > 0, "January is still expected");
        // One that did slip through can be waved off, and stays off.
        let id: i64 = c.query_row("SELECT min(id) FROM income_events", [], |r| r.get(0)).unwrap();
        repo::skip_income(c, id).unwrap();
        repo::ensure_expected_income(c, today, &Default::default()).unwrap();
        assert_eq!(n("status = 'skipped'"), 1);
        assert_eq!(c.query_row("SELECT count(*) FROM transactions WHERE type = 'income'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }

    #[test]
    fn invalid_answers_save_nothing() {
        let mut db = db();
        let mut bad = input();
        bad.loans[0].left = 13;
        assert!(apply(db.conn_mut(), &bad, NaiveDate::from_ymd_opt(2026, 12, 18).unwrap()).is_err());
        let n: i64 = db.conn().query_row("SELECT count(*) FROM accounts", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        assert!(needs_onboarding(db.conn()).unwrap());
    }
}
