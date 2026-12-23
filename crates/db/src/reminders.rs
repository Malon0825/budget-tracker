//! Local reminders (PLAN §10 Phase 2, §11 #11): what the alarm plugin should fire over the
//! next two weeks. Texts carry no amounts or balances: the plugin keeps them outside the
//! encrypted database so they survive a reboot.

use budget_core::time::manila_to_unix;
use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use rusqlite::Connection;
use serde::Serialize;

use crate::error::Result;
use crate::repo::{date_str, get_setting};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reminder {
    /// Stable id, so rescheduling replaces instead of duplicating.
    pub id: i64,
    /// Unix milliseconds.
    pub at_millis: i64,
    pub title: String,
    pub body: String,
    /// What tapping it opens ("nudge:<kind>" for coach lines); the app itself when absent.
    pub open: Option<String>,
    /// Offers "Talk" as well (§9A.5): the pickup-run and outing reminders.
    pub talk: bool,
}

/// "HH:MM" from settings, else the default.
fn time_setting(conn: &Connection, key: &str, default: (u32, u32)) -> Result<(u32, u32)> {
    let v = get_setting(conn, key)?;
    let parsed = v.as_deref().map(|s| s.trim().trim_matches('"')).and_then(|s| {
        let (h, m) = s.split_once(':')?;
        let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
        (h < 24 && m < 60).then_some((h, m))
    });
    Ok(parsed.unwrap_or(default))
}

fn id_for(kind: i64, day: NaiveDate, n: i64) -> i64 {
    // kind (1 digit) · yyyymmdd · n (2 digits): unique and stable per reminder.
    kind * 10_000_000_000 + (day.year() as i64 * 10_000 + day.month() as i64 * 100 + day.day() as i64) * 100 + n % 100
}

/// Reminders from `now` for `days` days: weekday pickup-run log (default 6 PM), weekend
/// outing (8 PM), dues 3 days ahead (9 AM), and a late-pay nudge the day after a payday.
pub fn upcoming(conn: &Connection, now: DateTime<Utc>, days: i64) -> Result<Vec<Reminder>> {
    let today = budget_core::time::local_date(now);
    let weekday_t = time_setting(conn, "reminder_weekday", (18, 0))?;
    let weekend_t = time_setting(conn, "reminder_weekend", (20, 0))?;
    let mut out = Vec::new();
    let mut push = |id: i64, day: NaiveDate, (h, m): (u32, u32), title: &str, body: String| {
        if let Some(secs) = manila_to_unix(day, h, m) {
            if secs > now.timestamp() {
                out.push(Reminder { id, at_millis: secs * 1000, title: title.into(), body, open: None, talk: matches!(title, "Pickup run" | "Went out today?") });
            }
        }
    };
    for i in 0..days {
        let d = today + Duration::days(i);
        if d.weekday().number_from_monday() <= 5 {
            push(id_for(1, d, 0), d, weekday_t, "Pickup run", "Bought anything on the way? Log it, or tap Nothing bought.".into());
        } else {
            push(id_for(2, d, 0), d, weekend_t, "Went out today?", "Log the outing, or record a free day.".into());
        }
    }
    let dues = crate::views::upcoming_dues(conn, today, today + Duration::days(days + 3))?;
    for (n, due) in dues.iter().enumerate() {
        let remind = due.date - Duration::days(3);
        if remind >= today {
            push(id_for(3, due.date, n as i64), remind, (9, 0), "Due in 3 days", format!("{} is due on {}.", due.name, due.date.format("%b %-d")));
        }
    }
    let mut st = conn.prepare(
        "SELECT expected_date FROM income_events WHERE actual_date IS NULL AND status IN ('expected','delayed') AND expected_date >= ?1 AND expected_date <= ?2",
    )?;
    let pays = st
        .query_map([date_str(today - Duration::days(1)), date_str(today + Duration::days(days))], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for (n, p) in pays.iter().enumerate() {
        let d = crate::repo::parse_date(p)? + Duration::days(1);
        push(id_for(4, d, n as i64), d, (9, 0), "Did your pay arrive?", "Mark it received to see your payday plan.".into());
    }
    // Payroll day names the goal (§5.4 "payday reminders name the goal"), no amounts.
    let goal: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT g.name, a.name FROM goals g LEFT JOIN accounts a ON a.id = g.account_id WHERE g.status = 'active' ORDER BY g.id LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    if let Some((gname, acct)) = goal {
        let mut st = conn.prepare(
            "SELECT expected_date FROM income_events WHERE type = 'payroll' AND actual_date IS NULL AND expected_date >= ?1 AND expected_date <= ?2",
        )?;
        let days_list = st
            .query_map([date_str(today), date_str(today + Duration::days(days))], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for (n, d) in days_list.iter().enumerate() {
            let d = crate::repo::parse_date(d)?;
            let to = acct.as_deref().map(|a| format!(" ({a})")).unwrap_or_default();
            push(id_for(6, d, n as i64), d, (10, 0), "Payroll day", format!("Pay {gname} first{to}, then the rest is yours."));
        }
    }
    // Motorcycle service coming up or overdue: one reminder tomorrow morning.
    if let Some(m) = crate::moto::view(conn, today)? {
        for (n, s) in m.services.iter().enumerate() {
            if matches!(s.status.key, budget_core::status::Status::Watch | budget_core::status::Status::Over) {
                let d = today + Duration::days(1);
                push(id_for(5, d, n as i64), d, (9, 0), "Motorcycle", format!("{}: {}.", s.name, s.due_text.to_lowercase()));
            }
        }
    }
    out.sort_by_key(|r| r.at_millis);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Db, DbKey, fixtures};

    #[test]
    fn two_weeks_of_reminders() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([9; 32])).unwrap();
        fixtures::load_design_state(&mut db).unwrap();
        // Fri 18 Dec, 5:45 PM: today's 6 PM pickup reminder is still ahead.
        let now = DateTime::<Utc>::from_timestamp(manila_to_unix(fixtures::design_today(), 17, 45).unwrap(), 0).unwrap();
        let r = upcoming(db.conn(), now, 14).unwrap();
        assert_eq!(r[0].title, "Pickup run");
        assert_eq!(r[0].at_millis, manila_to_unix(fixtures::design_today(), 18, 0).unwrap() * 1000);
        assert!(r.iter().any(|x| x.title == "Went out today?"));
        assert!(r.iter().any(|x| x.title == "Due in 3 days" && x.body.contains("Home internet")));
        // The 2 Jan payroll names the goal (after ensuring the expected events exist).
        crate::repo::ensure_expected_income(db.conn(), fixtures::design_today(), &Default::default()).unwrap();
        let r = upcoming(db.conn(), now, 16).unwrap();
        assert!(r.iter().any(|x| x.title == "Payroll day" && x.body == "Pay Starter buffer first (RCBC savings), then the rest is yours."), "{r:?}");
        // No amounts in any text.
        assert!(r.iter().all(|x| !x.body.contains('₱') && !x.title.contains('₱')));
        // Ids are unique and the list is in time order.
        let mut ids: Vec<i64> = r.iter().map(|x| x.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), r.len());
        assert!(r.windows(2).all(|w| w[0].at_millis <= w[1].at_millis));
        // A custom weekday time from settings.
        crate::repo::set_setting(db.conn(), "reminder_weekday", "\"19:30\"").unwrap();
        let r = upcoming(db.conn(), now, 1).unwrap();
        assert_eq!(r[0].at_millis, manila_to_unix(fixtures::design_today(), 19, 30).unwrap() * 1000);
    }
}
