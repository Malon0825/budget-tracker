//! What happens around the goal ladder (PLAN §5.4, §9B.3): celebrations, a paid-off debt
//! rolling into the next goal, the goal each level opens, skip tokens, and the refill plan
//! after the emergency fund was used.

use budget_core::Centavos;
use budget_core::ladder::{Event, Month, refill_paydays};
use budget_core::time::manila_to_unix;
use chrono::{Duration, NaiveDate};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::error::{DbError, Result};
use crate::repo::{date_str, get_setting, set_setting};
use crate::views::peso;

fn read<T: serde::de::DeserializeOwned + Default>(conn: &Connection, key: &str) -> Result<T> {
    match get_setting(conn, key)? {
        Some(v) => serde_json::from_str(&v).map_err(|e| DbError::Invalid(format!("{key}: {e}"))),
        None => Ok(T::default()),
    }
}

fn write<T: Serialize>(conn: &Connection, key: &str, v: &T) -> Result<()> {
    set_setting(conn, key, &serde_json::to_string(v).map_err(|e| DbError::Invalid(e.to_string()))?)
}

// ---------- Celebrations ----------

/// Shown once, over whatever screen is open, until the user closes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Celebration {
    pub key: String,
    pub title: String,
    pub line: String,
}

fn celebrate(conn: &Connection, key: String, title: String, line: String) -> Result<()> {
    let seen: Vec<String> = read(conn, "celebrated")?;
    let mut queue: Vec<Celebration> = read(conn, "celebrations")?;
    if seen.contains(&key) || queue.iter().any(|c| c.key == key) {
        return Ok(());
    }
    queue.push(Celebration { key, title, line });
    write(conn, "celebrations", &queue)
}

pub fn next_celebration(conn: &Connection) -> Result<Option<Celebration>> {
    Ok(read::<Vec<Celebration>>(conn, "celebrations")?.into_iter().next())
}

pub fn celebration_seen(conn: &Connection, key: &str) -> Result<()> {
    let mut queue: Vec<Celebration> = read(conn, "celebrations")?;
    queue.retain(|c| c.key != key);
    write(conn, "celebrations", &queue)?;
    let mut seen: Vec<String> = read(conn, "celebrated")?;
    if !seen.iter().any(|k| k == key) {
        seen.push(key.to_string());
        write(conn, "celebrated", &seen)?;
    }
    Ok(())
}

// ---------- Levels ----------

fn level_title(conn: &Connection, ordinal: u8) -> Result<String> {
    Ok(conn.query_row("SELECT title FROM goal_levels WHERE ordinal = ?1", [ordinal], |r| r.get(0)).optional()?.unwrap_or_default())
}

/// A new level: the goals behind it are done, its own goal opens, and it's celebrated.
pub fn level_up(conn: &Connection, level: u8, when: NaiveDate) -> Result<()> {
    conn.execute(
        "UPDATE goals SET status = 'done', completed_at = ?2
         WHERE status = 'active' AND level_id IN (SELECT id FROM goal_levels WHERE ordinal < ?1)",
        params![level, date_str(when)],
    )?;
    open_goal(conn, level, when)?;
    let (done, next) = (level_title(conn, level.saturating_sub(1))?, level_title(conn, level)?);
    celebrate(conn, format!("level:{level}"), format!("Level {level} unlocked"), format!("{done} is done. Next up: {next}."))
}

/// The savings goal a level opens (§5.4): about 3 weeks of essentials, then 1, 3 and 6
/// months, all in the emergency account, so each one opens partly filled.
fn open_goal(conn: &Connection, level: u8, when: NaiveDate) -> Result<()> {
    let (kind, name, bp) = match level {
        2 => ("buffer", "Starter buffer", 7_000),
        5 => ("emergency", "One month of essentials", 10_000),
        6 => ("emergency", "Three months of essentials", 30_000),
        7 => ("emergency", "Six months of essentials", 60_000),
        _ => return Ok(()),
    };
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM goals g JOIN goal_levels l ON l.id = g.level_id WHERE l.ordinal = ?1)",
        [level],
        |r| r.get(0),
    )?;
    if exists {
        return Ok(());
    }
    let monthly: i64 = get_setting(conn, "essentials_monthly")?.and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    let target = budget_core::money::percent_bp(Centavos(monthly), bp);
    let account: Option<i64> = conn
        .query_row("SELECT id FROM accounts WHERE active = 1 AND purpose = 'emergency' ORDER BY insured DESC, id LIMIT 1", [], |r| r.get(0))
        .optional()?;
    conn.execute(
        "INSERT INTO goals (level_id, kind, name, target_amount, account_id, status, started_at)
         SELECT id, ?1, ?2, ?3, ?4, 'active', ?5 FROM goal_levels WHERE ordinal = ?6",
        params![kind, name, target.get().max(1), account, date_str(when), level],
    )?;
    Ok(())
}

/// Acts on the events of a scored month.
pub fn on_events(conn: &Connection, events: &[Event], when: NaiveDate) -> Result<()> {
    for e in events {
        if let Event::LevelUp(n) = e {
            level_up(conn, *n, when)?;
        }
    }
    Ok(())
}

/// Whether last month was a plain miss a skip token can still cover.
pub fn can_skip(conn: &Connection) -> Result<bool> {
    let l = crate::ladder_run::load(conn)?;
    Ok(l.skip_tokens > 0 && l.history.last() == Some(&Month::Missed))
}

/// Spends this quarter's token on last month's miss: the month no longer counts.
pub fn use_skip(conn: &Connection) -> Result<()> {
    if !can_skip(conn)? {
        return Err(DbError::Invalid("there's no missed month to skip".into()));
    }
    let mut l = crate::ladder_run::load(conn)?;
    l.history.pop();
    l.misses_in_a_row = l.misses_in_a_row.saturating_sub(1);
    l.skip_tokens -= 1;
    crate::ladder_run::save(conn, &l)
}

// ---------- A closed debt ----------

/// Installments of closed debts that now go to the goal each payday (§5.4 rollover).
pub fn rollover_per_payday(conn: &Connection) -> Result<Centavos> {
    Ok(Centavos(read::<i64>(conn, "rollover_per_payday")?))
}

/// The user would rather keep that money free.
pub fn stop_rollover(conn: &Connection) -> Result<()> {
    write(conn, "rollover_per_payday", &0i64)
}

/// A debt just closed: celebrate it and roll its payment into the goal. Counts once.
pub fn loan_closed(conn: &Connection, loan_id: i64) -> Result<()> {
    let closed: Vec<i64> = read(conn, "rolled_loans")?;
    if closed.contains(&loan_id) {
        return Ok(());
    }
    let (lender, purpose, installment, frequency): (String, Option<String>, i64, String) = conn.query_row(
        "SELECT lender, purpose, installment_amount, frequency FROM loans WHERE id = ?1",
        [loan_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let payrolls: i64 = conn.query_row("SELECT count(*) FROM income_schedules WHERE active = 1 AND type = 'payroll'", [], |r| r.get(0))?;
    let per_payday = if frequency == "monthly" { Centavos(installment / payrolls.max(1)) } else { Centavos(installment) };
    let total = budget_core::ladder::rollover(rollover_per_payday(conn)?, per_payday);
    write(conn, "rollover_per_payday", &total.get())?;
    write(conn, "rolled_loans", &[closed, vec![loan_id]].concat())?;
    let name = purpose.filter(|p| !p.is_empty()).unwrap_or(lender);
    celebrate(
        conn,
        format!("loan:{loan_id}"),
        format!("{name} is paid off"),
        format!("{} every payday is yours again. It now goes to your goal, so your spending money stays the same.", peso(per_payday)),
    )
}

// ---------- Refill after a real emergency ----------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Refill {
    /// Outflows up to this moment have been answered.
    #[serde(default)]
    answered_at: i64,
    /// The plan in progress.
    #[serde(default)]
    plan: Option<Plan>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Plan {
    account: i64,
    reason: String,
    /// The balance to get back to.
    back_to: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefillView {
    /// Money left the emergency account and the user hasn't said why yet.
    pub asking: bool,
    pub title: String,
    pub line: String,
    /// How much is back, in basis points (plan only).
    pub bp: i64,
}

/// Money that left the emergency account since the last answer (at most 60 days back).
fn outflow(conn: &Connection, today: NaiveDate, since: i64) -> Result<Option<(i64, Centavos)>> {
    let from = manila_to_unix(today - Duration::days(60), 0, 0).unwrap_or(0).max(since + 1);
    Ok(conn
        .query_row(
            "SELECT t.account_id, SUM(t.amount) FROM transactions t JOIN accounts a ON a.id = t.account_id
             WHERE a.purpose = 'emergency' AND a.active = 1 AND t.type IN ('expense','transfer') AND t.occurred_at >= ?1
             GROUP BY t.account_id ORDER BY 2 DESC LIMIT 1",
            [from],
            |r| Ok((r.get(0)?, Centavos(r.get(1)?))),
        )
        .optional()?)
}

/// The refill card on Goals: the question first, then the plan until the money is back.
pub fn refill(conn: &Connection, today: NaiveDate) -> Result<Option<RefillView>> {
    let r: Refill = read(conn, "refill")?;
    if let Some((_, used)) = outflow(conn, today, r.answered_at)? {
        return Ok(Some(RefillView {
            asking: true,
            title: "You used your emergency fund".into(),
            line: format!("{} came out. If it was a real emergency, that's what it's for. What happened?", peso(used)),
            bp: 0,
        }));
    }
    let Some(p) = r.plan else { return Ok(None) };
    let have = crate::settings::account_balance(conn, p.account)?.max(Centavos::ZERO);
    let gap = Centavos(p.back_to) - have;
    if gap.get() <= 0 {
        return Ok(None);
    }
    let per = crate::goals::goal_per_payday(conn, today)?;
    let how = match refill_paydays(gap, per) {
        Some(n) => format!("{} each payday brings it back in about {n} payday{}.", peso(per), if n == 1 { "" } else { "s" }),
        None => "Put something back each payday, even a little.".into(),
    };
    Ok(Some(RefillView {
        asking: false,
        title: "Refill plan".into(),
        line: format!("{}: {} to put back. {how} Using it wasn't a failure, and these months don't count as misses.", p.reason, peso(gap)),
        bp: if p.back_to > 0 { have.get().saturating_mul(10_000) / p.back_to } else { 0 },
    }))
}

/// The user's answer. With a reason a refill plan starts; without one (money moved on
/// purpose, not an emergency) the question just closes.
pub fn answer_refill(conn: &Connection, today: NaiveDate, now_secs: i64, reason: &str) -> Result<()> {
    let mut r: Refill = read(conn, "refill")?;
    let reason = reason.trim();
    if let Some((account, used)) = outflow(conn, today, r.answered_at)?.filter(|_| !reason.is_empty()) {
        let have = crate::settings::account_balance(conn, account)?.max(Centavos::ZERO);
        // A second emergency during a refill keeps the higher mark.
        let before = r.plan.as_ref().filter(|p| p.account == account).map_or(0, |p| p.back_to);
        r.plan = Some(Plan { account, reason: reason.into(), back_to: (have + used).get().max(before) });
    }
    r.answered_at = now_secs;
    write(conn, "refill", &r)
}

/// While a refill runs, a savings month under target isn't a miss.
pub fn refilling(conn: &Connection) -> Result<bool> {
    let r: Refill = read(conn, "refill")?;
    Ok(match r.plan {
        Some(p) => crate::settings::account_balance(conn, p.account)?.get() < p.back_to,
        None => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Db, DbKey, fixtures};

    fn db() -> Db {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([21; 32])).unwrap();
        fixtures::load_design_state(&mut db).unwrap();
        db
    }

    #[test]
    fn levels_open_their_goal_and_celebrate_once() {
        let db = db();
        let c = db.conn();
        let day = fixtures::design_today();
        level_up(c, 5, day).unwrap();
        level_up(c, 5, day).unwrap();
        let active: Vec<String> = c
            .prepare("SELECT name FROM goals WHERE status = 'active'").unwrap()
            .query_map([], |r| r.get(0)).unwrap().collect::<std::result::Result<_, _>>().unwrap();
        assert!(active.contains(&"One month of essentials".to_string()) && !active.contains(&"Starter buffer".to_string()), "{active:?}");
        let cel = next_celebration(c).unwrap().unwrap();
        assert_eq!(cel.title, "Level 5 unlocked");
        celebration_seen(c, &cel.key).unwrap();
        assert!(next_celebration(c).unwrap().is_none());
        level_up(c, 5, day).unwrap();
        assert!(next_celebration(c).unwrap().is_none());
    }

    #[test]
    fn a_closed_loan_rolls_into_the_goal() {
        let db = db();
        let c = db.conn();
        let today = fixtures::design_today();
        let before = crate::goals::goal_per_payday(c, today).unwrap();
        let (id, inst): (i64, i64) = c
            .query_row("SELECT id, installment_amount FROM loans WHERE frequency = 'monthly' AND status = 'active' LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        crate::loanbook::mark_paid(c, id).unwrap();
        crate::loanbook::mark_paid(c, id).unwrap();
        assert_eq!(rollover_per_payday(c).unwrap(), Centavos(inst / 2));
        assert_eq!(crate::goals::goal_per_payday(c, today).unwrap(), before + Centavos(inst / 2));
        assert!(next_celebration(c).unwrap().unwrap().title.ends_with("is paid off"));
        stop_rollover(c).unwrap();
        assert_eq!(crate::goals::goal_per_payday(c, today).unwrap(), before);
    }

    #[test]
    fn a_skip_token_covers_one_miss() {
        let db = db();
        let c = db.conn();
        assert!(use_skip(c).is_err());
        let mut l = crate::ladder_run::load(c).unwrap();
        l.record(Month::Missed, false);
        crate::ladder_run::save(c, &l).unwrap();
        use_skip(c).unwrap();
        let l = crate::ladder_run::load(c).unwrap();
        assert_eq!((l.history.len(), l.misses_in_a_row, l.skip_tokens), (0, 0, 0));
        assert!(use_skip(c).is_err());
    }

    #[test]
    fn using_the_fund_starts_a_refill_plan() {
        let db = db();
        let c = db.conn();
        let today = fixtures::design_today();
        assert!(refill(c, today).unwrap().is_none());
        let acct: i64 = c.query_row("SELECT id FROM accounts WHERE purpose = 'emergency'", [], |r| r.get(0)).unwrap();
        let cat: i64 = c.query_row("SELECT id FROM categories LIMIT 1", [], |r| r.get(0)).unwrap();
        let at = manila_to_unix(today, 9, 0).unwrap();
        crate::repo::insert_transaction(c, &crate::repo::NewTransaction::expense(at, Centavos::from_pesos(3_000), acct, cat)).unwrap();
        let q = refill(c, today).unwrap().unwrap();
        assert!(q.asking && q.line.contains("₱3,000"), "{}", q.line);
        answer_refill(c, today, at + 60, "Hospital").unwrap();
        let p = refill(c, today).unwrap().unwrap();
        assert!(!p.asking && p.line.starts_with("Hospital: ₱3,000 to put back."), "{}", p.line);
        assert!(refilling(c).unwrap());
        // Put back: the card goes away.
        c.execute("UPDATE accounts SET opening_balance = opening_balance + 300000 WHERE id = ?1", [acct]).unwrap();
        assert!(refill(c, today).unwrap().is_none());
        assert!(!refilling(c).unwrap());
    }

    #[test]
    fn moving_money_on_purpose_needs_no_plan() {
        let db = db();
        let c = db.conn();
        let today = fixtures::design_today();
        let acct: i64 = c.query_row("SELECT id FROM accounts WHERE purpose = 'emergency'", [], |r| r.get(0)).unwrap();
        let cat: i64 = c.query_row("SELECT id FROM categories LIMIT 1", [], |r| r.get(0)).unwrap();
        let at = manila_to_unix(today, 9, 0).unwrap();
        crate::repo::insert_transaction(c, &crate::repo::NewTransaction::expense(at, Centavos::from_pesos(100), acct, cat)).unwrap();
        answer_refill(c, today, at + 60, " ").unwrap();
        assert!(refill(c, today).unwrap().is_none());
    }
}
