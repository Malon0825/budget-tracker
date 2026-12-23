//! Loans after onboarding (PLAN §4, §10 "Loans: CRUD, link payments"): add, edit, log an
//! installment payment, mark paid off. Balances stay derived from payments (§8).

use budget_core::Centavos;
use budget_core::money::parse_amount;
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{DbError, Result};
use crate::onboarding::{LoanInput, insert_loan};
use crate::repo::{NewTransaction, category_id, insert_transaction};

fn payrolls(conn: &Connection) -> Result<Vec<(i64, u32)>> {
    let mut st = conn.prepare("SELECT id, window_start_day FROM income_schedules WHERE active = 1 AND type = 'payroll'")?;
    let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(v)
}

pub fn add_loan(conn: &Connection, l: &LoanInput, today: NaiveDate) -> Result<i64> {
    insert_loan(conn, l, today, &payrolls(conn)?)
}

/// A credit card added after onboarding, with its latest statement if something is owed.
pub fn add_card(conn: &Connection, k: &crate::onboarding::CardInput, today: NaiveDate) -> Result<i64> {
    let tx = conn.unchecked_transaction()?;
    let id = crate::onboarding::insert_card(&tx, k, today, &payrolls(&tx)?)?;
    tx.commit()?;
    Ok(id)
}

/// Edits what can change on a running loan. Payment history and totals stay as they are.
pub fn update_loan(conn: &Connection, id: i64, lender: &str, purpose: &str, installment_text: &str, due_day: u32) -> Result<()> {
    let lender = lender.trim();
    if lender.is_empty() {
        return Err(DbError::Invalid("enter who the loan is from".into()));
    }
    if !(1..=31).contains(&due_day) {
        return Err(DbError::Invalid("the due day must be from 1 to 31".into()));
    }
    let inst = parse_amount(installment_text).filter(|a| a.get() > 0).ok_or_else(|| DbError::Invalid("check the installment".into()))?;
    let purpose = Some(purpose.trim()).filter(|p| !p.is_empty());
    let sched = crate::onboarding::funding_payroll(&payrolls(conn)?, due_day);
    let n = conn.execute(
        "UPDATE loans SET lender = ?1, purpose = ?2, installment_amount = ?3, due_day = ?4, pay_event_schedule_id = ?5 WHERE id = ?6",
        params![lender, purpose, inst.get(), due_day, sched, id],
    )?;
    if n == 0 { Err(DbError::NotFound("loan")) } else { Ok(()) }
}

/// Logs an installment paid from `account_id`. The amount defaults to the installment.
/// Marks the loan paid once nothing is left.
pub fn pay_installment(conn: &mut Connection, loan_id: i64, account_id: i64, amount_text: &str, occurred_at: i64) -> Result<i64> {
    let tx = conn.transaction()?;
    let (kind, inst, lender, purpose): (String, i64, String, Option<String>) = tx
        .query_row("SELECT type, installment_amount, lender, purpose FROM loans WHERE id = ?1 AND status = 'active'", [loan_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?
        .ok_or(DbError::NotFound("active loan"))?;
    let amount = if amount_text.trim().is_empty() {
        Centavos(inst)
    } else {
        parse_amount(amount_text).filter(|a| a.get() > 0).ok_or_else(|| DbError::Invalid("check the amount".into()))?
    };
    // Loan payments land in the loan groups (§3), by loan type.
    let cat = category_id(&tx, match kind.as_str() { "cash" => "bank_loan", "bnpl" => "bnpl", _ => "gadget_install" })?;
    let note = format!("{} installment", purpose.as_deref().filter(|p| !p.is_empty()).unwrap_or(&lender));
    let id = insert_transaction(&tx, &NewTransaction {
        loan_id: Some(loan_id),
        merchant: Some(&lender),
        note: Some(&note),
        ..NewTransaction::expense(occurred_at, amount, account_id, cat)
    })?;
    if crate::repo::loan_balance(&tx, loan_id)?.get() == 0 {
        tx.execute("UPDATE loans SET status = 'paid' WHERE id = ?1", [loan_id])?;
        crate::journey::loan_closed(&tx, loan_id)?;
    }
    tx.commit()?;
    Ok(id)
}

/// The amount actually borrowed (for the effective rate, §4B.5). Must not exceed the total.
pub fn set_borrowed(conn: &Connection, id: i64, amount_text: &str) -> Result<()> {
    let total: i64 = conn
        .query_row("SELECT total_payable FROM loans WHERE id = ?1", [id], |r| r.get(0))
        .optional()?
        .ok_or(DbError::NotFound("loan"))?;
    let amt = parse_amount(amount_text).filter(|a| a.get() > 0 && a.get() <= total).ok_or_else(|| DbError::Invalid("the amount borrowed must be above ₱0 and not more than the total".into()))?;
    conn.execute("UPDATE loans SET principal = ?1 WHERE id = ?2", params![amt.get(), id])?;
    Ok(())
}

/// The user says the loan is settled (e.g. paid off early outside the app).
pub fn mark_paid(conn: &Connection, loan_id: i64) -> Result<()> {
    conn.execute("UPDATE loans SET status = 'paid' WHERE id = ?1", [loan_id])?;
    crate::journey::loan_closed(conn, loan_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Db, DbKey, fixtures, repo};

    #[test]
    fn add_pay_edit_and_close() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([8; 32])).unwrap();
        let ids = fixtures::load_design_state(&mut db).unwrap();
        let today = fixtures::design_today();
        let l = LoanInput {
            kind: "cash".into(), lender: "Tala".into(), purpose: None, installment_text: "1,000".into(),
            frequency: "monthly".into(), due_day: 25, term: 3, left: 2, card_account_id: None,
        };
        let id = add_loan(db.conn(), &l, today).unwrap();
        assert_eq!(repo::loan_balance(db.conn(), id).unwrap(), Centavos::from_pesos(2_000));
        let ts = budget_core::time::manila_to_unix(today, 12, 0).unwrap();
        pay_installment(db.conn_mut(), id, ids.payroll_account, "", ts).unwrap();
        assert_eq!(repo::loan_balance(db.conn(), id).unwrap(), Centavos::from_pesos(1_000));
        update_loan(db.conn(), id, "Tala", "Phone repair", "1000", 26).unwrap();
        set_borrowed(db.conn(), id, "2,700").unwrap();
        assert!(set_borrowed(db.conn(), id, "5,000").is_err());
        let v = crate::views::loans(db.conn(), chrono::DateTime::from_timestamp(ts, 0).unwrap()).unwrap();
        let row = v.loans.iter().find(|r| r.id == id).unwrap();
        assert_eq!(row.paid, "2 of 3 paid");
        assert_eq!(row.name, "Phone repair · Tala");
        // ₱2,700 repaid as 3 × ₱1,000: about 5.5% a month.
        assert_eq!(row.rate_text.as_deref(), Some("about 5.5% a month"));
        pay_installment(db.conn_mut(), id, ids.payroll_account, "1000", ts).unwrap();
        let status: String = db.conn().query_row("SELECT status FROM loans WHERE id = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(status, "paid");
        assert!(pay_installment(db.conn_mut(), id, ids.payroll_account, "", ts).is_err());
        // Installments are dues, not everyday spending.
        let n = crate::views::numbers(db.conn(), chrono::DateTime::from_timestamp(ts, 0).unwrap(), &Default::default()).unwrap();
        assert!(n.spent_today < Centavos::from_pesos(2_000));
    }
}
