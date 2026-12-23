//! Coach moments and the nudge log (PLAN §9B.2, §9B.4). Rust picks what's worth saying and
//! writes it as a template; `budget_ai::coach::say` lets the model reword it behind the
//! number guard. Every line shown is logged with what happened next, so ignored kinds get
//! rarer and at most two pushes go out a day.

use budget_ai::coach::{Line, Moment, Tone};
use budget_ai::guard::Facts;
use budget_core::Centavos;
use budget_core::calendar::BankCalendar;
use budget_core::status::Status;
use budget_core::time::manila;
use chrono::{DateTime, Datelike, Duration, Timelike, Utc};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;
use crate::views::{HomeView, day_bounds, numbers, peso, spent_between, usual_day};

fn line(moment: Moment, tone: Tone, template: String) -> Line {
    Line { moment, tone, facts: Facts::from_text(&template), template }
}

fn tone_for(s: Status) -> Tone {
    match s {
        Status::Watch => Tone::Concrete,
        Status::Over | Status::Act => Tone::Supportive,
        _ => Tone::Calm,
    }
}

/// Home's standing line about the pay period (the rule-based text the view already wrote).
pub fn pace(home: &HomeView) -> Line {
    line(Moment::Pace, tone_for(home.status.key), home.coach_line.clone())
}

/// Morning brief: today's budget and what this weekday usually costs.
pub fn morning_brief(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar) -> Result<Line> {
    let n = numbers(conn, now, cal)?;
    let day = n.today.format("%A").to_string();
    let usual = usual_day(conn, n.today)?.filter(|u| u.label.contains(&day)).map(|u| Centavos(u.mid[15]));
    let t = match usual {
        Some(u) if u > n.day_budget => format!(
            "{} for today. Your usual {day} runs {}, so pick one thing to skip.",
            peso(n.day_budget),
            peso(u)
        ),
        Some(u) => format!("{} for today. Your usual {day} is {}, so there's room.", peso(n.day_budget), peso(u)),
        None => format!("{} for today. I'm still learning what your {day}s usually cost.", peso(n.day_budget)),
    };
    let tone = if usual.is_some_and(|u| u > n.day_budget) { Tone::Concrete } else { Tone::Calm };
    Ok(line(Moment::MorningBrief, tone, t))
}

/// Evening recap: today against its allowance.
pub fn evening_recap(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar) -> Result<Line> {
    let n = numbers(conn, now, cal)?;
    let (s, t) = if n.spent_today.get() == 0 {
        (Moment::Celebration, format!("A no-spend day. All {} of today's budget stays for the rest of the pay.", peso(n.day_budget)))
    } else if n.spent_today <= n.day_budget {
        (Moment::EveningRecap, format!(
            "Today: {} of {}. The other {} stays for the rest of the pay.",
            peso(n.spent_today),
            peso(n.day_budget),
            peso(n.day_budget - n.spent_today)
        ))
    } else {
        (Moment::EveningRecap, format!(
            "Today: {} against {}, {} over. Tomorrow's budget absorbs it, and a light morning gets you back on track.",
            peso(n.spent_today),
            peso(n.day_budget),
            peso(n.spent_today - n.day_budget)
        ))
    };
    let tone = if n.spent_today > n.day_budget { Tone::Supportive } else { Tone::Calm };
    Ok(line(s, tone, t))
}

/// Weekly review: the "want" category that rose most over its usual week, with one change.
pub fn weekly_review(conn: &Connection, now: DateTime<Utc>) -> Result<Line> {
    let today = now.with_timezone(&manila()).date_naive();
    let (w_from, _) = day_bounds(today - Duration::days(6));
    let (_, to) = day_bounds(today);
    let (u_from, _) = day_bounds(today - Duration::days(34));
    let mut st = conn.prepare(
        "SELECT c.name,
                SUM(CASE WHEN t.occurred_at >= ?1 THEN t.my_share_amount ELSE 0 END),
                SUM(CASE WHEN t.occurred_at >= ?1 THEN 1 ELSE 0 END),
                SUM(CASE WHEN t.occurred_at < ?1 THEN t.my_share_amount ELSE 0 END),
                SUM(CASE WHEN t.occurred_at < ?1 THEN 1 ELSE 0 END)
         FROM transactions t JOIN categories c ON c.id = t.category_id
         WHERE t.type = 'expense' AND t.loan_id IS NULL AND c.kind = 'want'
           AND t.occurred_at >= ?2 AND t.occurred_at < ?3
         GROUP BY c.id",
    )?;
    let rows = st
        .query_map(params![w_from, u_from, to], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    // The 4 weeks before this one give the usual week.
    let pick = rows
        .into_iter()
        .map(|(name, amt, n, prev_amt, prev_n)| (name, amt, n, prev_amt / 4, (prev_n + 2) / 4))
        .filter(|(_, amt, n, usual, _)| *n >= 3 && *amt * 100 > *usual * 120)
        .max_by_key(|(_, amt, _, usual, _)| amt - usual);
    let t = match pick {
        Some((name, amt, n, usual, usual_n)) => {
            let target = usual_n.clamp(1, (n - 1).max(1));
            format!(
                "{name}: {n}× this week, {}, about {} more than your usual week. Try {target}× next week.",
                peso(Centavos(amt)),
                peso(Centavos(amt - usual))
            )
        }
        None => "A steady week: wants stayed close to your usual. Same rhythm next week.".into(),
    };
    Ok(line(Moment::WeeklyReview, Tone::Concrete, t))
}

/// Categories by spending in the last 7 days against a usual week (the 4 weeks before):
/// (name, this week, usual week, count this week), largest rise first.
fn week_changes(conn: &Connection, now: DateTime<Utc>, wants_only: bool) -> Result<Vec<(String, i64, i64, i64)>> {
    let today = now.with_timezone(&manila()).date_naive();
    let (w_from, _) = day_bounds(today - Duration::days(6));
    let (_, to) = day_bounds(today);
    let (u_from, _) = day_bounds(today - Duration::days(34));
    let mut st = conn.prepare(
        "SELECT c.name,
                SUM(CASE WHEN t.occurred_at >= ?1 THEN t.my_share_amount ELSE 0 END),
                SUM(CASE WHEN t.occurred_at >= ?1 THEN 1 ELSE 0 END),
                SUM(CASE WHEN t.occurred_at < ?1 THEN t.my_share_amount ELSE 0 END),
                SUM(CASE WHEN t.occurred_at < ?1 THEN 1 ELSE 0 END)
         FROM transactions t JOIN categories c ON c.id = t.category_id
         WHERE t.type = 'expense' AND t.loan_id IS NULL AND (?4 = 0 OR c.kind = 'want')
           AND t.occurred_at >= ?2 AND t.occurred_at < ?3
         GROUP BY c.id",
    )?;
    let mut rows = st
        .query_map(params![w_from, u_from, to, wants_only as i64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?
        .into_iter()
        .map(|(name, amt, n, prev, _)| (name, amt, prev / 4, n))
        .collect::<Vec<_>>();
    rows.sort_by_key(|(_, amt, usual, _)| -(amt - usual));
    Ok(rows)
}

/// "Why?" on an amber or red status (§9B.2): what is behind it, from the data.
pub fn why(conn: &Connection, now: DateTime<Utc>, home: &HomeView) -> Result<Line> {
    if home.status.key == Status::Act {
        let dues: Vec<String> = home.dues.iter().take(3).map(|d| format!("{} {}", d.name, d.amount)).collect();
        let t = if dues.is_empty() {
            format!("Safe to spend is {} because spendable balances are below what's set aside. Log any income that came in, or move money into a spending account.", home.safe_text)
        } else {
            format!(
                "Safe to spend is {} because the dues before payday are more than your spendable balance: {}. Pause wants until payday; pay the dues first.",
                home.safe_text,
                dues.join(", ")
            )
        };
        return Ok(line(Moment::Why, Tone::Supportive, t));
    }
    let rises: Vec<(String, i64, i64, i64)> = week_changes(conn, now, false)?.into_iter().filter(|(_, a, u, _)| a > u).take(2).collect();
    let t = match rises.as_slice() {
        [] => format!("Spending this pay is {} against {} usual by now, spread across categories rather than one big item. A lighter few days brings it back.", home.spent_text, home.expected_text),
        [(n, a, u, c)] => format!(
            "Mostly {n}: {}, {c}× in the last 7 days, against about {} in a usual week.",
            peso(Centavos(*a)),
            peso(Centavos(*u))
        ),
        [(n, a, u, c), (n2, a2, u2, _), ..] => format!(
            "Mostly {n}: {}, {c}× in the last 7 days, against about {} in a usual week. Then {n2}: {} against about {}.",
            peso(Centavos(*a)),
            peso(Centavos(*u)),
            peso(Centavos(*a2)),
            peso(Centavos(*u2))
        ),
    };
    Ok(line(Moment::Why, Tone::Concrete, t))
}

/// The line for Home's coach card at this hour: the brief in the morning, the recap in the
/// evening (the weekly review on Sunday evening), the pay-period line otherwise.
pub fn card(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar, home: &HomeView) -> Result<Line> {
    if !home.has_data {
        return Ok(pace(home));
    }
    let local = now.with_timezone(&manila());
    let h = local.hour();
    // An urgent pay-period status always wins over routine moments.
    if matches!(home.status.key, Status::Act | Status::Over) {
        return Ok(pace(home));
    }
    let l = match h {
        5..=10 => morning_brief(conn, now, cal)?,
        19..=23 if local.weekday() == chrono::Weekday::Sun => weekly_review(conn, now)?,
        19..=23 => evening_recap(conn, now, cal)?,
        _ => pace(home),
    };
    Ok(l)
}

// ---------- Nudge log ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Card,
    Push,
    Voice,
}

impl Channel {
    fn key(self) -> &'static str {
        match self {
            Channel::Card => "card",
            Channel::Push => "push",
            Channel::Voice => "voice",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Acted,
    Dismissed,
    Ignored,
}

impl Outcome {
    fn key(self) -> &'static str {
        match self {
            Outcome::Acted => "acted",
            Outcome::Dismissed => "dismissed",
            Outcome::Ignored => "ignored",
        }
    }
}

/// Logs a shown line once per kind, channel and Manila day; returns its id. Open nudges
/// older than a day are closed as ignored first.
pub fn record(conn: &Connection, now: DateTime<Utc>, kind: &str, text: &str, channel: Channel) -> Result<i64> {
    let ts = now.timestamp();
    conn.execute("UPDATE nudges SET outcome = 'ignored', outcome_at = ?1 WHERE outcome IS NULL AND shown_at < ?2", params![ts, ts - 86_400])?;
    let (from, to) = day_bounds(now.with_timezone(&manila()).date_naive());
    let existing: Option<i64> = conn
        .query_row(
            "SELECT id FROM nudges WHERE kind = ?1 AND channel = ?2 AND shown_at >= ?3 AND shown_at < ?4 ORDER BY id DESC LIMIT 1",
            params![kind, channel.key(), from, to],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        conn.execute("UPDATE nudges SET text = ?1 WHERE id = ?2 AND outcome IS NULL", params![text, id])?;
        return Ok(id);
    }
    conn.execute(
        "INSERT INTO nudges (kind, trigger_json, text, shown_at, channel) VALUES (?1, '{}', ?2, ?3, ?4)",
        params![kind, text, ts, channel.key()],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn set_outcome(conn: &Connection, now: DateTime<Utc>, id: i64, outcome: Outcome) -> Result<()> {
    conn.execute("UPDATE nudges SET outcome = ?1, outcome_at = ?2 WHERE id = ?3", params![outcome.key(), now.timestamp(), id])?;
    Ok(())
}

/// At most two pushes a Manila day (§9B.2).
pub fn push_allowed(conn: &Connection, now: DateTime<Utc>) -> Result<bool> {
    let (from, to) = day_bounds(now.with_timezone(&manila()).date_naive());
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM nudges WHERE channel = 'push' AND shown_at >= ?1 AND shown_at < ?2",
        params![from, to],
        |r| r.get(0),
    )?;
    Ok(n < 2)
}

/// How many days to wait before showing this kind again as a push: 1 normally; after the
/// last three of the kind went unanswered, 3; if any of the last three was acted on, 1.
pub fn spacing_days(conn: &Connection, kind: &str) -> Result<i64> {
    let mut st = conn.prepare("SELECT outcome FROM nudges WHERE kind = ?1 AND outcome IS NOT NULL ORDER BY shown_at DESC LIMIT 3")?;
    let last: Vec<String> = st.query_map([kind], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
    Ok(if last.len() == 3 && last.iter().all(|o| o != "acted") { 3 } else { 1 })
}

/// Whether a push of this kind may go out now: under the daily cap and past its spacing.
pub fn may_push(conn: &Connection, now: DateTime<Utc>, kind: &str) -> Result<bool> {
    if !push_allowed(conn, now)? {
        return Ok(false);
    }
    let last: Option<i64> = conn
        .query_row("SELECT MAX(shown_at) FROM nudges WHERE kind = ?1 AND channel = 'push'", [kind], |r| r.get(0))
        .optional()?
        .flatten();
    let gap = spacing_days(conn, kind)? * 86_400 - 3_600;
    Ok(last.is_none_or(|t| now.timestamp() - t >= gap))
}

/// Share of shown nudges of a kind that were acted on, in whole percent (None until 5 closed).
pub fn acted_percent(conn: &Connection, kind: &str) -> Result<Option<i64>> {
    let (acted, closed): (i64, i64) = conn.query_row(
        "SELECT COALESCE(SUM(outcome = 'acted'), 0), COUNT(*) FROM nudges WHERE kind = ?1 AND outcome IS NOT NULL",
        [kind],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok((closed >= 5).then(|| acted * 100 / closed))
}

/// Total spent today, for tests and the recap.
pub fn spent_today(conn: &Connection, now: DateTime<Utc>) -> Result<Centavos> {
    let (a, b) = day_bounds(now.with_timezone(&manila()).date_naive());
    spent_between(conn, a, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::load_design_state;
    use crate::views::home;
    use crate::{Db, DbKey};
    use budget_ai::guard::check;
    use budget_core::time::manila_to_unix;
    use chrono::NaiveDate;

    fn at(d: u32, h: u32) -> DateTime<Utc> {
        let secs = manila_to_unix(NaiveDate::from_ymd_opt(2026, 12, d).unwrap(), h, 0).unwrap();
        DateTime::<Utc>::from_timestamp(secs, 0).unwrap()
    }

    #[test]
    fn moments_by_hour_and_their_own_guard() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([5; 32])).unwrap();
        load_design_state(&mut db).unwrap();
        let c = db.conn();
        let cal = BankCalendar::default();
        for (h, want) in [(8, Moment::MorningBrief), (14, Moment::Pace), (21, Moment::EveningRecap)] {
            let v = home(c, at(18, h), &cal).unwrap();
            let l = card(c, at(18, h), &cal, &v).unwrap();
            assert_eq!(l.moment, want, "at {h}:00");
            // Every template passes its own guard; a changed amount does not.
            assert!(check(&l.template, &l.facts, "").is_ok());
            assert!(check("You have ₱123,457 left.", &l.facts, "").is_err());
        }
        // Friday 18 Dec at 9 PM: ₱735 spent today shows against today's budget.
        let r = evening_recap(c, at(18, 21), &cal).unwrap();
        assert!(r.template.starts_with("Today: ₱735"), "{}", r.template);
        // Why? names what rose most in the last 7 days.
        let w = why(c, at(18, 21), &home(c, at(18, 21), &cal).unwrap()).unwrap();
        assert_eq!(w.moment, Moment::Why);
        assert!(check(&w.template, &w.facts, "").is_ok());
        // Sunday evening is the weekly review.
        let v = home(c, at(20, 21), &cal).unwrap();
        assert_eq!(card(c, at(20, 21), &cal, &v).unwrap().moment, Moment::WeeklyReview);
    }

    #[test]
    fn nudge_log_caps_and_spacing() {
        let db = Db::open_in_memory(&DbKey::from_bytes([5; 32])).unwrap();
        let c = db.conn();
        // Same kind on the card twice a day is one row.
        let a = record(c, at(18, 8), "morning_brief", "₱780 for today.", Channel::Card).unwrap();
        let b = record(c, at(18, 9), "morning_brief", "₱760 for today.", Channel::Card).unwrap();
        assert_eq!(a, b);
        // Two pushes a day at most.
        assert!(push_allowed(c, at(18, 10)).unwrap());
        record(c, at(18, 10), "why", "x", Channel::Push).unwrap();
        record(c, at(18, 11), "evening_recap", "y", Channel::Push).unwrap();
        assert!(!push_allowed(c, at(18, 12)).unwrap());
        assert!(push_allowed(c, at(19, 8)).unwrap());
        // Three ignored in a row: that kind waits 3 days; acting on one brings it back to daily.
        for d in [1, 2, 3] {
            let id = record(c, at(d, 18), "after_spend", "z", Channel::Push).unwrap();
            set_outcome(c, at(d, 19), id, Outcome::Ignored).unwrap();
        }
        assert_eq!(spacing_days(c, "after_spend").unwrap(), 3);
        assert!(!may_push(c, at(5, 18), "after_spend").unwrap());
        assert!(may_push(c, at(6, 18), "after_spend").unwrap());
        let id = record(c, at(6, 18), "after_spend", "z", Channel::Push).unwrap();
        set_outcome(c, at(6, 19), id, Outcome::Acted).unwrap();
        assert_eq!(spacing_days(c, "after_spend").unwrap(), 1);
        // Open nudges older than a day close as ignored.
        record(c, at(9, 8), "pace", "p", Channel::Card).unwrap();
        let open: i64 = c.query_row("SELECT COUNT(*) FROM nudges WHERE outcome IS NULL AND shown_at < ?1", [at(8, 0).timestamp()], |r| r.get(0)).unwrap();
        assert_eq!(open, 0);
        assert_eq!(acted_percent(c, "after_spend").unwrap(), None);
    }
}
