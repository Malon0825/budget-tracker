//! Live voice, stored side (PLAN §9A.5): how much Deepgram was used this month (counted on
//! the phone from what was sent), the monthly limit, the words it should expect to hear, and
//! saving spends the user confirmed out loud. Costs are Deepgram's US list prices in
//! millionths of a dollar: an estimate, never the user's peso money.

use budget_core::time::manila;
use chrono::{DateTime, Utc};
use rusqlite::Connection;
use serde::Serialize;

use crate::error::{DbError, Result};
use crate::repo::{self, get_setting, set_setting};

/// Nova-3 streaming, multilingual: about $0.35 an hour.
const STT_MICRO_PER_SEC: i64 = 97;
/// Aura-2: $0.030 per 1,000 characters.
const TTS_MICRO_PER_CHAR: i64 = 30;
const DEFAULT_CAP_CENTS: i64 = 500;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    /// "12 min listened, 4,310 characters spoken"
    pub used_text: String,
    /// "about $0.20 of your $5.00 limit"
    pub cost_text: String,
    /// The limit as typed ("5", "2.50").
    pub cap_input: String,
    pub over_cap: bool,
}

fn month(now: DateTime<Utc>) -> String {
    now.with_timezone(&manila()).format("%Y-%m").to_string()
}

fn num(conn: &Connection, key: &str) -> Result<i64> {
    Ok(get_setting(conn, key)?.and_then(|v| v.parse().ok()).unwrap_or(0))
}

pub fn add_usage(conn: &Connection, now: DateTime<Utc>, stt_ms: i64, tts_chars: i64) -> Result<()> {
    let m = month(now);
    for (what, n) in [("stt_ms", stt_ms), ("tts_chars", tts_chars)] {
        if n > 0 {
            let k = format!("voice_{what}:{m}");
            let had = num(conn, &k)?;
            set_setting(conn, &k, &(had + n).to_string())?;
        }
    }
    Ok(())
}

fn dollars(cents: i64) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}

pub fn usage(conn: &Connection, now: DateTime<Utc>) -> Result<Usage> {
    let m = month(now);
    let ms = num(conn, &format!("voice_stt_ms:{m}"))?;
    let chars = num(conn, &format!("voice_tts_chars:{m}"))?;
    let cap = get_setting(conn, "voice_cap_cents")?.and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_CAP_CENTS);
    let micro = ms * STT_MICRO_PER_SEC / 1_000 + chars * TTS_MICRO_PER_CHAR;
    // Rounded up, so a little use never shows as free.
    let cents = (micro + 9_999) / 10_000;
    let mins = (ms + 59_999) / 60_000;
    Ok(Usage {
        used_text: if ms + chars == 0 { "Not used yet this month".into() } else { format!("{mins} min listened, {chars} characters spoken") },
        cost_text: format!("about {} of your {} limit this month", dollars(cents), dollars(cap)),
        cap_input: if cap % 100 == 0 { (cap / 100).to_string() } else { format!("{}.{:02}", cap / 100, cap % 100) },
        over_cap: micro >= cap * 10_000,
    })
}

pub fn set_cap(conn: &Connection, text: &str) -> Result<()> {
    let c = budget_core::money::parse_amount(text.trim().trim_start_matches('$'))
        .filter(|c| (0..=100_000).contains(&c.get()))
        .ok_or_else(|| DbError::Invalid("enter a limit in dollars, like 5".into()))?;
    set_setting(conn, "voice_cap_cents", &c.get().to_string())
}

/// Names and words the recogniser should expect (Nova-3 keyterms): the money words of this app,
/// then the places and accounts the user really has.
pub fn keyterms(conn: &Connection) -> Result<Vec<String>> {
    let mut out: Vec<String> =
        ["GCash", "Maya", "SPayLater", "Jollibee", "merienda", "nag-gas", "tapos", "sige", "oo", "hati", "sahod", "gastos", "Shopee", "Lazada", "palengke"]
            .iter()
            .map(|s| s.to_string())
            .collect();
    let mut st = conn.prepare(
        "SELECT name FROM accounts WHERE active = 1
         UNION ALL SELECT lender FROM loans WHERE status = 'active'
         UNION ALL SELECT merchant FROM (SELECT merchant, count(*) n FROM transactions WHERE merchant IS NOT NULL GROUP BY merchant ORDER BY n DESC LIMIT 25)",
    )?;
    for name in st.query_map([], |r| r.get::<_, String>(0))? {
        let name = name?;
        // Only plain names: no card digits, references or long text leave the phone.
        let ok = (3..=24).contains(&name.chars().count()) && !name.chars().any(|c| c.is_ascii_digit());
        if ok && !out.iter().any(|o| o.eq_ignore_ascii_case(&name)) {
            out.push(name);
        }
    }
    out.truncate(50);
    Ok(out)
}

/// One spend the user said yes to.
pub struct Item<'a> {
    pub amount_text: &'a str,
    pub category_id: i64,
    pub account_id: Option<i64>,
    pub share: budget_core::share::ShareMode,
    pub note: &'a str,
    pub liters_text: Option<&'a str>,
}

/// Saves confirmed spends with Quick add's defaults (usual account, today's outing tag).
/// All of them or none.
pub fn log_items(conn: &mut Connection, now: DateTime<Utc>, items: &[Item<'_>], source: &str) -> Result<usize> {
    let q = crate::views::quick_add(conn, now)?;
    let tag = q.tag.as_ref().map(|t| t.key.clone());
    for i in items {
        if i.account_id.or(q.default_account).is_none() {
            return Err(DbError::Invalid("pick an account in Quick add first".into()));
        }
        if budget_core::money::parse_amount(i.amount_text).is_none_or(|a| a.get() <= 0) {
            return Err(DbError::Invalid("one of the amounts isn't clear".into()));
        }
    }
    let mut done: Vec<i64> = Vec::new();
    for i in items {
        let r = repo::add_quick_expense(conn, &repo::QuickExpense {
            occurred_at: now.timestamp(),
            amount_text: i.amount_text,
            category_id: i.category_id,
            account_id: i.account_id.or(q.default_account).unwrap_or_default(),
            share: i.share,
            note: Some(i.note).filter(|n| !n.trim().is_empty()),
            tag_key: tag.as_deref(),
            place: None,
            fuel: i.liters_text.map(|l| repo::FuelDetails { liters_text: l, odometer_text: "", full_tank: false }),
            online: None,
        });
        match r {
            Ok(repo::Saved::Transaction(id)) => {
                conn.execute("UPDATE transactions SET source = ?1 WHERE id = ?2", rusqlite::params![source, id])?;
                done.push(id);
            }
            Ok(repo::Saved::CodOrder(_)) => {}
            Err(e) => {
                for id in done {
                    repo::delete_transaction(conn, id)?;
                }
                return Err(e);
            }
        }
    }
    Ok(done.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Db, DbKey};
    use budget_core::share::ShareMode;

    fn db() -> Db {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([9; 32])).unwrap();
        crate::fixtures::load_design_state(&mut db).unwrap();
        db
    }

    #[test]
    fn usage_adds_up_and_the_cap_holds() {
        let db = db();
        let c = db.conn();
        let now = DateTime::<Utc>::from_timestamp(1_797_500_000, 0).unwrap();
        assert!(!usage(c, now).unwrap().over_cap);
        add_usage(c, now, 600_000, 2_000).unwrap();
        add_usage(c, now, 60_000, 0).unwrap();
        let u = usage(c, now).unwrap();
        // 660 s × 97 + 2,000 × 30 = 124,020 millionths: 13 cents, rounded up.
        assert_eq!((u.used_text.as_str(), u.cost_text.as_str()), ("11 min listened, 2000 characters spoken", "about $0.13 of your $5.00 limit this month"));
        set_cap(c, "0.10").unwrap();
        assert!(usage(c, now).unwrap().over_cap);
        assert_eq!(usage(c, now).unwrap().cap_input, "0.10");
        assert!(set_cap(c, "lots").is_err());
        // A new month starts at zero.
        assert_eq!(usage(c, now + chrono::Duration::days(31)).unwrap().used_text, "Not used yet this month");
    }

    #[test]
    fn keyterms_are_names_only() {
        let db = db();
        let k = keyterms(db.conn()).unwrap();
        assert!(k.len() <= 50 && k.iter().any(|t| t == "GCash"));
        assert!(k.iter().all(|t| !t.chars().any(|c| c.is_ascii_digit())), "{k:?}");
    }

    #[test]
    fn confirmed_spends_are_saved_together_or_not_at_all() {
        let mut db = db();
        let now = DateTime::<Utc>::from_timestamp(1_797_500_000, 0).unwrap();
        let fuel = repo::category_id(db.conn(), "fuel").unwrap();
        let snacks = repo::category_id(db.conn(), "snacks").unwrap();
        let count = |db: &Db| db.conn().query_row("SELECT count(*) FROM transactions", [], |r| r.get::<_, i64>(0)).unwrap();
        let before = count(&db);
        let it = |a: &'static str, k| Item { amount_text: a, category_id: k, account_id: None, share: ShareMode::Mine, note: "", liters_text: None };
        assert!(log_items(db.conn_mut(), now, &[it("300", fuel), it("0", snacks)], "voice").is_err());
        assert!(log_items(db.conn_mut(), now, &[it("300", fuel), it("20", 999_999)], "voice").is_err());
        assert_eq!(count(&db), before);
        assert_eq!(log_items(db.conn_mut(), now, &[it("300", fuel), it("180", snacks)], "voice").unwrap(), 2);
        let n: i64 = db.conn().query_row("SELECT count(*) FROM transactions WHERE source = 'voice'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
    }
}
