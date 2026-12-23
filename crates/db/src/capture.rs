//! Captured payment notifications and SMS (PLAN §9B.1, M5): parse with the core sender
//! rules, merge duplicates, auto-log confident matches into the Auto-logged inbox (with
//! undo), and keep the rest pending for one tap. Merchant → category is learned from the
//! user's choices (`merchant_aliases`).

use budget_core::Centavos;
use budget_core::capture::{AUTO_LOG_BP, Flow, Parsed, guess_category, merchant_key, parse, same_payment};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::error::{DbError, Result};
use crate::repo::{NewTransaction, category_id, insert_transaction};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    AutoLogged { capture: i64, transaction: i64 },
    Pending(i64),
    Duplicate(i64),
    /// Not a money movement from a known sender: nothing stored.
    Ignored,
}

fn account_for(conn: &Connection, p: &Parsed) -> Result<Option<i64>> {
    if let Some(d) = &p.card_digits {
        let last2 = &d[d.len().saturating_sub(2)..];
        let card: Option<i64> = conn
            .query_row(
                "SELECT c.account_id FROM credit_cards c JOIN accounts a ON a.id = c.account_id
                 WHERE a.active = 1 AND c.last_digits IS NOT NULL AND (?1 LIKE '%' || c.last_digits OR c.last_digits LIKE '%' || ?2)",
                params![d, last2],
                |r| r.get(0),
            )
            .optional()?;
        if card.is_some() {
            return Ok(card);
        }
    }
    let hint = p.sender.account_hint().to_lowercase();
    Ok(conn
        .query_row(
            "SELECT id FROM accounts WHERE active = 1 AND type <> 'credit' AND (lower(name) LIKE '%' || ?1 || '%' OR lower(COALESCE(institution, '')) = ?1) ORDER BY id LIMIT 1",
            [hint],
            |r| r.get(0),
        )
        .optional()?)
}

/// The category learned for this merchant, else a guess from its name.
pub(crate) fn suggest_category(conn: &Connection, merchant: Option<&str>) -> Result<Option<i64>> {
    let Some(m) = merchant else { return Ok(None) };
    let key = merchant_key(m);
    let learned: Option<i64> = conn
        .query_row("SELECT default_category_id FROM merchant_aliases WHERE raw_text = ?1", [&key], |r| r.get(0))
        .optional()?
        .flatten();
    if learned.is_some() {
        return Ok(learned);
    }
    match guess_category(m) {
        Some(k) => Ok(Some(category_id(conn, k)?)),
        None => Ok(None),
    }
}

fn parsed_json(p: &Parsed) -> String {
    serde_json::json!({
        "flow": match p.flow { Flow::Spent => "spent", Flow::Sent => "sent", Flow::Received => "received" },
        "amount": p.amount.get(),
        "counterparty": p.counterparty,
        "reference": p.reference,
        "card": p.card_digits,
    })
    .to_string()
}

/// Takes in one message. `source`: notification, sms or share; `sender`: package or SMS id.
pub fn ingest(conn: &mut Connection, source: &str, sender: &str, text: &str, received_at: i64) -> Result<Outcome> {
    let Some(p) = parse(sender, text) else { return Ok(Outcome::Ignored) };
    ingest_parsed(conn, source, sender, text, received_at, p)
}

/// Takes in a message whose reading is already known (rules, or the model fallback).
pub fn ingest_parsed(conn: &mut Connection, source: &str, sender: &str, text: &str, received_at: i64, p: Parsed) -> Result<Outcome> {
    let tx = conn.transaction()?;
    let json = parsed_json(&p);
    let store = |status: &str, tid: Option<i64>| -> Result<i64> {
        tx.execute(
            "INSERT INTO captures (source, sender, raw_text, received_at, parsed_json, confidence, transaction_id, status) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![source, sender, text, received_at, json, p.confidence_bp, tid, status],
        )?;
        Ok(tx.last_insert_rowid())
    };

    // The same payment seen before (notification + SMS, or logged by hand)?
    if let Some(r) = &p.reference {
        let seen: Option<Option<i64>> = tx
            .query_row(
                "SELECT transaction_id FROM captures WHERE json_extract(parsed_json, '$.reference') = ?1 AND status <> 'duplicate' LIMIT 1",
                [r],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(tid) = seen {
            let id = store("duplicate", tid)?;
            tx.commit()?;
            return Ok(Outcome::Duplicate(id));
        }
    }
    let mut st = tx.prepare(
        "SELECT id, amount, occurred_at, COALESCE(merchant, note) FROM transactions WHERE amount = ?1 AND occurred_at BETWEEN ?2 AND ?3",
    )?;
    let near = st
        .query_map(params![p.amount.get(), received_at - 600, received_at + 600], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, Option<String>>(3)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    drop(st);
    if let Some((tid, ..)) = near.iter().find(|(_, a, ts, m)| {
        same_payment(p.amount, received_at, None, p.counterparty.as_deref(), Centavos(*a), *ts, None, m.as_deref())
    }) {
        let id = store("duplicate", Some(*tid))?;
        tx.commit()?;
        return Ok(Outcome::Duplicate(id));
    }

    let account = account_for(&tx, &p)?;
    let category = suggest_category(&tx, p.counterparty.as_deref())?;
    match (p.flow, account, category) {
        (Flow::Spent, Some(a), Some(c)) if p.confidence_bp >= AUTO_LOG_BP => {
            let tid = insert_transaction(&tx, &NewTransaction {
                merchant: p.counterparty.as_deref(),
                source: "auto",
                ..NewTransaction::expense(received_at, p.amount, a, c)
            })?;
            let id = store("auto", Some(tid))?;
            tx.commit()?;
            Ok(Outcome::AutoLogged { capture: id, transaction: tid })
        }
        _ => {
            let id = store("pending", None)?;
            tx.commit()?;
            Ok(Outcome::Pending(id))
        }
    }
}

/// Undo an auto-logged entry: the transaction goes, the capture is kept as ignored.
pub fn undo_auto(conn: &mut Connection, capture: i64) -> Result<()> {
    let tx = conn.transaction()?;
    let tid: Option<i64> = tx
        .query_row("SELECT transaction_id FROM captures WHERE id = ?1 AND status = 'auto'", [capture], |r| r.get(0))
        .optional()?
        .ok_or(DbError::NotFound("auto-logged entry"))?;
    if let Some(t) = tid {
        tx.execute("UPDATE captures SET transaction_id = NULL WHERE transaction_id = ?1", [t])?;
        tx.execute("DELETE FROM transactions WHERE id = ?1", [t])?;
    }
    tx.execute("UPDATE captures SET status = 'ignored', transaction_id = NULL WHERE id = ?1", [capture])?;
    tx.commit()?;
    Ok(())
}

/// Confirms a pending capture as an expense in the chosen category and account, and
/// remembers the merchant's category for next time.
pub fn confirm_pending(conn: &mut Connection, capture: i64, category: i64, account: i64) -> Result<i64> {
    let tx = conn.transaction()?;
    let (json, at): (String, i64) = tx
        .query_row("SELECT parsed_json, received_at FROM captures WHERE id = ?1 AND status = 'pending'", [capture], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .ok_or(DbError::NotFound("pending entry"))?;
    let v: serde_json::Value = serde_json::from_str(&json).map_err(|e| DbError::Invalid(e.to_string()))?;
    let amount = Centavos(v["amount"].as_i64().ok_or_else(|| DbError::Invalid("amount".into()))?);
    let merchant = v["counterparty"].as_str().map(str::to_string);
    let tid = insert_transaction(&tx, &NewTransaction {
        merchant: merchant.as_deref(),
        source: "auto",
        ..NewTransaction::expense(at, amount, account, category)
    })?;
    tx.execute("UPDATE captures SET status = 'auto', transaction_id = ?1 WHERE id = ?2", params![tid, capture])?;
    if let Some(m) = &merchant {
        tx.execute(
            "INSERT INTO merchant_aliases (raw_text, merchant, default_category_id) VALUES (?1, ?2, ?3)
             ON CONFLICT (raw_text) DO UPDATE SET default_category_id = excluded.default_category_id",
            params![merchant_key(m), m, category],
        )?;
    }
    tx.commit()?;
    Ok(tid)
}

pub fn ignore_pending(conn: &Connection, capture: i64) -> Result<()> {
    conn.execute("UPDATE captures SET status = 'ignored' WHERE id = ?1 AND status = 'pending'", [capture])?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxRow {
    pub capture: i64,
    pub title: String,
    pub sub: String,
    pub amount: String,
    /// Pending: the guessed category and account to pre-select.
    pub category_id: Option<i64>,
    pub account_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxView {
    pub auto: Vec<InboxRow>,
    pub pending: Vec<InboxRow>,
}

/// The Auto-logged inbox: the last 7 days of auto-logged entries (undo) and everything pending.
pub fn inbox(conn: &Connection, now_secs: i64) -> Result<InboxView> {
    let row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(i64, String, String, i64, Option<i64>, i64, Option<String>)> {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
    };
    let mut st = conn.prepare(
        "SELECT c.id, c.sender, c.parsed_json, c.received_at, t.category_id, t.account_id, cat.name FROM captures c
         JOIN transactions t ON t.id = c.transaction_id LEFT JOIN categories cat ON cat.id = t.category_id
         WHERE c.status = 'auto' AND c.received_at >= ?1 ORDER BY c.received_at DESC",
    )?;
    let autos = st.query_map([now_secs - 7 * 86_400], row)?.collect::<std::result::Result<Vec<_>, _>>()?;
    let mut st = conn.prepare("SELECT id, sender, parsed_json, received_at, NULL, 0, NULL FROM captures WHERE status = 'pending' ORDER BY received_at DESC")?;
    let pend = st.query_map([], row)?.collect::<std::result::Result<Vec<_>, _>>()?;
    let to_row = |(id, sender, json, at, cat, acct, catname): (i64, String, String, i64, Option<i64>, i64, Option<String>), pending: bool| -> Result<InboxRow> {
        let v: serde_json::Value = serde_json::from_str(&json).unwrap_or_default();
        let who = v["counterparty"].as_str().unwrap_or("Payment").to_string();
        let flow = v["flow"].as_str().unwrap_or("spent");
        let when = chrono::DateTime::<chrono::Utc>::from_timestamp(at, 0)
            .map(|d| d.with_timezone(&budget_core::time::manila()).format("%a %-I:%M %p").to_string())
            .unwrap_or_default();
        let (category_id, account_id) = if pending {
            let p = budget_core::capture::Sender::detect(&sender);
            let acct = match p {
                Some(s) => conn
                    .query_row(
                        "SELECT id FROM accounts WHERE active = 1 AND type <> 'credit' AND lower(name) LIKE '%' || ?1 || '%' ORDER BY id LIMIT 1",
                        [s.account_hint().to_lowercase()],
                        |r| r.get(0),
                    )
                    .optional()?,
                None => None,
            };
            (suggest_category(conn, v["counterparty"].as_str())?, acct)
        } else {
            (cat, Some(acct))
        };
        Ok(InboxRow {
            capture: id,
            sub: match (pending, flow) {
                (false, _) => format!("{} · {when} · {}", sender_label(&sender), catname.map(|c| crate::views::short_category(&c)).unwrap_or_default()),
                (true, "sent") => format!("{} · {when} · sent to a person: what was it for?", sender_label(&sender)),
                (true, "received") => format!("{} · {when} · money in", sender_label(&sender)),
                _ => format!("{} · {when}", sender_label(&sender)),
            },
            title: who,
            amount: crate::views::peso(Centavos(v["amount"].as_i64().unwrap_or(0))),
            category_id,
            account_id,
        })
    };
    Ok(InboxView {
        auto: autos.into_iter().map(|r| to_row(r, false)).collect::<Result<Vec<_>>>()?,
        pending: pend.into_iter().map(|r| to_row(r, true)).collect::<Result<Vec<_>>>()?,
    })
}

fn sender_label(s: &str) -> &'static str {
    budget_core::capture::Sender::detect(s).map(|x| x.account_hint()).unwrap_or("Message")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Db, DbKey, fixtures};
    use budget_core::time::manila_to_unix;

    fn ts(h: u32, m: u32) -> i64 {
        manila_to_unix(fixtures::design_today(), h, m).unwrap()
    }

    #[test]
    fn auto_log_duplicate_pending_and_learning() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([14; 32])).unwrap();
        let ids = fixtures::load_design_state(&mut db).unwrap();
        // A GCash payment to Jollibee: confident, known account and category → auto-logged.
        let out = ingest(db.conn_mut(), "notification", "com.globe.gcash.android",
            "You have paid P189.00 to Jollibee - SM North on 12-18-2026 06:10 PM. Ref No. 9012345678901.", ts(18, 10)).unwrap();
        let Outcome::AutoLogged { capture, transaction } = out else { panic!("{out:?}") };
        let (acct, src): (i64, String) = db.conn().query_row("SELECT account_id, source FROM transactions WHERE id = ?1", [transaction], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((acct, src.as_str()), (ids.gcash, "auto"));
        // The same notification again, or its SMS twin with the same reference: duplicate.
        let again = ingest(db.conn_mut(), "sms", "GCash", "You have paid P189.00 to Jollibee - SM North on 12-18-2026 06:10 PM. Ref No. 9012345678901.", ts(18, 11)).unwrap();
        assert!(matches!(again, Outcome::Duplicate(_)));
        // The Maya fuel payment the fixture already has (₱300 Petron at 3:05 PM): duplicate by amount/time/merchant.
        let fuel = ingest(db.conn_mut(), "notification", "com.paymaya", "You paid ₱300.00 to Petron Station via Maya.", ts(15, 6)).unwrap();
        assert!(matches!(fuel, Outcome::Duplicate(_)));
        // Undo removes the auto-logged transaction.
        undo_auto(db.conn_mut(), capture).unwrap();
        let n: i64 = db.conn().query_row("SELECT count(*) FROM transactions WHERE id = ?1", [transaction], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        // Money sent to a person waits for a tap; confirming teaches the category.
        let p = ingest(db.conn_mut(), "notification", "GCash", "You have sent PHP 250.00 to ALING NENA 09171234567 on 12-18-2026 07:00 PM. Ref. No. 1112223334445.", ts(19, 0)).unwrap();
        let Outcome::Pending(pid) = p else { panic!("{p:?}") };
        let inbox_v = inbox(db.conn(), ts(19, 5)).unwrap();
        assert_eq!(inbox_v.pending.len(), 1);
        assert_eq!(inbox_v.pending[0].account_id, Some(ids.gcash));
        let groceries = category_id(db.conn(), "groceries").unwrap();
        confirm_pending(db.conn_mut(), pid, groceries, ids.gcash).unwrap();
        // Next time ALING NENA is known: auto-logged as groceries… but "sent" stays a tap
        // (it could be a transfer), so it's pending with groceries pre-selected.
        let p2 = ingest(db.conn_mut(), "notification", "GCash", "You have sent PHP 180.00 to ALING NENA 09171234567 on 12-19-2026 07:00 PM. Ref. No. 1112223334446.", ts(19, 0) + 86_400).unwrap();
        let Outcome::Pending(_) = p2 else { panic!("{p2:?}") };
        let v = inbox(db.conn(), ts(19, 5) + 86_400).unwrap();
        assert_eq!(v.pending[0].category_id, Some(groceries));
        // Promo texts aren't stored.
        assert_eq!(ingest(db.conn_mut(), "notification", "GCash", "Win big this 12.12!", ts(20, 0)).unwrap(), Outcome::Ignored);
    }

    #[test]
    fn card_sms_goes_to_the_card() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([15; 32])).unwrap();
        let ids = fixtures::load_design_state(&mut db).unwrap();
        let out = ingest(db.conn_mut(), "sms", "RCBC", "RCBC Bankard: Your card ending 0042 was used for PHP 1,250.00 at SM SUPERMARKET on 12/18/2026.", ts(19, 30)).unwrap();
        let Outcome::AutoLogged { transaction, .. } = out else { panic!("{out:?}") };
        let acct: i64 = db.conn().query_row("SELECT account_id FROM transactions WHERE id = ?1", [transaction], |r| r.get(0)).unwrap();
        assert_eq!(acct, ids.rcbc_visa);
    }
}
