//! Fixture data that reproduces the design screens' state (PLAN §12.2, §12.4 M1):
//! Friday 18 December 2026, late afternoon, in the pay period that started with the
//! 2nd payroll on 17 Dec. Sample data only (PLAN §11 #19–20): real data comes from onboarding.

use budget_core::share::ShareMode;
use budget_core::time::manila_to_unix;
use budget_core::Centavos;
use chrono::NaiveDate;
use rusqlite::params;

use crate::Db;
use crate::error::Result;
use crate::repo::{NewAccount, NewTransaction, TxKind, category_id, date_str, insert_account, insert_transaction, tag_id};

pub fn design_today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 18).expect("valid date")
}

fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> i64 {
    manila_to_unix(NaiveDate::from_ymd_opt(y, m, d).expect("valid date"), h, min).expect("valid time")
}

fn p(pesos: i64) -> Centavos {
    Centavos::from_pesos(pesos)
}

pub struct FixtureIds {
    pub payroll_account: i64,
    pub gcash: i64,
    pub maya: i64,
    pub cash: i64,
    pub savings: i64,
    pub rcbc_visa: i64,
    pub bpi_mc: i64,
    pub salary_loan: i64,
    pub laptop_loan: i64,
    pub lending_app: i64,
    pub spaylater: i64,
}

/// Loads the design state into an empty (freshly migrated) database.
pub fn load_design_state(db: &mut Db) -> Result<FixtureIds> {
    let tx = db.conn_mut().transaction()?;
    let c = &*tx;

    let acct = |name, kind, inst, insured, purpose, open: i64| {
        insert_account(c, &NewAccount { name, kind, institution: inst, insured, purpose, opening_balance: p(open) })
    };
    // Opening balance as of March 2026, before the installments below; set so that today's
    // safe-to-spend matches the design (₱9,622).
    let payroll_account = acct("Payroll account", "bank", Some("BPI"), true, "spending", 114_596)?;
    let gcash = acct("GCash", "ewallet", Some("GCash"), false, "spending", 1_350)?;
    let maya = acct("Maya", "ewallet", Some("Maya"), false, "spending", 820)?;
    let cash = acct("Cash on hand", "cash", None, false, "spending", 1_200)?;
    let savings = acct("RCBC savings", "savings", Some("RCBC"), true, "emergency", 5_760)?;
    let rcbc_visa = acct("RCBC Visa", "credit", Some("RCBC"), false, "spending", 0)?;
    let bpi_mc = acct("BPI Mastercard", "credit", Some("BPI"), false, "spending", 0)?;

    // Pay schedules (PLAN §2.1).
    c.execute_batch(&format!(
        "INSERT INTO income_schedules (id, name, type, window_start_day, window_end_day, expected_amount, amount_is_variable, account_id) VALUES
           (1, '1st payroll', 'payroll', 2, 3, {pay}, 0, {payroll_account}),
           (2, 'Incentives', 'incentive', 8, 10, {inc}, 1, {payroll_account}),
           (3, '2nd payroll', 'payroll', 17, 18, {pay}, 0, {payroll_account});",
        pay = p(17_500).get(),
        inc = p(3_200).get(),
    ))?;
    for (sched, ty, expected, actual, amount) in [
        (1, "payroll", "2026-12-03", "2026-12-02", 17_500),
        (2, "incentive", "2026-12-10", "2026-12-09", 3_350),
        (3, "payroll", "2026-12-18", "2026-12-17", 17_500),
    ] {
        c.execute(
            "INSERT INTO income_events (schedule_id, type, expected_date, expected_amount, actual_date, actual_amount, status, account_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'received', ?7)",
            params![sched, ty, expected, p(amount).get(), actual, p(amount).get(), payroll_account],
        )?;
    }
    c.execute(
        "INSERT INTO pay_periods (income_event_id, start_date, end_date) VALUES (3, '2026-12-17', '2027-01-01')",
        [],
    )?;
    let period_id = c.last_insert_rowid();

    // Loans (design Loans screen). Payments history is generated so balances derive correctly.
    let loan = |ty: &str, lender: &str, purpose: &str, inst: i64, term: i64, due_day: u32, sched: i64,
                    first_pay: (i32, u32), paid: u32, cat: &str|
     -> Result<i64> {
        c.execute(
            "INSERT INTO loans (type, lender, purpose, principal, total_payable, installment_amount, frequency, due_day,
               pay_event_schedule_id, term_count, start_date)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'monthly', ?7, ?8, ?9, ?10)",
            params![
                ty, lender, purpose,
                p(inst * term * 85 / 100).get(), p(inst * term).get(), p(inst).get(), due_day, sched, term,
                date_str(NaiveDate::from_ymd_opt(first_pay.0, first_pay.1, 1).expect("valid"))
            ],
        )?;
        let id = c.last_insert_rowid();
        let cat_id = category_id(c, cat)?;
        let (mut y, mut m) = first_pay;
        for _ in 0..paid {
            let mut t = NewTransaction::expense(at(y, m, due_day, 9, 0), p(inst), payroll_account, cat_id);
            t.loan_id = Some(id);
            t.note = Some("Installment");
            insert_transaction(c, &t)?;
            (y, m) = budget_core::calendar::add_months(y, m, 1);
        }
        Ok(id)
    };
    let salary_loan = loan("cash", "Bank", "Salary loan", 4_250, 24, 5, 1, (2026, 3), 10, "salary_loan")?;
    let laptop_loan = loan("product", "Home Credit", "Laptop", 3_000, 12, 20, 3, (2026, 3), 9, "gadget_install")?;
    // December's installment was paid this morning: 5 of 7 paid, ₱4,200 left.
    let lending_app = loan("cash", "Lending app", "Emergency cash", 2_100, 7, 18, 3, (2026, 8), 5, "lending_app")?;
    let spaylater = loan("bnpl", "SPayLater", "Phone", 860, 12, 25, 3, (2026, 4), 8, "bnpl")?;
    // SPayLater isn't mapped to a payroll yet, so the design shows it as "not set aside".
    c.execute("UPDATE loans SET pay_event_schedule_id = NULL WHERE id = ?1", [spaylater])?;

    // Cards and statements (design Cards screen).
    c.execute_batch(&format!(
        "INSERT INTO credit_cards (account_id, issuer, last_digits, credit_limit, statement_day, due_day, min_due_pct_bp, min_due_floor, pay_event_schedule_id) VALUES
           ({rcbc_visa}, 'RCBC', '42', {l1}, 10, 30, 300, {f1}, NULL),
           ({bpi_mc}, 'BPI', '17', {l2}, 16, 5, 357, {f2}, 1);
         INSERT INTO card_statements (account_id, statement_date, due_date, statement_balance, minimum_due, interest_charged, status) VALUES
           ({rcbc_visa}, '2026-11-10', '2026-11-30', {s1}, {m1}, {i1}, 'revolving'),
           ({rcbc_visa}, '2026-12-10', '2026-12-30', {s2}, {m2}, {i2}, 'open'),
           ({bpi_mc}, '2026-11-16', '2026-12-05', {s3}, {m3}, 0, 'paid_in_full'),
           ({bpi_mc}, '2026-12-16', '2027-01-05', {s4}, {m4}, 0, 'open');",
        l1 = p(50_000).get(), f1 = p(500).get(), l2 = p(30_000).get(), f2 = p(850).get(),
        s1 = p(27_100).get(), m1 = p(813).get(), i1 = p(760).get(),
        s2 = p(26_300).get(), m2 = p(789).get(), i2 = p(740).get(),
        s3 = p(9_870).get(), m3 = p(850).get(),
        s4 = p(12_150).get(), m4 = p(850).get(),
    ))?;
    // RCBC Nov statement: ₱5,000 paid (revolving); BPI Nov statement paid in full.
    for (to, amt, (y, m, d)) in [(rcbc_visa, 5_000, (2026, 11, 28)), (bpi_mc, 9_870, (2026, 12, 3))] {
        insert_transaction(c, &NewTransaction {
            kind: TxKind::Transfer,
            to_account_id: Some(to),
            category_id: None,
            note: Some("Card payment"),
            ..NewTransaction::expense(at(y, m, d, 10, 0), p(amt), payroll_account, 0)
        })?;
    }

    // Recurring bill and the motorcycle.
    c.execute(
        "INSERT INTO recurring_bills (name, category_id, amount, due_day, pay_event_schedule_id) VALUES ('Home internet', ?1, ?2, 22, 3)",
        params![category_id(c, "internet")?, p(1_499).get()],
    )?;
    c.execute("INSERT INTO vehicles (name, odometer_start_km) VALUES ('Motorcycle', 18200)", [])?;
    let vehicle = c.last_insert_rowid();

    // Goal ladder: Level 2 Starter buffer, ₱9,000 in the RCBC savings account.
    c.execute(
        "INSERT INTO goals (level_id, kind, name, target_amount, account_id, status, started_at)
         SELECT id, 'buffer', 'Starter buffer', ?1, ?2, 'active', '2026-12-01' FROM goal_levels WHERE ordinal = 2",
        params![p(9_000).get(), savings],
    )?;

    // Spending since the 2nd payroll (17 Dec) — ₱1,180 yesterday, ₱735 today (design Home).
    let exp = |ts, amt, acct, cat: &str, merchant: &'static str, source: &'static str| -> Result<i64> {
        let mut t = NewTransaction::expense(ts, p(amt), acct, category_id(c, cat)?);
        t.merchant = Some(merchant);
        t.source = source;
        insert_transaction(c, &t)
    };
    exp(at(2026, 12, 17, 18, 20), 410, gcash, "groceries", "SM Supermarket", "auto")?;
    exp(at(2026, 12, 17, 16, 40), 120, gcash, "coffee", "Kape ni Juan", "auto")?;
    exp(at(2026, 12, 17, 19, 30), 650, cash, "restaurant", "Mang Inasal", "manual")?;
    exp(at(2026, 12, 18, 12, 10), 160, gcash, "meal", "Lunch", "auto")?;
    let fuel_tx = exp(at(2026, 12, 18, 15, 5), 300, maya, "fuel", "Petron", "auto")?;
    c.execute(
        "INSERT INTO fuel_logs (transaction_id, vehicle_id, milliliters, price_per_liter, full_tank) VALUES (?1, ?2, 2900, ?3, 0)",
        params![fuel_tx, vehicle, 10_345],
    )?;
    let merienda = insert_transaction(c, &NewTransaction {
        share: ShareMode::HALF,
        merchant: Some("Milk tea + siomai"),
        ..NewTransaction::expense(at(2026, 12, 18, 16, 15), p(360), gcash, category_id(c, "snacks")?)
    })?;
    exp(at(2026, 12, 18, 17, 40), 95, cash, "groceries", "Puregold", "receipt")?;

    // Today's pickup run, with the merienda tagged to it.
    let pickup = tag_id(c, "pickup_run")?;
    c.execute("INSERT INTO outings (tag_id, date, status) VALUES (?1, '2026-12-18', 'spent')", [pickup])?;
    let outing = c.last_insert_rowid();
    c.execute(
        "INSERT INTO transaction_tags (transaction_id, tag_id, outing_id) VALUES (?1, ?2, ?3)",
        params![merienda, pickup, outing],
    )?;
    c.execute("UPDATE transactions SET pay_period_id = ?1 WHERE occurred_at >= ?2", params![period_id, at(2026, 12, 17, 0, 0)])?;

    tx.commit()?;
    Ok(FixtureIds { payroll_account, gcash, maya, cash, savings, rcbc_visa, bpi_mc, salary_loan, laptop_loan, lending_app, spaylater })
}
