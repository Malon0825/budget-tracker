//! Coach notifications (PLAN §9B.2): planned ahead with the reminders, because nothing can
//! read the encrypted database while the app is closed. Texts carry no amounts. At most two
//! notifications a day in all, kinds that get ignored go out less often, and none come
//! before the user's usual first hour or after 8:30 PM.

use budget_core::calendar::BankCalendar;
use budget_core::status::Status;
use budget_core::time::{local_date, local_date_unix, manila, manila_to_unix};
use chrono::{DateTime, Datelike, Duration, NaiveDate, Timelike, Utc, Weekday};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::coach::{Channel, Outcome, may_push, record, set_outcome};
use crate::error::{DbError, Result};
use crate::reminders::Reminder;
use crate::repo::{get_setting, set_setting};
use crate::views::{day_bounds, spent_between};

const PER_DAY: usize = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Planned {
    kind: String,
    at: i64,
    text: String,
}

fn planned(conn: &Connection) -> Result<Vec<Planned>> {
    match get_setting(conn, "push_plan")? {
        Some(v) => serde_json::from_str(&v).map_err(|e| DbError::Invalid(format!("push plan: {e}"))),
        None => Ok(Vec::new()),
    }
}

/// Planned notifications whose time has passed went out: they join the nudge log.
fn settle(conn: &Connection, now: DateTime<Utc>) -> Result<()> {
    let (mut due, later): (Vec<Planned>, Vec<Planned>) = planned(conn)?.into_iter().partition(|p| p.at <= now.timestamp());
    if due.is_empty() {
        return Ok(());
    }
    due.sort_by_key(|p| p.at);
    for p in due {
        if let Some(at) = DateTime::<Utc>::from_timestamp(p.at, 0) {
            record(conn, at, &p.kind, &p.text, Channel::Push)?;
        }
    }
    save(conn, &later)
}

fn save(conn: &Connection, v: &[Planned]) -> Result<()> {
    set_setting(conn, "push_plan", &serde_json::to_string(v).map_err(|e| DbError::Invalid(e.to_string()))?)
}

/// When mornings start: the early end of the hours the user logs things, 7 to 10 AM.
fn first_hour(conn: &Connection, now: DateTime<Utc>) -> Result<u32> {
    let mut st = conn.prepare("SELECT occurred_at FROM transactions WHERE source = 'manual' AND occurred_at >= ?1 AND occurred_at <= ?2")?;
    let mut hours = st
        .query_map(params![now.timestamp() - 30 * 86_400, now.timestamp()], |r| r.get::<_, i64>(0))?
        .filter_map(|t| t.ok().and_then(|t| DateTime::<Utc>::from_timestamp(t, 0)))
        .map(|t| t.with_timezone(&manila()).hour())
        .filter(|h| *h >= 5)
        .collect::<Vec<_>>();
    hours.sort_unstable();
    Ok(if hours.len() < 10 { 8 } else { hours[hours.len() / 10].clamp(7, 10) })
}

/// The coach notifications for the next three days, on top of the `reminders` already set.
pub fn plan(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar, reminders: &[Reminder]) -> Result<Vec<Reminder>> {
    settle(conn, now)?;
    let home = crate::views::home(conn, now, cal)?;
    let mut out: Vec<Reminder> = Vec::new();
    let mut kept: Vec<Planned> = Vec::new();
    if home.has_data {
        let today = local_date(now);
        let morning = first_hour(conn, now)?;
        let drifting = matches!(home.status.key, Status::Watch | Status::Over | Status::Act);
        for i in 0..3 {
            let d = today + Duration::days(i);
            let mut picks: Vec<(&str, u32, u32, &str, &str)> = Vec::new();
            if d.weekday() == Weekday::Sun {
                picks.push(("weekly_review", 19, 30, "Your week is ready", "What went well, and one change worth trying."));
            }
            // One early warning while it can still help; otherwise the day's plan.
            if drifting && i <= 1 {
                picks.push(("pace", morning, 0, "This pay period is running ahead", "There's still time. See one fix that helps."));
            } else {
                picks.push(("morning_brief", morning, 0, "Today's plan is ready", "See what today can hold."));
            }
            for (kind, h, m, title, body) in picks {
                let Some(at) = manila_to_unix(d, h, m) else { continue };
                if at <= now.timestamp() || kept.iter().any(|p| p.kind == kind) {
                    continue;
                }
                let that_day = reminders.iter().filter(|r| local_date_unix(r.at_millis / 1000) == Some(d)).count()
                    + kept.iter().filter(|p| local_date_unix(p.at) == Some(d)).count()
                    + sent_on(conn, d)?;
                let when = DateTime::<Utc>::from_timestamp(at, 0).unwrap_or(now);
                if that_day >= PER_DAY || !may_push(conn, when, kind)? {
                    continue;
                }
                kept.push(Planned { kind: kind.into(), at, text: format!("{title}. {body}") });
                out.push(Reminder { id: id_for(kind, d), at_millis: at * 1000, title: title.into(), body: body.into(), open: Some(format!("nudge:{kind}")), talk: false });
            }
        }
    }
    save(conn, &kept)?;
    Ok(out)
}

fn sent_on(conn: &Connection, d: NaiveDate) -> Result<usize> {
    let (a, b) = day_bounds(d);
    Ok(conn.query_row("SELECT count(*) FROM nudges WHERE channel = 'push' AND shown_at >= ?1 AND shown_at < ?2", params![a, b], |r| r.get::<_, i64>(0))? as usize)
}

fn id_for(kind: &str, d: NaiveDate) -> i64 {
    let k = match kind { "weekly_review" => 1, "pace" => 2, _ => 3 };
    // Kind 7 in the reminder ids (`reminders::id_for`).
    70_000_000_000 + (d.year() as i64 * 10_000 + d.month() as i64 * 100 + d.day() as i64) * 100 + k
}

/// The user opened the app from this notification.
pub fn opened(conn: &Connection, now: DateTime<Utc>, kind: &str) -> Result<()> {
    settle(conn, now)?;
    let id: Option<i64> = conn
        .query_row(
            "SELECT id FROM nudges WHERE kind = ?1 AND channel = 'push' AND shown_at >= ?2 ORDER BY shown_at DESC LIMIT 1",
            params![kind, now.timestamp() - 3 * 86_400],
            |r| r.get(0),
        )
        .optional()?;
    match id {
        Some(id) => set_outcome(conn, now, id, Outcome::Acted),
        None => Ok(()),
    }
}

/// "Every nudge is logged with what you did next": a morning or pace line counts as acted
/// on when that day ended under the average day of the two weeks before. The rest of the
/// open lines close as ignored after a day (`coach::record`).
pub fn learn(conn: &Connection, now: DateTime<Utc>) -> Result<()> {
    let today = day_bounds(local_date(now)).0;
    let mut st = conn.prepare(
        "SELECT id, shown_at FROM nudges WHERE outcome IS NULL AND kind IN ('morning_brief','pace') AND shown_at < ?1",
    )?;
    let open = st.query_map([today], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?.collect::<std::result::Result<Vec<_>, _>>()?;
    for (id, shown) in open {
        let Some(d) = local_date_unix(shown) else { continue };
        let (a, b) = day_bounds(d);
        let usual = spent_between(conn, day_bounds(d - Duration::days(14)).0, a)?.get() / 14;
        let helped = usual > 0 && spent_between(conn, a, b)?.get() < usual;
        set_outcome(conn, now, id, if helped { Outcome::Acted } else { Outcome::Ignored })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Db, DbKey, fixtures};

    fn at(d: u32, h: u32) -> DateTime<Utc> {
        DateTime::<Utc>::from_timestamp(manila_to_unix(NaiveDate::from_ymd_opt(2026, 12, d).unwrap(), h, 0).unwrap(), 0).unwrap()
    }

    #[test]
    fn capped_logged_and_learned() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([22; 32])).unwrap();
        fixtures::load_design_state(&mut db).unwrap();
        let c = db.conn();
        let cal = BankCalendar::default();
        // Friday 18 Dec, 3 PM: tomorrow's morning line; Sunday's review.
        let p = plan(c, at(18, 15), &cal, &[]).unwrap();
        assert!(p.iter().any(|r| r.open.as_deref() == Some("nudge:weekly_review")), "{p:?}");
        assert!(p.iter().all(|r| !r.body.contains('₱') && !r.title.contains('₱')));
        // Two reminders already on Sunday leave no room for the coach.
        let sunday = |id| Reminder { id, at_millis: at(20, 12).timestamp() * 1000, title: "x".into(), body: "y".into(), open: None, talk: false };
        let full = plan(c, at(18, 15), &cal, &[sunday(1), sunday(2)]).unwrap();
        assert!(full.iter().all(|r| local_date_unix(r.at_millis / 1000) != NaiveDate::from_ymd_opt(2026, 12, 20)));
        // Sunday evening's push went out and was tapped.
        plan(c, at(18, 15), &cal, &[]).unwrap();
        opened(c, at(20, 20), "weekly_review").unwrap();
        let o: String = c.query_row("SELECT outcome FROM nudges WHERE kind = 'weekly_review' AND channel = 'push'", [], |r| r.get(0)).unwrap();
        assert_eq!(o, "acted");
    }

    #[test]
    fn a_lighter_day_counts_as_acting_on_the_line() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([23; 32])).unwrap();
        fixtures::load_design_state(&mut db).unwrap();
        let c = db.conn();
        // The 19th has no spending in the fixture, so it ended under the usual day.
        let id = record(c, at(19, 8), "morning_brief", "Plan.", Channel::Card).unwrap();
        learn(c, at(19, 20)).unwrap();
        let open: Option<String> = c.query_row("SELECT outcome FROM nudges WHERE id = ?1", [id], |r| r.get(0)).unwrap();
        assert!(open.is_none(), "the day isn't over");
        learn(c, at(20, 8)).unwrap();
        let o: String = c.query_row("SELECT outcome FROM nudges WHERE id = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(o, "acted");
    }
}
