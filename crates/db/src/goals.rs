//! Goal ladder (PLAN §5.4). M2 delivers Level 0 ("Know your numbers": 30+ days logged and
//! every debt entered, then the baseline split) and the ladder display; the rules for
//! levels 1–7 (unlock, miss, fresh start, rollover) arrive in M3.

use std::collections::BTreeSet;

use budget_core::Centavos;
use budget_core::status::Status;
use budget_core::time::{local_date_unix, manila_to_unix};
use chrono::{Duration, NaiveDate};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::error::Result;
use crate::repo::{get_setting, set_setting};
use crate::views::{StatusView, peso};

/// Days that must be logged for Level 0 (§5.4).
pub const LEVEL0_DAYS: i64 = 30;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LevelRow {
    pub ordinal: i64,
    pub title: String,
    pub goal: String,
    pub detail: String,
    pub unlock: String,
    /// done, now, next or locked
    pub state: String,
    pub state_label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Level0 {
    pub days_logged: i64,
    pub days_text: String,
    pub debts_text: String,
    pub debts_confirmed: bool,
    pub complete: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitLine {
    pub label: String,
    pub pct_text: String,
    /// Share of take-home in basis points, for drawing.
    pub bp: i64,
    pub amount: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Savings {
    pub now_text: String,
    pub status: StatusView,
    pub target_text: String,
    /// Heights and the target line, basis points of the chart's height.
    pub target_height_bp: i64,
    pub months: Vec<SavingsMonth>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavingsMonth {
    pub label: String,
    pub text: String,
    pub height_bp: i64,
    pub on_target: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalTransfer {
    pub to_account: i64,
    pub amount_text: String,
    pub label: String,
}

/// More saved is better: at the target it's a win, from 80% of it on track, below that
/// watch, never red (§6A).
fn savings(conn: &Connection, today: NaiveDate) -> Result<Option<Savings>> {
    let rates = crate::reports::savings_rates(conn, today)?;
    let Some(now) = rates.iter().rev().find_map(|r| r.1) else { return Ok(None) };
    let target = savings_target_bp(conn, today)?;
    let next = budget_core::ladder::next_savings_target_bp(target, false, 2_000);
    let top = rates.iter().filter_map(|r| r.1).max().unwrap_or(0).max(target).max(1);
    // The tallest bar leaves room for its label.
    let h = |bp: i64| bp.max(0) * 7_800 / top;
    let status = if now >= target { Status::Win } else if now * 10 >= target * 8 { Status::Ok } else { Status::Watch };
    let whole = |bp: i64| if bp % 100 == 0 { format!("{}%", bp / 100) } else { format!("{}.{}%", bp / 100, bp % 100 / 10) };
    Ok(Some(Savings {
        now_text: pct_text(now),
        status: status.into(),
        target_text: if next > target { format!("target {} · next {}", whole(target), whole(next)) } else { format!("target {}", whole(target)) },
        target_height_bp: h(target),
        months: rates
            .into_iter()
            .map(|(label, r)| SavingsMonth { label, text: r.map(pct_text).unwrap_or_else(|| "–".into()), height_bp: r.map(h).unwrap_or(0), on_target: r.is_some_and(|r| r >= target) })
            .collect(),
    }))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Milestone {
    pub title: String,
    pub sub: String,
}

/// Levels finished, debts paid off and the first ₱1,000 put aside, newest first.
fn milestones(conn: &Connection) -> Result<Vec<Milestone>> {
    let mut found: Vec<(NaiveDate, String, String)> = Vec::new();
    let mut st = conn.prepare(
        "SELECT g.completed_at, l.ordinal, l.title FROM goals g JOIN goal_levels l ON l.id = g.level_id WHERE g.status = 'done' AND g.completed_at IS NOT NULL",
    )?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        found.push((crate::repo::parse_date(&r.get::<_, String>(0)?)?, format!("Level {} done", r.get::<_, i64>(1)?), r.get(2)?));
    }
    let mut st = conn.prepare(
        "SELECT MAX(t.occurred_at), COALESCE(NULLIF(l.purpose, ''), l.lender), SUM(t.amount) FROM loans l JOIN transactions t ON t.loan_id = l.id AND t.type = 'expense' WHERE l.status = 'paid' GROUP BY l.id",
    )?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        if let Some(d) = local_date_unix(r.get(0)?) {
            found.push((d, format!("{} is paid off", r.get::<_, String>(1)?), "One payment less every month".into()));
        }
    }
    let mut st = conn.prepare(
        "SELECT t.occurred_at, t.amount FROM transactions t JOIN accounts a ON a.id = t.to_account_id
         WHERE t.type = 'transfer' AND a.type <> 'credit' AND a.purpose IN ('emergency','goal') ORDER BY t.occurred_at, t.id",
    )?;
    let mut sum: i64 = conn.query_row("SELECT COALESCE(SUM(opening_balance), 0) FROM accounts WHERE purpose IN ('emergency','goal')", [], |r| r.get(0))?;
    let first = Centavos::from_pesos(1_000).get();
    if sum < first {
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            sum += r.get::<_, i64>(1)?;
            if sum >= first {
                if let Some(d) = local_date_unix(r.get(0)?) {
                    found.push((d, "First ₱1,000 in the buffer".into(), "Put aside from your pay".into()));
                }
                break;
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(found.into_iter().map(|(d, title, sub)| Milestone { title, sub: format!("{} · {sub}", d.format("%b %-d, %Y")) }).collect())
}

fn savings_target_bp(conn: &Connection, today: NaiveDate) -> Result<i64> {
    let saved_bp = baseline_shares(conn, today)?.map(|b| b.saved).unwrap_or(0);
    Ok(budget_core::ladder::next_savings_target_bp(saved_bp, true, 2_000))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalsView {
    pub level: i64,
    pub level_label: String,
    pub kicker: String,
    pub title: String,
    /// Ring fill, basis points.
    pub ring_bp: i64,
    pub pct_text: String,
    pub ring_caption: String,
    pub amount_text: Option<String>,
    pub amount_of: Option<String>,
    pub sub: String,
    pub chips: Vec<String>,
    pub level0: Option<Level0>,
    /// Savings rate by month against this level's target; `None` until a month has pay.
    pub savings: Option<Savings>,
    /// This payday's goal money, to log as a transfer once the user has moved it.
    pub transfer: Option<GoalTransfer>,
    /// What was reached, newest first.
    pub milestones: Vec<Milestone>,
    pub baseline_title: String,
    pub baseline: Vec<SplitLine>,
    pub baseline_note: String,
    pub levels: Vec<LevelRow>,
    /// "N of M months on target" on this level, never "streak broken" (§5.4).
    pub on_track_text: String,
    /// After two misses in a row: a smaller step and a fresh start (§5.4).
    pub offer_text: Option<String>,
    /// Last month was a miss and this quarter's skip token is still there.
    pub can_skip: bool,
    /// Emergency fund used: the question, then the refill plan.
    pub refill: Option<crate::journey::RefillView>,
    /// Paid-off debts' installments that now go to the goal.
    pub rollover_text: Option<String>,
    pub skip_tokens: u8,
    /// A missed due date paused unlocks until one clean month.
    pub paused: bool,
}

/// Distinct Manila days with an expense logged or a ₱0 outing recorded.
pub fn days_logged(conn: &Connection) -> Result<i64> {
    let mut days = BTreeSet::new();
    let mut st = conn.prepare("SELECT occurred_at FROM transactions WHERE type = 'expense'")?;
    for ts in st.query_map([], |r| r.get::<_, i64>(0))? {
        if let Some(d) = local_date_unix(ts?) {
            days.insert(d);
        }
    }
    let mut st = conn.prepare("SELECT date FROM outings WHERE status = 'no_spend'")?;
    for d in st.query_map([], |r| r.get::<_, String>(0))? {
        days.insert(crate::repo::parse_date(&d?)?);
    }
    Ok(days.len() as i64)
}

pub fn debts_confirmed(conn: &Connection) -> Result<bool> {
    Ok(get_setting(conn, "debts_confirmed")?.is_some())
}

/// The user confirmed every debt is entered (Level 0's second condition).
pub fn confirm_debts(conn: &Connection) -> Result<()> {
    set_setting(conn, "debts_confirmed", "true")
}

/// Current level: the active goal's level, else 1 once Level 0 is complete, else 0.
pub fn current_level(conn: &Connection) -> Result<i64> {
    let active: Option<i64> = conn
        .query_row(
            "SELECT MAX(l.ordinal) FROM goals g JOIN goal_levels l ON l.id = g.level_id WHERE g.status = 'active'",
            [],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let l0 = if days_logged(conn)? >= LEVEL0_DAYS && debts_confirmed(conn)? { 1 } else { 0 };
    Ok(active.unwrap_or(0).max(l0))
}

/// The level shown everywhere: the goal/Level 0 level, or higher if the ladder moved on.
pub fn level(conn: &Connection) -> Result<i64> {
    let base = current_level(conn)?;
    let ladder = if get_setting(conn, "ladder")?.is_some() { i64::from(crate::ladder_run::load(conn)?.level) } else { 0 };
    Ok(base.max(ladder))
}

fn short_goal(ordinal: i64) -> &'static str {
    match ordinal {
        0 => "Track 30+ days · list every debt",
        1 => "Every minimum on time · no new BNPL",
        2 => "3 weeks of essentials, set aside",
        3 => "No card balance grows",
        4 => "One debt at a time · buffer to 6 weeks",
        5 => "Emergency fund = 1 month",
        6 => "Emergency fund = 3 months",
        _ => "6 months · save 20%+",
    }
}

fn unlock_text(ordinal: i64) -> &'static str {
    match ordinal {
        0 => "30+ days logged and all debts entered.",
        1 => "2 months in a row with zero late payments.",
        2 => "The balance is reached and kept for 1 month.",
        3 => "2 of 3 months on target.",
        4 => "All debts costing more than ~3% a month are cleared.",
        5 => "Reached and kept for 1 month.",
        6 => "Reached, and loan burden is green.",
        _ => "This is the top. Keep it up.",
    }
}

fn bp_of(part: Centavos, whole: Centavos) -> i64 {
    if whole.get() <= 0 { 0 } else { (part.get() as i128 * 10_000 / whole.get() as i128) as i64 }
}

fn pct_text(bp: i64) -> String {
    format!("{}%", (bp + 50) / 100)
}

/// The real split of the last 30 days as shares of take-home (§5.4 Level 0): needs,
/// wants, loan and card payments, and money moved to savings.
pub fn baseline_split(conn: &Connection, today: NaiveDate) -> Result<(Vec<SplitLine>, Centavos)> {
    let from = manila_to_unix(today - Duration::days(29), 0, 0).unwrap_or(0);
    let to = manila_to_unix(today + Duration::days(1), 0, 0).unwrap_or(i64::MAX);
    let sum = |sql: &str| -> Result<Centavos> { Ok(Centavos(conn.query_row(sql, params![from, to], |r| r.get::<_, i64>(0))?)) };
    let income = sum("SELECT COALESCE(SUM(amount), 0) FROM transactions WHERE type = 'income' AND online_order_id IS NULL AND occurred_at >= ?1 AND occurred_at < ?2")?;
    // Logged pay is the take-home once 30 days are covered and a payroll is among them. Before
    // that the expected pay is the floor, or one small side income would make loans "717%".
    let measured: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM transactions WHERE occurred_at < ?1)
            AND EXISTS (SELECT 1 FROM transactions t JOIN income_events e ON e.id = t.income_event_id WHERE e.type = 'payroll' AND t.type = 'income' AND t.occurred_at >= ?1 AND t.occurred_at < ?2)",
        params![from, to],
        |r| r.get(0),
    )?;
    let expected = Centavos(conn.query_row("SELECT COALESCE(SUM(expected_amount), 0) FROM income_schedules WHERE active = 1 AND type = 'payroll'", [], |r| r.get(0))?);
    let take_home = if measured && income.get() > 0 { income } else { income.max(expected) };
    let loans = sum(
        "SELECT COALESCE(SUM(t.my_share_amount), 0) FROM transactions t LEFT JOIN categories c ON c.id = t.category_id LEFT JOIN category_groups g ON g.id = c.group_id
         WHERE t.type = 'expense' AND (t.loan_id IS NOT NULL OR g.key IN ('cash_loans','product_loans')) AND t.occurred_at >= ?1 AND t.occurred_at < ?2",
    )? + sum(
        "SELECT COALESCE(SUM(t.amount), 0) FROM transactions t JOIN accounts a ON a.id = t.to_account_id
         WHERE t.type = 'transfer' AND a.type = 'credit' AND t.occurred_at >= ?1 AND t.occurred_at < ?2",
    )?;
    let wants = sum(
        "SELECT COALESCE(SUM(t.my_share_amount), 0) FROM transactions t JOIN categories c ON c.id = t.category_id JOIN category_groups g ON g.id = c.group_id
         WHERE t.type = 'expense' AND t.loan_id IS NULL AND g.key NOT IN ('cash_loans','product_loans') AND c.kind = 'want' AND t.occurred_at >= ?1 AND t.occurred_at < ?2",
    )?;
    let needs = sum(
        "SELECT COALESCE(SUM(t.my_share_amount), 0) FROM transactions t LEFT JOIN categories c ON c.id = t.category_id LEFT JOIN category_groups g ON g.id = c.group_id
         WHERE t.type = 'expense' AND t.loan_id IS NULL AND COALESCE(g.key, '') NOT IN ('cash_loans','product_loans') AND COALESCE(c.kind, 'need') <> 'want'
           AND t.occurred_at >= ?1 AND t.occurred_at < ?2",
    )?;
    let saved = sum(
        "SELECT COALESCE(SUM(t.amount), 0) FROM transactions t JOIN accounts a ON a.id = t.to_account_id
         WHERE t.type = 'transfer' AND a.type <> 'credit' AND a.purpose IN ('emergency','sinking','goal') AND t.occurred_at >= ?1 AND t.occurred_at < ?2",
    )?;
    let lines = [("Needs", needs), ("Loans & cards", loans), ("Wants", wants), ("Saved", saved)]
        .into_iter()
        .map(|(label, amt)| {
            let bp = bp_of(amt, take_home);
            SplitLine { label: label.into(), pct_text: pct_text(bp), bp, amount: peso(amt) }
        })
        .collect();
    Ok((lines, take_home))
}

fn shares_of(lines: &[SplitLine]) -> budget_core::budget::Shares {
    let bp = |l: &str| lines.iter().find(|x| x.label == l).map(|x| x.bp).unwrap_or(0);
    budget_core::budget::Shares { needs: bp("Needs"), loans: bp("Loans & cards"), wants: bp("Wants"), saved: bp("Saved") }
}

/// The last 30 days as shares of take-home.
pub fn current_shares(conn: &Connection, today: NaiveDate) -> Result<budget_core::budget::Shares> {
    Ok(shares_of(&baseline_split(conn, today)?.0))
}

/// The Level 0 baseline (§5.4): measured once Level 0 is done and kept, so targets start
/// from where you were. `None` while still at Level 0.
pub fn baseline_shares(conn: &Connection, today: NaiveDate) -> Result<Option<budget_core::budget::Shares>> {
    if let Some(v) = get_setting(conn, "baseline_shares")? {
        return serde_json::from_str(&v).map(Some).map_err(|e| crate::error::DbError::Invalid(format!("baseline: {e}")));
    }
    if level(conn)? == 0 {
        return Ok(None);
    }
    let b = current_shares(conn, today)?;
    set_setting(conn, "baseline_shares", &serde_json::to_string(&b).map_err(|e| crate::error::DbError::Invalid(e.to_string()))?)?;
    Ok(Some(b))
}

/// What goes to the goal each payday: the savings target (baseline + 1 pt, §5.4) of a
/// usual payroll. Zero without a payroll schedule.
pub fn goal_per_payday(conn: &Connection, today: NaiveDate) -> Result<Centavos> {
    let (sum, n): (i64, i64) = conn.query_row(
        "SELECT COALESCE(SUM(expected_amount), 0), count(*) FROM income_schedules WHERE active = 1 AND type = 'payroll'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if n == 0 {
        return Ok(Centavos::ZERO);
    }
    Ok(budget_core::money::percent_bp(Centavos(sum / n), savings_target_bp(conn, today)?) + crate::journey::rollover_per_payday(conn)?)
}

/// The user took the smaller step: the active goal's target drops one step (never below a
/// payday's contribution), the miss run resets, and a fresh start is noted (§5.4).
pub fn accept_smaller_step(conn: &Connection, today: NaiveDate) -> Result<()> {
    let level = level(conn)?;
    let goal: Option<(i64, i64)> = conn
        .query_row(
            "SELECT g.id, g.target_amount FROM goals g JOIN goal_levels l ON l.id = g.level_id WHERE g.status = 'active' AND l.ordinal = ?1 AND g.target_amount IS NOT NULL LIMIT 1",
            [level],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((id, target)) = goal {
        let smaller = budget_core::ladder::smaller_target(Centavos(target), goal_per_payday(conn, today)?);
        conn.execute("UPDATE goals SET target_amount = ?1 WHERE id = ?2", rusqlite::params![smaller.get(), id])?;
    }
    let mut l = crate::ladder_run::load(conn)?;
    l.misses_in_a_row = 0;
    crate::ladder_run::save(conn, &l)?;
    set_setting(conn, "fresh_start", &format!("\"{}\"", crate::repo::date_str(today)))
}

pub fn view(conn: &Connection, today: NaiveDate) -> Result<GoalsView> {
    let level = self::level(conn)?;
    let ladder = crate::ladder_run::load(conn)?;
    let (met, of) = ladder.met_of_last(12);
    let mut st = conn.prepare("SELECT ordinal, title, description FROM goal_levels ORDER BY ordinal")?;
    let levels = st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?
        .into_iter()
        .map(|(o, title, detail)| {
            let (state, label) = if o < level {
                ("done", "Done")
            } else if o == level {
                ("now", "Now")
            } else if o == level + 1 {
                ("next", "Next")
            } else {
                ("locked", "Locked")
            };
            LevelRow { ordinal: o, title, goal: short_goal(o).into(), detail, unlock: unlock_text(o).into(), state: state.into(), state_label: label.into() }
        })
        .collect::<Vec<_>>();
    let title = levels.iter().find(|l| l.ordinal == level).map(|l| l.title.clone()).unwrap_or_default();
    let (baseline, take_home) = baseline_split(conn, today)?;

    let days = days_logged(conn)?;
    let confirmed = debts_confirmed(conn)?;
    let mut v = GoalsView {
        level,
        level_label: format!("Level {level}"),
        kicker: format!("Level {level} · now"),
        title,
        ring_bp: 0,
        pct_text: "0%".into(),
        ring_caption: format!("to Level {}", (level + 1).min(7)),
        amount_text: None,
        amount_of: None,
        sub: String::new(),
        chips: Vec::new(),
        level0: None,
        savings: savings(conn, today)?,
        transfer: None,
        milestones: milestones(conn)?,
        baseline_title: if level == 0 { "Your numbers so far".into() } else { "Your baseline split".into() },
        baseline,
        baseline_note: format!("Last 30 days, as a share of take-home ({}).", peso(take_home)),
        levels,
        offer_text: None,
        can_skip: crate::journey::can_skip(conn)?,
        refill: crate::journey::refill(conn, today)?,
        rollover_text: Some(crate::journey::rollover_per_payday(conn)?)
            .filter(|r| r.get() > 0)
            .map(|r| format!("{} each payday from debts you paid off goes to this goal.", peso(r))),
        on_track_text: if of == 0 { "First month".into() } else { format!("{met} of {of}") },
        skip_tokens: ladder.skip_tokens,
        paused: ladder.paused,
    };

    if level == 0 {
        let loans: i64 = conn.query_row("SELECT count(*) FROM loans WHERE status = 'active'", [], |r| r.get(0))?;
        let cards: i64 = conn.query_row("SELECT count(*) FROM credit_cards c JOIN accounts a ON a.id = c.account_id WHERE a.active = 1", [], |r| r.get(0))?;
        // Days count for 80% of the ring, the debt list for the rest.
        let ring = days.min(LEVEL0_DAYS) * 8_000 / LEVEL0_DAYS + if confirmed { 2_000 } else { 0 };
        v.ring_bp = ring;
        v.pct_text = pct_text(ring);
        v.amount_text = Some(format!("{} days", days.min(LEVEL0_DAYS)));
        v.amount_of = Some(format!("of {LEVEL0_DAYS}"));
        v.sub = "Log every peso, every day".into();
        v.chips = vec![
            format!("{loans} loan{} · {cards} card{} entered", if loans == 1 { "" } else { "s" }, if cards == 1 { "" } else { "s" }),
            if days >= LEVEL0_DAYS { "30 days logged".into() } else { format!("{} days to go", LEVEL0_DAYS - days) },
        ];
        v.level0 = Some(Level0 {
            days_logged: days,
            days_text: format!("{} of {LEVEL0_DAYS} days logged", days.min(LEVEL0_DAYS)),
            debts_text: if confirmed { "Every debt is entered".into() } else { "Entered every loan, card and PayLater?".into() },
            debts_confirmed: confirmed,
            complete: days >= LEVEL0_DAYS && confirmed,
        });
        return Ok(v);
    }

    // An active goal with a target and a pocket account (levels 2+).
    let goal: Option<(String, i64, Option<i64>)> = conn
        .query_row(
            "SELECT g.name, g.target_amount, g.account_id FROM goals g JOIN goal_levels l ON l.id = g.level_id
             WHERE g.status = 'active' AND l.ordinal = ?1 AND g.target_amount IS NOT NULL ORDER BY g.id LIMIT 1",
            [level],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if let Some((_name, target, account)) = goal {
        let target = Centavos(target);
        let saved = match account {
            Some(a) => crate::settings::account_balance(conn, a)?.max(Centavos::ZERO),
            None => Centavos::ZERO,
        };
        let ring = bp_of(saved.min(target), target);
        v.ring_bp = ring;
        v.pct_text = pct_text(ring);
        v.amount_text = Some(peso(saved));
        v.amount_of = Some(format!("of {}", peso(target)));
        if level == 2 {
            v.sub = "3 weeks of essentials".into();
        }
        if let Some(a) = account {
            let (name, insured): (String, bool) = conn.query_row("SELECT name, insured FROM accounts WHERE id = ?1", [a], |r| Ok((r.get(0)?, r.get(1)?)))?;
            v.chips.push(if insured { format!("{name} · PDIC insured") } else { name });
        }
        let per_pay = goal_per_payday(conn, today)?;
        if let Some(to_account) = account.filter(|_| saved < target && per_pay.get() > 0) {
            // Whole pesos: this is what gets typed into the bank app.
            let pesos = (per_pay.min(target - saved).get() + 99) / 100;
            v.transfer = Some(GoalTransfer { to_account, amount_text: pesos.to_string(), label: format!("Payroll in: add {}", peso(Centavos::from_pesos(pesos))) });
        }
        v.chips.push(if saved >= target {
            "Target reached".into()
        } else {
            match budget_core::ladder::refill_paydays(target - saved, per_pay) {
                Some(n) => format!("{} to go · ~{n} payday{}", peso(target - saved), if n == 1 { "" } else { "s" }),
                None => format!("{} to go", peso(target - saved)),
            }
        });
        if ladder.misses_in_a_row >= 2 {
            let smaller = budget_core::ladder::smaller_target(target, per_pay);
            v.offer_text = Some(format!(
                "Two months off target in a row. Try a smaller step: {} instead of {}, with a fresh start on your next payday. Your level stays.",
                peso(smaller), peso(target)
            ));
        }
    } else {
        v.sub = short_goal(level).into();
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Db, DbKey};

    #[test]
    fn level0_then_the_design_level2() {
        let db = Db::open_in_memory(&DbKey::from_bytes([5; 32])).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let c = db.conn();
        let v = view(c, today).unwrap();
        assert_eq!(v.level, 0);
        assert_eq!(v.levels[0].state, "now");
        assert_eq!(v.levels[1].state, "next");
        assert_eq!(v.level0.as_ref().unwrap().days_text, "0 of 30 days logged");
        // 30 no-spend days and the debt confirmation complete Level 0.
        for i in 0..30 {
            crate::repo::mark_no_spend(c, "pickup_run", today - Duration::days(i)).unwrap();
        }
        assert_eq!(days_logged(c).unwrap(), 30);
        assert_eq!(current_level(c).unwrap(), 0);
        confirm_debts(c).unwrap();
        assert_eq!(current_level(c).unwrap(), 1);
        assert_eq!(view(c, today).unwrap().levels[0].state, "done");

        // Design state: Level 2 Starter buffer, ₱5,760 of ₱9,000 = 64%.
        let mut db = Db::open_in_memory(&DbKey::from_bytes([6; 32])).unwrap();
        crate::fixtures::load_design_state(&mut db).unwrap();
        let v = view(db.conn(), today).unwrap();
        assert_eq!(v.level, 2);
        assert_eq!(v.title, "Starter buffer");
        assert_eq!(v.pct_text, "64%");
        assert_eq!(v.amount_text.as_deref(), Some("₱5,760"));
        assert_eq!(v.amount_of.as_deref(), Some("of ₱9,000"));
        assert_eq!(v.chips[0], "RCBC savings · PDIC insured");
        assert!(v.chips[1].starts_with("₱3,240 to go · ~"), "{}", v.chips[1]);
        assert!(v.offer_text.is_none());
        // Two misses in a row: the smaller step is offered, and accepting lowers the target.
        let c = db.conn();
        let mut l = crate::ladder_run::load(c).unwrap();
        l.misses_in_a_row = 2;
        crate::ladder_run::save(c, &l).unwrap();
        assert!(view(c, today).unwrap().offer_text.unwrap().contains("₱7,650 instead of ₱9,000"));
        accept_smaller_step(c, today).unwrap();
        let v2 = view(c, today).unwrap();
        assert!(v2.offer_text.is_none());
        assert_eq!(v2.amount_of.as_deref(), Some("of ₱7,650"));
        // The payday button carries whole pesos, never more than what's left to go.
        let t = v.transfer.as_ref().unwrap();
        let pesos: i64 = t.amount_text.parse().unwrap();
        assert!((1..=3_240).contains(&pesos), "{pesos}");
        // No pay logged, no rate (not 0%); then 5% of ₱20,000 saved this month.
        assert!(v.savings.is_none());
        let at = manila_to_unix(NaiveDate::from_ymd_opt(2026, 12, 17).unwrap(), 9, 0).unwrap();
        let from: i64 = c.query_row("SELECT id FROM accounts WHERE purpose = 'spending' AND type = 'bank' LIMIT 1", [], |r| r.get(0)).unwrap();
        crate::repo::insert_transaction(c, &crate::repo::NewTransaction { kind: crate::repo::TxKind::Income, category_id: None, ..crate::repo::NewTransaction::expense(at, Centavos::from_pesos(20_000), from, 0) }).unwrap();
        crate::repo::add_transfer(c, at, "1000", from, t.to_account).unwrap();
        // A small income doesn't stand in for the expected ₱35,000.
        assert!(view(c, today).unwrap().baseline_note.contains("₱35,000"));
        let s = view(c, today).unwrap().savings.unwrap();
        assert_eq!(s.now_text, "5%");
        // Finishing the level puts it at the top of the milestones, with its date.
        crate::journey::level_up(c, 3, today).unwrap();
        let m = view(c, today).unwrap().milestones;
        assert_eq!((m[0].title.as_str(), m[0].sub.as_str()), ("Level 2 done", "Dec 18, 2026 · Starter buffer"));
        assert_eq!(s.months.len(), 1);
        assert_eq!(s.months[0].label, "Dec");
        assert!(s.target_text.starts_with("target "), "{}", s.target_text);
        assert_eq!(s.months.iter().map(|m| m.height_bp).max().unwrap().max(s.target_height_bp), 7_800);
        assert_eq!(v.levels.iter().map(|l| l.state.as_str()).collect::<Vec<_>>(), ["done", "done", "now", "next", "locked", "locked", "locked", "locked"]);
        // Baseline: loans (installments + card payment) and needs are shares of take-home.
        let needs = &v.baseline[0];
        assert_eq!(needs.label, "Needs");
        assert!(needs.bp > 0);
    }
}
