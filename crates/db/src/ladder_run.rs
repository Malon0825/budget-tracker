//! Monthly scoring of the goal ladder (PLAN §5.4) with the rules in `budget_core::ladder`.
//! Each completed calendar month is scored once; the ladder state is kept in settings.

use budget_core::Centavos;
use budget_core::calendar::{add_months, clamp_day};
use budget_core::ladder::{Event, Ladder, Month};
use budget_core::time::manila_to_unix;
use chrono::{Datelike, Duration, NaiveDate};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{DbError, Result};
use crate::repo::{date_str, get_setting, parse_date, set_setting};

pub fn load(conn: &Connection) -> Result<Ladder> {
    match get_setting(conn, "ladder")? {
        Some(v) => serde_json::from_str(&v).map_err(|e| DbError::Invalid(format!("ladder state: {e}"))),
        None => Ok(Ladder::new(crate::goals::current_level(conn)?.clamp(0, 7) as u8)),
    }
}

pub fn save(conn: &Connection, l: &Ladder) -> Result<()> {
    set_setting(conn, "ladder", &serde_json::to_string(l).map_err(|e| DbError::Invalid(e.to_string()))?)
}

fn balance_before(conn: &Connection, account: i64, ts: i64) -> Result<Centavos> {
    let v: i64 = conn.query_row(
        "SELECT a.opening_balance
            + COALESCE((SELECT SUM(amount) FROM transactions t WHERE t.account_id = a.id AND t.type = 'income' AND t.occurred_at < ?2), 0)
            - COALESCE((SELECT SUM(amount) FROM transactions t WHERE t.account_id = a.id AND t.type IN ('expense','transfer') AND t.occurred_at < ?2), 0)
            + COALESCE((SELECT SUM(amount) FROM transactions t WHERE t.to_account_id = a.id AND t.type = 'transfer' AND t.occurred_at < ?2), 0)
         FROM accounts a WHERE a.id = ?1",
        params![account, ts],
        |r| r.get(0),
    )?;
    Ok(Centavos(v))
}

/// A due date in the month went unpaid: a late card statement, or a loan installment with
/// no payment from 10 days before to 5 days after its due day.
fn due_missed(conn: &Connection, start: NaiveDate, end: NaiveDate) -> Result<bool> {
    let late: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM card_statements WHERE status = 'late' AND due_date >= ?1 AND due_date <= ?2)",
        params![date_str(start), date_str(end)],
        |r| r.get(0),
    )?;
    if late {
        return Ok(true);
    }
    let mut st = conn.prepare("SELECT id, due_day, start_date FROM loans WHERE status = 'active' OR status = 'paid'")?;
    let loans = st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, u32>(1)?, r.get::<_, String>(2)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for (id, due_day, started) in loans {
        let due = clamp_day(start.year(), start.month(), due_day);
        if parse_date(&started)? >= due {
            continue;
        }
        let from = manila_to_unix(due - Duration::days(10), 0, 0).unwrap_or(0);
        let to = manila_to_unix(due + Duration::days(6), 0, 0).unwrap_or(i64::MAX);
        let paid: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM transactions WHERE loan_id = ?1 AND occurred_at >= ?2 AND occurred_at < ?3)",
            params![id, from, to],
            |r| r.get(0),
        )?;
        let closed_before: bool = conn.query_row(
            "SELECT status = 'paid' AND NOT EXISTS(SELECT 1 FROM transactions WHERE loan_id = ?1 AND occurred_at >= ?2) FROM loans WHERE id = ?1",
            params![id, from],
            |r| r.get(0),
        )?;
        if !paid && !closed_before {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Scores one calendar month for the given level.
pub fn score_month(conn: &Connection, level: u8, start: NaiveDate) -> Result<Month> {
    let end = clamp_day(start.year(), start.month(), 31);
    if due_missed(conn, start, end)? {
        return Ok(Month::DueMissed);
    }
    let end_ts = manila_to_unix(end + Duration::days(1), 0, 0).unwrap_or(i64::MAX);
    let met = match level {
        // Never late, and no new BNPL this month.
        1 => !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM loans WHERE type = 'bnpl' AND start_date >= ?1 AND start_date <= ?2)",
            params![date_str(start), date_str(end)],
            |r| r.get::<_, bool>(0),
        )?,
        // A target held: the goal's pocket is at the target at month end.
        2 | 5 | 6 | 7 => {
            let goal: Option<(i64, Option<i64>)> = conn
                .query_row(
                    "SELECT g.target_amount, g.account_id FROM goals g JOIN goal_levels l ON l.id = g.level_id WHERE g.status = 'active' AND l.ordinal = ?1 LIMIT 1",
                    [level],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            match goal {
                Some((target, Some(acct))) => balance_before(conn, acct, end_ts)? >= Centavos(target),
                _ => false,
            }
        }
        // Stop the bleed: no card's statement balance grew this month.
        3 => !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM card_statements s WHERE s.statement_date >= ?1 AND s.statement_date <= ?2 AND s.statement_balance >
               COALESCE((SELECT p.statement_balance FROM card_statements p WHERE p.account_id = s.account_id AND p.statement_date < s.statement_date ORDER BY p.statement_date DESC LIMIT 1), s.statement_balance))",
            params![date_str(start), date_str(end)],
            |r| r.get::<_, bool>(0),
        )?,
        // Debt attack: nothing left costing more than ~3% a month.
        4 => !conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM loans WHERE status = 'active' AND monthly_rate_bp > 300)
                 OR EXISTS(SELECT 1 FROM card_statements WHERE status = 'revolving' AND statement_date >= ?1)",
            [date_str(start - Duration::days(31))],
            |r| r.get::<_, bool>(0),
        )?,
        _ => false,
    };
    Ok(if met { Month::Met } else { Month::Missed })
}

/// Scores every completed month not yet scored, up to the month before `today`.
/// Returns the events (level-ups, smaller-step offers, pauses) for the coach.
pub fn run_monthly(conn: &Connection, today: NaiveDate) -> Result<Vec<Event>> {
    let mut ladder = load(conn)?;
    let floor = crate::goals::current_level(conn)?.clamp(0, 7) as u8;
    if ladder.level < floor {
        // Level 0 is finished (days logged, debts entered).
        ladder = Ladder { level: floor, ..ladder };
        save(conn, &ladder)?;
        crate::journey::level_up(conn, floor, today)?;
    }
    let this_month = clamp_day(today.year(), today.month(), 1);
    let mut month = match get_setting(conn, "ladder_last_month")? {
        Some(v) => {
            let d = parse_date(v.trim().trim_matches('"'))?;
            let (y, m) = add_months(d.year(), d.month(), 1);
            clamp_day(y, m, 1)
        }
        None => {
            // Start scoring from this month on: nothing before the ladder existed.
            set_setting(conn, "ladder_last_month", &format!("\"{}\"", date_str(this_month - Duration::days(1))))?;
            save(conn, &ladder)?;
            return Ok(Vec::new());
        }
    };
    let mut events = Vec::new();
    while month < this_month {
        if ladder.level == 0 {
            // Level 0 has its own rule (days logged + debts entered), handled in goals.
        } else {
            if matches!(month.month(), 1 | 4 | 7 | 10) {
                ladder.new_quarter();
            }
            let result = score_month(conn, ladder.level, month)?;
            // Refilling the fund after an emergency isn't a miss (§5.4).
            if !(result == Month::Missed && crate::journey::refilling(conn)?) {
                let evs = ladder.record(result, false);
                crate::journey::on_events(conn, &evs, month)?;
                events.extend(evs);
            }
        }
        set_setting(conn, "ladder_last_month", &format!("\"{}\"", date_str(month)))?;
        let (y, m) = add_months(month.year(), month.month(), 1);
        month = clamp_day(y, m, 1);
    }
    save(conn, &ladder)?;
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Db, DbKey, fixtures};

    #[test]
    fn months_are_scored_once_and_level2_holds() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([10; 32])).unwrap();
        fixtures::load_design_state(&mut db).unwrap();
        let c = db.conn();
        let dec = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        // First run only sets the starting point.
        assert!(run_monthly(c, dec).unwrap().is_empty());
        assert_eq!(load(c).unwrap().level, 2);
        // In January, December is scored. The fixture has no payment for the laptop (20 Dec)
        // or SPayLater (25 Dec) installments, so it's a missed due: unlocks pause, level stays.
        let jan = NaiveDate::from_ymd_opt(2027, 1, 3).unwrap();
        assert_eq!(run_monthly(c, jan).unwrap(), vec![Event::DuePaused]);
        let l = load(c).unwrap();
        assert_eq!(l.history, vec![Month::DueMissed]);
        assert!(l.paused);
        assert_eq!(l.level, 2);
        // Running again the same month changes nothing.
        run_monthly(c, jan).unwrap();
        assert_eq!(load(c).unwrap().history.len(), 1);
    }

    #[test]
    fn missed_installment_is_a_missed_due() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([11; 32])).unwrap();
        fixtures::load_design_state(&mut db).unwrap();
        // November: every installment was paid in the fixture.
        assert_ne!(score_month(db.conn(), 2, NaiveDate::from_ymd_opt(2026, 11, 1).unwrap()).unwrap(), Month::DueMissed);
        // January 2027 has no payments logged yet: due dates there count as missed.
        assert_eq!(score_month(db.conn(), 2, NaiveDate::from_ymd_opt(2027, 1, 1).unwrap()).unwrap(), Month::DueMissed);
    }

    #[test]
    fn level_up_to_2_opens_the_buffer() {
        let db = Db::open_in_memory(&DbKey::from_bytes([12; 32])).unwrap();
        let c = db.conn();
        set_setting(c, "essentials_monthly", "1200000").unwrap();
        crate::settings::add_account(c, "RCBC savings", "savings", "emergency", true, "0").unwrap();
        let mut l = Ladder::new(1);
        l.record(Month::Met, false);
        save(c, &l).unwrap();
        set_setting(c, "ladder_last_month", "\"2026-11-01\"").unwrap();
        let ev = run_monthly(c, NaiveDate::from_ymd_opt(2027, 1, 5).unwrap()).unwrap();
        assert_eq!(ev, vec![Event::LevelUp(2)]);
        let target: i64 = c.query_row("SELECT target_amount FROM goals", [], |r| r.get(0)).unwrap();
        assert_eq!(target, Centavos::from_pesos(8_400).get());
        assert_eq!(crate::goals::current_level(c).unwrap(), 2);
    }
}
