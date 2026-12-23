//! Repository functions. Money math stays in `budget_core`; these only read and write.

use std::collections::BTreeMap;

use budget_core::cards::{StatementStatus, statement_status};
use budget_core::loans::remaining_balance;
use budget_core::share::{ShareMode, my_share};
use budget_core::time::daily_totals as group_daily;
use budget_core::Centavos;
use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{DbError, Result};

pub fn date_str(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

pub fn parse_date(s: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|e| DbError::Invalid(format!("date {s}: {e}")))
}

pub fn category_id(conn: &Connection, key: &str) -> Result<i64> {
    conn.query_row("SELECT id FROM categories WHERE key = ?1", [key], |r| r.get(0))
        .optional()?
        .ok_or(DbError::NotFound("category"))
}

/// The active account a typed word means ("gcash", "cash"). The word must start a word of the
/// name, so "cash" is Cash on hand and never GCash.
pub fn account_by_word(conn: &Connection, word: &str) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT id FROM accounts WHERE active = 1 AND (' ' || lower(name) LIKE '% ' || ?1 || '%' OR lower(COALESCE(institution, '')) = ?1 OR type = ?1) \
             ORDER BY (' ' || lower(name) LIKE '% ' || ?1 || '%') DESC, id LIMIT 1",
            [word],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn tag_id(conn: &Connection, key: &str) -> Result<i64> {
    conn.query_row("SELECT id FROM tags WHERE key = ?1", [key], |r| r.get(0))
        .optional()?
        .ok_or(DbError::NotFound("tag"))
}

#[derive(Debug, Clone)]
pub struct NewAccount<'a> {
    pub name: &'a str,
    pub kind: &'a str,
    pub institution: Option<&'a str>,
    pub insured: bool,
    pub purpose: &'a str,
    pub opening_balance: Centavos,
}

pub fn insert_account(conn: &Connection, a: &NewAccount<'_>) -> Result<i64> {
    conn.execute(
        "INSERT INTO accounts (name, type, institution, insured, purpose, opening_balance) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![a.name, a.kind, a.institution, a.insured, a.purpose, a.opening_balance.get()],
    )?;
    Ok(conn.last_insert_rowid())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxKind {
    Expense,
    Income,
    Transfer,
}

impl TxKind {
    fn tag(self) -> &'static str {
        match self {
            TxKind::Expense => "expense",
            TxKind::Income => "income",
            TxKind::Transfer => "transfer",
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewTransaction<'a> {
    pub occurred_at: i64,
    pub amount: Centavos,
    pub share: ShareMode,
    pub kind: TxKind,
    pub account_id: i64,
    pub to_account_id: Option<i64>,
    pub category_id: Option<i64>,
    pub loan_id: Option<i64>,
    pub income_event_id: Option<i64>,
    pub merchant: Option<&'a str>,
    pub note: Option<&'a str>,
    pub source: &'a str,
}

impl<'a> NewTransaction<'a> {
    pub fn expense(occurred_at: i64, amount: Centavos, account_id: i64, category_id: i64) -> Self {
        NewTransaction {
            occurred_at,
            amount,
            share: ShareMode::Mine,
            kind: TxKind::Expense,
            account_id,
            to_account_id: None,
            category_id: Some(category_id),
            loan_id: None,
            income_event_id: None,
            merchant: None,
            note: None,
            source: "manual",
        }
    }
}

/// Inserts a transaction. `my_share_amount` is computed here by the core, never by callers.
pub fn insert_transaction(conn: &Connection, t: &NewTransaction<'_>) -> Result<i64> {
    if t.amount.is_negative() {
        return Err(DbError::Invalid("amount must not be negative".into()));
    }
    let mine = my_share(t.amount, t.share);
    let share_bp = match t.share {
        ShareMode::Split { my_bp } => Some(i64::from(my_bp)),
        _ => None,
    };
    conn.execute(
        "INSERT INTO transactions (occurred_at, amount, my_share_amount, share_mode, share_bp, type, account_id,
            to_account_id, category_id, loan_id, income_event_id, merchant, note, source, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            t.occurred_at,
            t.amount.get(),
            mine.get(),
            t.share.db_tag(),
            share_bp,
            t.kind.tag(),
            t.account_id,
            t.to_account_id,
            t.category_id,
            t.loan_id,
            t.income_event_id,
            t.merchant,
            t.note,
            t.source,
            Utc::now().timestamp(),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Remaining loan balance, derived from its payments (PLAN §8 notes).
pub fn loan_balance(conn: &Connection, loan_id: i64) -> Result<Centavos> {
    let (total, prior): (i64, i64) = conn
        .query_row("SELECT total_payable, prior_paid FROM loans WHERE id = ?1", [loan_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .ok_or(DbError::NotFound("loan"))?;
    let mut stmt = conn.prepare("SELECT amount FROM transactions WHERE loan_id = ?1 AND type = 'expense'")?;
    let mut pays = stmt
        .query_map([loan_id], |r| r.get::<_, i64>(0))?
        .map(|r| r.map(Centavos))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    pays.push(Centavos(prior));
    Ok(remaining_balance(Centavos(total), &pays))
}

/// My everyday spending per Manila day for expenses in `[from, to)` (unix seconds).
/// Loan installments are dues, not daily spending, so they are left out.
pub fn daily_spending(conn: &Connection, from: i64, to: i64) -> Result<BTreeMap<NaiveDate, Centavos>> {
    let mut stmt = conn.prepare(
        "SELECT occurred_at, my_share_amount FROM transactions
         WHERE type = 'expense' AND loan_id IS NULL AND occurred_at >= ?1 AND occurred_at < ?2",
    )?;
    let rows = stmt
        .query_map([from, to], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let items = rows.into_iter().filter_map(|(ts, amt)| {
        DateTime::<Utc>::from_timestamp(ts, 0).map(|dt| (dt, Centavos(amt)))
    });
    Ok(group_daily(items))
}

/// A new card statement as printed (§4B.3): its balance and minimum (blank minimum = the
/// card's rule). Dated to the latest statement day on or before today; replaces an entry
/// for the same date. Older statements are re-classified.
pub fn add_statement(conn: &Connection, card: i64, balance_text: &str, minimum_text: &str, today: NaiveDate) -> Result<()> {
    let (sd, dd, pct, floor): (u32, u32, Option<i64>, Option<i64>) = conn
        .query_row("SELECT statement_day, due_day, min_due_pct_bp, min_due_floor FROM credit_cards WHERE account_id = ?1", [card], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?
        .ok_or(DbError::NotFound("card"))?;
    let bal = budget_core::money::parse_amount(balance_text).ok_or_else(|| DbError::Invalid("check the statement balance".into()))?;
    let min = if minimum_text.trim().is_empty() {
        budget_core::cards::minimum_due(bal, pct.unwrap_or(300), Centavos(floor.unwrap_or(50_000)))
    } else {
        budget_core::money::parse_amount(minimum_text).filter(|m| *m <= bal).ok_or_else(|| DbError::Invalid("the minimum can't be more than the balance".into()))?
    };
    let (stmt, due) = budget_core::cards::latest_statement(today, sd, dd);
    conn.execute(
        "INSERT INTO card_statements (account_id, statement_date, due_date, statement_balance, minimum_due, status) VALUES (?1, ?2, ?3, ?4, ?5, 'open')
         ON CONFLICT (account_id, statement_date) DO UPDATE SET statement_balance = excluded.statement_balance, minimum_due = excluded.minimum_due",
        params![card, date_str(stmt), date_str(due), bal.get(), min.get()],
    )?;
    refresh_statement_statuses(conn, today)?;
    Ok(())
}

/// Re-classifies every card statement as of `today` (PLAN §4B.3) and returns how many changed.
pub fn refresh_statement_statuses(conn: &Connection, today: NaiveDate) -> Result<usize> {
    let mut stmt = conn.prepare(
        "SELECT s.id, s.account_id, s.statement_date, s.due_date, s.statement_balance, s.minimum_due, s.status
         FROM card_statements s",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut changed = 0;
    for (id, account, stmt_date, due, bal, min, old) in rows {
        let from = budget_core::time::manila_to_unix(parse_date(&stmt_date)?, 0, 0).unwrap_or(0);
        let to = budget_core::time::manila_to_unix(parse_date(&due)?.succ_opt().unwrap_or(parse_date(&due)?), 0, 0)
            .unwrap_or(i64::MAX);
        let paid: i64 = conn.query_row(
            "SELECT COALESCE(SUM(amount), 0) FROM transactions
             WHERE type = 'transfer' AND to_account_id = ?1 AND occurred_at > ?2 AND occurred_at < ?3",
            params![account, from, to],
            |r| r.get(0),
        )?;
        let st: StatementStatus = statement_status(Centavos(bal), Centavos(min), parse_date(&due)?, Centavos(paid), today);
        if st.db_tag() != old {
            conn.execute("UPDATE card_statements SET status = ?1 WHERE id = ?2", params![st.db_tag(), id])?;
            changed += 1;
        }
    }
    Ok(changed)
}

pub fn get_setting(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?)
}

pub fn set_setting(conn: &Connection, key: &str, json_value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, json_value],
    )?;
    Ok(())
}

/// A Quick add entry. The amount arrives as typed text and is parsed by the core.
#[derive(Debug, Clone)]
pub struct QuickExpense<'a> {
    pub occurred_at: i64,
    pub amount_text: &'a str,
    pub category_id: i64,
    pub account_id: i64,
    pub share: ShareMode,
    pub note: Option<&'a str>,
    /// `pickup_run` or `weekend_outing`: links the expense to today's outing.
    pub tag_key: Option<&'a str>,
    /// Where the outing is ("SM", "Ayala"), kept on the outing.
    pub place: Option<&'a str>,
    pub fuel: Option<FuelDetails<'a>>,
    pub online: Option<OnlineDetails<'a>>,
}

/// Optional fuel fields (§4A.4). Blank fields are left out.
#[derive(Debug, Clone, Default)]
pub struct FuelDetails<'a> {
    pub liters_text: &'a str,
    pub odometer_text: &'a str,
    pub full_tank: bool,
}

/// Online order details (§4A.5). The typed amount is what was (or will be) paid.
#[derive(Debug, Clone)]
pub struct OnlineDetails<'a> {
    pub platform_id: i64,
    pub shipping_text: &'a str,
    pub discount_text: &'a str,
    /// Cash on delivery: counted when it arrives, not now.
    pub cod: bool,
    /// Bought on PayLater: the purchase counts now in its category and a BNPL product
    /// loan is created for the installments (§4A.5).
    pub bnpl: Option<BnplTerms<'a>>,
}

#[derive(Debug, Clone)]
pub struct BnplTerms<'a> {
    pub installment_text: &'a str,
    pub term: u32,
}

fn optional_amount(text: &str, what: &str) -> Result<Centavos> {
    if text.trim().is_empty() {
        return Ok(Centavos::ZERO);
    }
    budget_core::money::parse_amount(text).ok_or_else(|| DbError::Invalid(format!("check the {what}")))
}

/// What Quick add saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saved {
    Transaction(i64),
    /// A COD order waiting for delivery; nothing is spent yet.
    CodOrder(i64),
}

fn share_columns(mode: ShareMode) -> (&'static str, Option<i64>) {
    match mode {
        ShareMode::Split { my_bp } => ("split", Some(i64::from(my_bp))),
        m => (m.db_tag(), None),
    }
}

fn share_from_columns(tag: &str, bp: Option<i64>) -> ShareMode {
    match tag {
        "partner" => ShareMode::Partner,
        "split" => ShareMode::Split { my_bp: bp.unwrap_or(5_000).clamp(0, 10_000) as u16 },
        _ => ShareMode::Mine,
    }
}

pub fn add_quick_expense(conn: &mut Connection, e: &QuickExpense<'_>) -> Result<Saved> {
    let amount = budget_core::money::parse_amount(e.amount_text)
        .filter(|a| a.get() > 0)
        .ok_or_else(|| DbError::Invalid("enter an amount above ₱0".into()))?;
    let tx = conn.transaction()?;
    let mut order_id = None;
    if let Some(o) = &e.online {
        let shipping = optional_amount(o.shipping_text, "shipping fee")?;
        let discount = optional_amount(o.discount_text, "voucher amount")?;
        let items = budget_core::purchases::items_total(amount, shipping, discount)
            .ok_or_else(|| DbError::Invalid("shipping can't be more than the amount paid plus the voucher".into()))?;
        let (smode, sbp) = share_columns(e.share);
        tx.execute(
            "INSERT INTO online_orders (platform_id, ordered_at, items_total, shipping_fee, discount, amount_paid, payment_method, account_id, share_mode, share_bp)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![o.platform_id, e.occurred_at, items.get(), shipping.get(), discount.get(), amount.get(), if o.cod { "cod" } else { "upfront" }, e.account_id, smode, sbp],
        )?;
        let oid = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO order_items (order_id, description, category_id, amount) VALUES (?1, COALESCE(?2, 'Order'), ?3, ?4)",
            params![oid, e.note, e.category_id, items.get()],
        )?;
        if o.cod && o.bnpl.is_none() {
            tx.commit()?;
            return Ok(Saved::CodOrder(oid));
        }
        order_id = Some(oid);
    }
    let mut account_id = e.account_id;
    if let Some((o, b)) = e.online.as_ref().and_then(|o| o.bnpl.as_ref().map(|b| (o, b))) {
        let platform: String = tx.query_row("SELECT name FROM platforms WHERE id = ?1", [o.platform_id], |r| r.get(0))?;
        let provider = match platform.as_str() { "Shopee" => "SPayLater", "Lazada" => "LazPayLater", "TikTok Shop" => "TikTok PayLater", _ => "PayLater" };
        // The PayLater balance is a liability account, like a card (§4B.5): the purchase
        // doesn't touch cash, and the installments are paid on the loan.
        account_id = match tx.query_row("SELECT id FROM accounts WHERE type = 'credit' AND name = ?1 AND active = 1", [provider], |r| r.get(0)).optional()? {
            Some(a) => a,
            None => insert_account(&tx, &NewAccount { name: provider, kind: "credit", institution: Some(provider), insured: false, purpose: "spending", opening_balance: Centavos::ZERO })?,
        };
        let day = budget_core::time::local_date_unix(e.occurred_at).ok_or_else(|| DbError::Invalid("bad time".into()))?;
        let loan = crate::loanbook::add_loan(&tx, &crate::onboarding::LoanInput {
            kind: "bnpl".into(),
            lender: provider.into(),
            purpose: Some(e.note.map(str::to_string).unwrap_or_else(|| format!("{platform} order"))),
            installment_text: b.installment_text.into(),
            frequency: "monthly".into(),
            due_day: chrono::Datelike::day(&day).min(28),
            term: b.term,
            left: b.term,
            card_account_id: None,
        }, day)?;
        tx.execute("UPDATE online_orders SET payment_method = 'bnpl', loan_id = ?1, account_id = ?2 WHERE id = ?3", params![loan, account_id, order_id])?;
    }
    let id = insert_transaction(&tx, &NewTransaction {
        share: e.share,
        note: e.note,
        ..NewTransaction::expense(e.occurred_at, amount, account_id, e.category_id)
    })?;
    if let Some(oid) = order_id {
        tx.execute("UPDATE transactions SET online_order_id = ?1 WHERE id = ?2", params![oid, id])?;
    }
    if let Some(f) = &e.fuel {
        let ml = if f.liters_text.trim().is_empty() {
            None
        } else {
            Some(budget_core::purchases::parse_liters(f.liters_text).ok_or_else(|| DbError::Invalid("check the liters".into()))?)
        };
        let odo = if f.odometer_text.trim().is_empty() {
            None
        } else {
            Some(f.odometer_text.trim().replace(',', "").parse::<i64>().ok().filter(|k| *k >= 0).ok_or_else(|| DbError::Invalid("check the odometer".into()))?)
        };
        let ppl = ml.and_then(|m| budget_core::purchases::price_per_liter(amount, m));
        let vehicle: i64 = match tx.query_row("SELECT id FROM vehicles WHERE active = 1 ORDER BY id LIMIT 1", [], |r| r.get(0)).optional()? {
            Some(v) => v,
            None => {
                tx.execute("INSERT INTO vehicles (name) VALUES ('Motorcycle')", [])?;
                tx.last_insert_rowid()
            }
        };
        tx.execute(
            "INSERT INTO fuel_logs (transaction_id, vehicle_id, milliliters, price_per_liter, odometer_km, full_tank) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, vehicle, ml, ppl.map(|p| p.get()), odo, f.full_tank],
        )?;
    }
    if let Some(key) = e.tag_key {
        let tag = tag_id(&tx, key)?;
        let day = budget_core::time::local_date_unix(e.occurred_at).ok_or_else(|| DbError::Invalid("bad time".into()))?;
        let outing: i64 = match tx
            .query_row("SELECT id FROM outings WHERE tag_id = ?1 AND date = ?2 ORDER BY id DESC LIMIT 1", params![tag, date_str(day)], |r| r.get(0))
            .optional()?
        {
            Some(o) => o,
            None => {
                tx.execute("INSERT INTO outings (tag_id, date, status) VALUES (?1, ?2, 'spent')", params![tag, date_str(day)])?;
                tx.last_insert_rowid()
            }
        };
        tx.execute("UPDATE outings SET status = 'spent' WHERE id = ?1", [outing])?;
        if let Some(place) = e.place.map(str::trim).filter(|p| !p.is_empty()) {
            tx.execute("UPDATE outings SET place = ?1 WHERE id = ?2", params![place, outing])?;
        }
        tx.execute("INSERT INTO transaction_tags (transaction_id, tag_id, outing_id) VALUES (?1, ?2, ?3)", params![id, tag, outing])?;
    }
    tx.commit()?;
    Ok(Saved::Transaction(id))
}

/// A COD parcel arrived and was paid: the expense is counted now (§4A.5).
pub fn cod_delivered(conn: &mut Connection, order_id: i64, occurred_at: i64) -> Result<i64> {
    let tx = conn.transaction()?;
    let (paid, account, smode, sbp, cat, desc): (i64, Option<i64>, String, Option<i64>, i64, String) = tx
        .query_row(
            "SELECT o.amount_paid, o.account_id, o.share_mode, o.share_bp, i.category_id, i.description
             FROM online_orders o JOIN order_items i ON i.order_id = o.id
             WHERE o.id = ?1 AND o.payment_method = 'cod' AND o.status IN ('ordered','shipped') ORDER BY i.id LIMIT 1",
            [order_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .optional()?
        .ok_or(DbError::NotFound("pending COD order"))?;
    let account = match account {
        Some(a) => a,
        None => tx.query_row("SELECT id FROM accounts WHERE active = 1 AND type = 'cash' ORDER BY id LIMIT 1", [], |r| r.get(0)).optional()?.ok_or(DbError::NotFound("account"))?,
    };
    let id = insert_transaction(&tx, &NewTransaction {
        share: share_from_columns(&smode, sbp),
        note: Some(&desc),
        ..NewTransaction::expense(occurred_at, Centavos(paid), account, cat)
    })?;
    tx.execute("UPDATE transactions SET online_order_id = ?1 WHERE id = ?2", params![order_id, id])?;
    tx.execute("UPDATE online_orders SET status = 'delivered', delivered_at = ?1 WHERE id = ?2", params![occurred_at, order_id])?;
    tx.commit()?;
    Ok(id)
}

/// A refund on an order that was paid (§4A.5): the money goes back to the account it came
/// from, and the purchase's share in its category shrinks by the refund on the day it was
/// bought, so a returned item doesn't inflate reports. Blank amount = everything left.
pub fn refund_order(conn: &mut Connection, order_id: i64, amount_text: &str, occurred_at: i64) -> Result<()> {
    let tx = conn.transaction()?;
    let (tid, amount, account, smode, sbp, method, platform): (i64, i64, i64, String, Option<i64>, String, String) = tx
        .query_row(
            "SELECT t.id, t.amount, t.account_id, t.share_mode, t.share_bp, o.payment_method, p.name
             FROM online_orders o JOIN transactions t ON t.online_order_id = o.id AND t.type = 'expense' JOIN platforms p ON p.id = o.platform_id
             WHERE o.id = ?1 AND o.status NOT IN ('refunded','cancelled') ORDER BY t.id LIMIT 1",
            [order_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
        )
        .optional()?
        .ok_or(DbError::NotFound("paid order"))?;
    if method == "bnpl" {
        return Err(DbError::Invalid("for a PayLater order, cancel the installments with the provider and edit the loan".into()));
    }
    let refunded: i64 = tx.query_row(
        "SELECT COALESCE(SUM(amount), 0) FROM transactions WHERE online_order_id = ?1 AND type = 'income'",
        [order_id],
        |r| r.get(0),
    )?;
    let open = Centavos(amount - refunded);
    let refund = if amount_text.trim().is_empty() {
        open
    } else {
        budget_core::money::parse_amount(amount_text).filter(|a| a.get() > 0).ok_or_else(|| DbError::Invalid("check the refund amount".into()))?
    };
    if refund > open || refund.get() <= 0 {
        return Err(DbError::Invalid(format!("the refund can be at most {}", open.format_peso())));
    }
    let merchant = format!("Refund · {platform}");
    let rid = insert_transaction(&tx, &NewTransaction {
        kind: TxKind::Income,
        category_id: None,
        merchant: Some(&merchant),
        ..NewTransaction::expense(occurred_at, refund, account, 0)
    })?;
    tx.execute("UPDATE transactions SET online_order_id = ?1 WHERE id = ?2", params![order_id, rid])?;
    let kept = open - refund;
    let mine = my_share(kept, share_from_columns(&smode, sbp));
    tx.execute("UPDATE transactions SET my_share_amount = ?1 WHERE id = ?2", params![mine.get(), tid])?;
    if kept.get() == 0 {
        tx.execute("UPDATE online_orders SET status = 'refunded' WHERE id = ?1", [order_id])?;
    }
    tx.commit()?;
    Ok(())
}

/// A pending COD order was cancelled or returned before paying: nothing is spent.
pub fn cod_cancelled(conn: &Connection, order_id: i64) -> Result<()> {
    let n = conn.execute(
        "UPDATE online_orders SET status = 'cancelled' WHERE id = ?1 AND payment_method = 'cod' AND status IN ('ordered','shipped')",
        [order_id],
    )?;
    if n == 0 { Err(DbError::NotFound("pending COD order")) } else { Ok(()) }
}

/// Pending COD amounts: money that will leave on delivery (shown in safe-to-spend).
pub fn pending_cod(conn: &Connection) -> Result<Centavos> {
    let v: i64 = conn.query_row(
        "SELECT COALESCE(SUM(amount_paid), 0) FROM online_orders WHERE payment_method = 'cod' AND status IN ('ordered','shipped')",
        [],
        |r| r.get(0),
    )?;
    Ok(Centavos(v))
}

/// Side income received (§2.2): a commission, freelance payment or other, logged as a
/// received income event plus the income transaction. Returns the event id (for the plan).
pub fn add_side_income(conn: &mut Connection, occurred_at: i64, amount_text: &str, account_id: i64, kind: &str, note: Option<&str>) -> Result<i64> {
    let amount = budget_core::money::parse_amount(amount_text)
        .filter(|a| a.get() > 0)
        .ok_or_else(|| DbError::Invalid("enter an amount above ₱0".into()))?;
    let kind = match kind {
        k @ ("commission" | "freelance" | "other") => k,
        _ => return Err(DbError::Invalid("unknown income type".into())),
    };
    let day = budget_core::time::local_date_unix(occurred_at).ok_or_else(|| DbError::Invalid("bad time".into()))?;
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO income_events (type, source, actual_date, actual_amount, status, account_id) VALUES (?1, ?2, ?3, ?4, 'received', ?5)",
        params![kind, note, date_str(day), amount.get(), account_id],
    )?;
    let ev = tx.last_insert_rowid();
    let label = match kind { "commission" => "Commission", "freelance" => "Freelance", _ => "Other income" };
    insert_transaction(&tx, &NewTransaction {
        kind: TxKind::Income,
        category_id: None,
        income_event_id: Some(ev),
        merchant: Some(label),
        note,
        ..NewTransaction::expense(occurred_at, amount, account_id, 0)
    })?;
    tx.commit()?;
    Ok(ev)
}

/// A transfer between my accounts, e.g. a card payment from the payroll account (§4B.1).
/// Not spending: it never counts in budgets.
pub fn add_transfer(conn: &Connection, occurred_at: i64, amount_text: &str, from: i64, to: i64) -> Result<i64> {
    let amount = budget_core::money::parse_amount(amount_text)
        .filter(|a| a.get() > 0)
        .ok_or_else(|| DbError::Invalid("enter an amount above ₱0".into()))?;
    if from == to {
        return Err(DbError::Invalid("choose two different accounts".into()));
    }
    let to_credit: bool = conn
        .query_row("SELECT type = 'credit' FROM accounts WHERE id = ?1 AND active = 1", [to], |r| r.get(0))
        .optional()?
        .ok_or(DbError::NotFound("account"))?;
    insert_transaction(conn, &NewTransaction {
        kind: TxKind::Transfer,
        to_account_id: Some(to),
        category_id: None,
        note: Some(if to_credit { "Card payment" } else { "Transfer" }),
        ..NewTransaction::expense(occurred_at, amount, from, 0)
    })
}

/// "Nothing bought" (§4A.2) / "free day" (§4A.3): records today's outing as ₱0 so a
/// no-spend day is recorded, not just missing. Does nothing if money was already tagged to it.
pub fn mark_no_spend(conn: &Connection, tag_key: &str, day: NaiveDate) -> Result<()> {
    let tag = tag_id(conn, tag_key)?;
    let existing: Option<(i64, String)> = conn
        .query_row("SELECT id, status FROM outings WHERE tag_id = ?1 AND date = ?2 ORDER BY id DESC LIMIT 1", params![tag, date_str(day)], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    match existing {
        Some((_, st)) if st == "spent" => Ok(()),
        Some((id, _)) => {
            conn.execute("UPDATE outings SET status = 'no_spend' WHERE id = ?1", [id])?;
            Ok(())
        }
        None => {
            conn.execute("INSERT INTO outings (tag_id, date, status) VALUES (?1, ?2, 'no_spend')", params![tag, date_str(day)])?;
            Ok(())
        }
    }
}

/// Edits a plain expense the user corrected: amount, category, account, note. The share
/// mode stays; my share is recomputed by the core.
pub fn update_expense(conn: &Connection, id: i64, amount_text: &str, category_id: i64, account_id: i64, note: Option<&str>) -> Result<()> {
    let amount = budget_core::money::parse_amount(amount_text)
        .filter(|a| a.get() > 0)
        .ok_or_else(|| DbError::Invalid("enter an amount above ₱0".into()))?;
    let (smode, sbp): (String, Option<i64>) = conn
        .query_row(
            "SELECT share_mode, share_bp FROM transactions WHERE id = ?1 AND type = 'expense' AND loan_id IS NULL AND online_order_id IS NULL",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or(DbError::NotFound("editable expense"))?;
    let mine = my_share(amount, share_from_columns(&smode, sbp));
    let note = note.map(str::trim).filter(|n| !n.is_empty());
    conn.execute(
        "UPDATE transactions SET amount = ?1, my_share_amount = ?2, category_id = ?3, account_id = ?4, note = ?5 WHERE id = ?6",
        params![amount.get(), mine.get(), category_id, account_id, note, id],
    )?;
    Ok(())
}

/// What my partner owes me (§10 shared costs): her part of split or "hers" expenses I paid
/// since the last settle-up. Returns (owed, count of entries).
pub fn shared_owed(conn: &Connection) -> Result<(Centavos, i64)> {
    let since: i64 = get_setting(conn, "shared_settled_at")?.and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    let (sum, n): (i64, i64) = conn.query_row(
        "SELECT COALESCE(SUM(amount - my_share_amount), 0), count(*) FROM transactions
         WHERE type = 'expense' AND share_mode IN ('split','partner') AND amount > my_share_amount AND occurred_at > ?1",
        [since],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok((Centavos(sum), n))
}

/// Settled up: what's owed starts again from zero (entries made after `at` count).
pub fn settle_shared(conn: &Connection, at: i64) -> Result<()> {
    set_setting(conn, "shared_settled_at", &at.to_string())
}

/// Deletes one transaction the user chose to delete (its tags and fuel log go with it).
pub fn delete_transaction(conn: &Connection, id: i64) -> Result<()> {
    // A captured notification keeps its text but no longer points at the entry.
    conn.execute("UPDATE captures SET transaction_id = NULL, status = 'ignored' WHERE transaction_id = ?1", [id])?;
    let n = conn.execute("DELETE FROM transactions WHERE id = ?1", [id])?;
    if n == 0 {
        return Err(DbError::NotFound("transaction"));
    }
    Ok(())
}

/// Creates this month's and next month's expected pay events from the schedules (§2.1),
/// and marks past-due ones without a credit as delayed. Safe to run on every launch.
pub fn ensure_expected_income(conn: &Connection, today: NaiveDate, cal: &budget_core::calendar::BankCalendar) -> Result<()> {
    use budget_core::payday::{IncomeSchedule, IncomeStatus, WeekendRule, income_status};
    use chrono::Datelike;
    let mut st = conn.prepare(
        "SELECT id, type, window_start_day, window_end_day, weekend_rule, expected_amount, account_id FROM income_schedules WHERE active = 1",
    )?;
    let scheds = st
        .query_map([], |r| {
            let rule: String = r.get(4)?;
            Ok((
                IncomeSchedule {
                    id: r.get(0)?,
                    window_start_day: r.get::<_, i64>(2)? as u32,
                    window_end_day: r.get::<_, i64>(3)? as u32,
                    weekend_rule: match rule.as_str() { "later" => WeekendRule::Later, "none" => WeekendRule::None, _ => WeekendRule::Earlier },
                },
                r.get::<_, String>(1)?,
                r.get::<_, i64>(5)?,
                r.get::<_, Option<i64>>(6)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    // Paydays before setup are already in the balances entered there.
    let since = get_setting(conn, "pay_since")?.and_then(|d| parse_date(&d).ok());
    for (s, ty, amount, account) in scheds {
        for d in s.expected_dates(today.year(), today.month(), 2, cal) {
            if since.is_some_and(|f| d < f) {
                continue;
            }
            // A credit already logged near this date (pay can come a few days early) covers it.
            let near: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM income_events WHERE schedule_id = ?1 AND abs(julianday(expected_date) - julianday(?2)) <= 7)",
                params![s.id, date_str(d)],
                |r| r.get(0),
            )?;
            if !near {
                conn.execute(
                    "INSERT OR IGNORE INTO income_events (schedule_id, type, expected_date, expected_amount, status, account_id) VALUES (?1, ?2, ?3, ?4, 'expected', ?5)",
                    params![s.id, ty, date_str(d), amount, account],
                )?;
            }
        }
    }
    let mut st = conn.prepare("SELECT id, expected_date FROM income_events WHERE status IN ('expected','delayed') AND actual_date IS NULL AND expected_date IS NOT NULL")?;
    let open = st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for (id, d) in open {
        let status = income_status(parse_date(&d)?, None, today);
        let tag = if status == IncomeStatus::Delayed { "delayed" } else { "expected" };
        conn.execute("UPDATE income_events SET status = ?1 WHERE id = ?2", params![tag, id])?;
    }
    Ok(())
}

/// The user says a late pay is already in the balance they entered: it stops asking, and no
/// money is added.
pub fn skip_income(conn: &Connection, event_id: i64) -> Result<()> {
    let n = conn.execute("UPDATE income_events SET status = 'skipped' WHERE id = ?1 AND actual_date IS NULL", [event_id])?;
    if n == 0 { return Err(DbError::NotFound("expected pay")); }
    Ok(())
}

/// The user confirmed a pay credit: records the actual date and amount and adds the
/// income transaction to its account.
pub fn mark_income_received(conn: &mut Connection, event_id: i64, amount_text: &str, occurred_at: i64) -> Result<()> {
    let amount = budget_core::money::parse_amount(amount_text)
        .filter(|a| a.get() > 0)
        .ok_or_else(|| DbError::Invalid("enter the amount received".into()))?;
    let day = budget_core::time::local_date_unix(occurred_at).ok_or_else(|| DbError::Invalid("bad time".into()))?;
    let tx = conn.transaction()?;
    let (account, name): (Option<i64>, String) = tx
        .query_row(
            "SELECT e.account_id, COALESCE(s.name, e.type) FROM income_events e LEFT JOIN income_schedules s ON s.id = e.schedule_id WHERE e.id = ?1 AND e.actual_date IS NULL",
            [event_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or(DbError::NotFound("pay event"))?;
    let account = match account {
        Some(a) => a,
        None => tx.query_row("SELECT id FROM accounts WHERE active = 1 AND type = 'bank' ORDER BY id LIMIT 1", [], |r| r.get(0)).optional()?.ok_or(DbError::NotFound("account"))?,
    };
    tx.execute(
        "UPDATE income_events SET actual_date = ?1, actual_amount = ?2, status = 'received' WHERE id = ?3",
        params![date_str(day), amount.get(), event_id],
    )?;
    insert_transaction(&tx, &NewTransaction {
        kind: TxKind::Income,
        category_id: None,
        income_event_id: Some(event_id),
        merchant: Some(&name),
        ..NewTransaction::expense(occurred_at, amount, account, 0)
    })?;
    tx.commit()?;
    Ok(())
}
