//! Screen view-models: everything a screen shows, already computed and formatted in Rust.
//! The frontend only lays it out (money as display strings, plain numbers only for drawing).

use budget_core::budget::{daily_allowance, linear_expected, safe_to_spend, share_bp};
use budget_core::calendar::{BankCalendar, clamp_day, add_months};
use budget_core::loans::{Frequency, next_due_after};
use budget_core::payday::{IncomeSchedule, PayPeriod, WeekendRule, current_period};
use budget_core::status::{Status, pace_status};
use budget_core::time::{local_date_unix, manila, manila_to_unix};
use budget_core::Centavos;
use chrono::{DateTime, Datelike, Duration, NaiveDate, Timelike, Utc};
use rusqlite::{Connection, params};
use serde::Serialize;

use crate::error::Result;
use crate::repo::{date_str, parse_date};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusView {
    pub key: Status,
    pub icon: &'static str,
    pub word: &'static str,
}

impl From<Status> for StatusView {
    fn from(s: Status) -> Self {
        StatusView { key: s, icon: s.icon(), word: s.word() }
    }
}

pub(crate) fn peso(c: Centavos) -> String {
    // Screens show whole pesos; centavos stay exact underneath.
    let rounded = Centavos(((c.get() as i128 + if c.get() >= 0 { 50 } else { -50 }) / 100 * 100) as i64);
    rounded.format_peso()
}

fn md(d: NaiveDate) -> String {
    d.format("%b %-d").to_string()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Due {
    pub date: String,
    pub day_label: String,
    pub name: String,
    pub amount: String,
    pub status: StatusView,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bar {
    pub label: String,
    pub frac: f64,
    pub status: StatusView,
    pub today: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineItem {
    pub label: String,
    pub amount: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeView {
    /// The clock the numbers use (unix seconds), so the header's date and greeting match
    /// them (debug builds can pin it for the design screenshots).
    pub now_unix: i64,
    pub has_data: bool,
    /// Goal ladder level for the header chip (§5.4).
    pub level: i64,
    pub period_label: String,
    pub status: StatusView,
    pub safe_text: String,
    pub per_day_text: String,
    pub forecast_text: String,
    pub spent_text: String,
    pub expected_text: String,
    pub expected_label: String,
    /// Bar geometry in basis points of the period budget.
    pub spent_bp: i64,
    pub expected_bp: i64,
    pub liquid_bp: i64,
    pub next_pay_text: String,
    pub set_aside_text: String,
    pub today_status: StatusView,
    pub today_text: String,
    pub day_budget_text: String,
    pub today_items: Vec<LineItem>,
    pub left_text: String,
    pub left_label: String,
    pub ring_bp: i64,
    pub week: Vec<Bar>,
    pub auto_count: i64,
    /// Payments read from messages that wait for a tap in the inbox.
    pub pending_count: i64,
    pub last_auto: Option<String>,
    /// Cumulative spend today at each hour 7:00 … now, as a fraction of `chart_max` (0–1).
    pub chart_points: Vec<f64>,
    /// The usual range (p25–p75 of cumulative spending) at each hour 7 AM … 10 PM, as a
    /// fraction of the chart scale; empty until there is enough history (§6A.3 safe corridor).
    pub corridor_lo: Vec<f64>,
    pub corridor_hi: Vec<f64>,
    /// Where today ends at the usual pace from now (dashed forecast), fraction of the scale.
    pub forecast_end: Option<f64>,
    pub usual_label: String,
    /// Hours since 7:00 covered by the chart's x axis (7 AM → 10 PM = 15).
    pub chart_now_hour: f64,
    pub chart_budget_frac: f64,
    pub chart_label: String,
    pub dues: Vec<Due>,
    /// Rule-based coach line (templates over Rust facts) until the on-device model lands (M6).
    pub coach_line: String,
    /// A pay event whose window has opened (or passed) with no credit logged yet.
    pub pay_prompt: Option<PayPrompt>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PayPrompt {
    pub event_id: i64,
    pub title: String,
    pub amount_text: String,
    pub amount_input: String,
    pub status: StatusView,
}

pub(crate) struct Ctx {
    pub(crate) today: NaiveDate,
    pub(crate) period: Option<PayPeriod>,
    period_schedule: Option<i64>,
    pub(crate) next_pay: Option<(NaiveDate, String)>,
}

fn schedules(conn: &Connection) -> Result<Vec<(IncomeSchedule, String)>> {
    let mut st = conn.prepare(
        "SELECT id, window_start_day, window_end_day, weekend_rule, name FROM income_schedules WHERE active = 1 AND type = 'payroll'",
    )?;
    let rows = st
        .query_map([], |r| {
            let rule: String = r.get(3)?;
            Ok((
                IncomeSchedule {
                    id: r.get(0)?,
                    window_start_day: r.get::<_, i64>(1)? as u32,
                    window_end_day: r.get::<_, i64>(2)? as u32,
                    weekend_rule: match rule.as_str() {
                        "later" => WeekendRule::Later,
                        "none" => WeekendRule::None,
                        _ => WeekendRule::Earlier,
                    },
                },
                r.get::<_, String>(4)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub(crate) fn context(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar) -> Result<Ctx> {
    let today = now.with_timezone(&manila()).date_naive();
    let scheds = schedules(conn)?;
    let mut received = Vec::new();
    let mut st = conn.prepare(
        "SELECT schedule_id, actual_date FROM income_events WHERE type = 'payroll' AND actual_date IS NOT NULL",
    )?;
    let rows = st
        .query_map([], |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, String>(1)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut by_date = Vec::new();
    for (sid, d) in rows {
        let d = parse_date(&d)?;
        received.push(d);
        by_date.push((d, sid));
    }
    let plain: Vec<IncomeSchedule> = scheds.iter().map(|(s, _)| s.clone()).collect();
    let period = current_period(&plain, &received, today, cal);
    let period_schedule = period.and_then(|p| by_date.iter().find(|(d, _)| *d == p.start).and_then(|(_, s)| *s));
    let next_pay = period.and_then(|p| {
        let next = p.end + Duration::days(1);
        scheds
            .iter()
            .find(|(s, _)| {
                [(next.year(), next.month()), add_months(next.year(), next.month(), -1)]
                    .iter()
                    .any(|&(y, m)| s.expected_date(y, m, cal) == next)
            })
            .map(|(_, name)| (next, name.clone()))
    });
    Ok(Ctx { today, period, period_schedule, next_pay })
}

pub(crate) fn day_bounds(d: NaiveDate) -> (i64, i64) {
    let a = manila_to_unix(d, 0, 0).unwrap_or(0);
    let b = manila_to_unix(d + Duration::days(1), 0, 0).unwrap_or(i64::MAX);
    (a, b)
}

pub(crate) fn spent_between(conn: &Connection, from: i64, to: i64) -> Result<Centavos> {
    // Discretionary spending: expenses except loan installments (those are dues).
    let v: i64 = conn.query_row(
        "SELECT COALESCE(SUM(my_share_amount), 0) FROM transactions
         WHERE type = 'expense' AND loan_id IS NULL AND occurred_at >= ?1 AND occurred_at < ?2",
        params![from, to],
        |r| r.get(0),
    )?;
    Ok(Centavos(v))
}

/// Money that can be spent: bank, e-wallet and cash accounts used for spending or bills.
pub fn spendable_balance(conn: &Connection) -> Result<Centavos> {
    let v: i64 = conn.query_row(
        "SELECT COALESCE(SUM(a.opening_balance
            + COALESCE((SELECT SUM(amount) FROM transactions t WHERE t.account_id = a.id AND t.type = 'income'), 0)
            - COALESCE((SELECT SUM(amount) FROM transactions t WHERE t.account_id = a.id AND t.type IN ('expense','transfer')), 0)
            + COALESCE((SELECT SUM(amount) FROM transactions t WHERE t.to_account_id = a.id AND t.type = 'transfer'), 0)), 0)
         FROM accounts a
         WHERE a.active = 1 AND a.type IN ('bank','ewallet','cash') AND a.purpose IN ('spending','bills')",
        [],
        |r| r.get(0),
    )?;
    Ok(Centavos(v))
}

pub(crate) struct RawDue {
    pub(crate) date: NaiveDate,
    pub(crate) name: String,
    amount: Centavos,
    schedule: Option<i64>,
    sched_name: Option<String>,
}

pub(crate) fn upcoming_dues(conn: &Connection, today: NaiveDate, horizon: NaiveDate) -> Result<Vec<RawDue>> {
    let mut out = Vec::new();
    // Loans: the next installment not yet paid.
    let mut st = conn.prepare(
        "SELECT l.id, l.lender, l.purpose, l.installment_amount, l.frequency, l.due_day, l.pay_event_schedule_id, s.name,
                (SELECT MAX(occurred_at) FROM transactions t WHERE t.loan_id = l.id), l.start_date, l.prior_payments
         FROM loans l LEFT JOIN income_schedules s ON s.id = l.pay_event_schedule_id WHERE l.status = 'active'",
    )?;
    let loans = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)? as u32,
                r.get::<_, Option<i64>>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, Option<i64>>(8)?,
                r.get::<_, String>(9)?,
                r.get::<_, i64>(10)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for (lender, purpose, inst, freq, due_day, sched, sname, last_paid, start, prior) in loans {
        let f = if freq == "semi_monthly" { Frequency::SemiMonthly } else { Frequency::Monthly };
        // A brand-new loan (nothing paid, not even before the app) is first due after its start.
        let fresh_start = if prior == 0 { parse_date(&start).ok() } else { None };
        let after = last_paid
            .and_then(local_date_unix)
            .unwrap_or_else(|| fresh_start.map_or(today - Duration::days(1), |s| s.max(today - Duration::days(1))));
        let due = next_due_after(after, due_day, f);
        if due <= horizon {
            let name = match purpose {
                Some(p) if !p.is_empty() => format!("{p} installment"),
                _ => lender,
            };
            out.push(RawDue { date: due.max(today), name, amount: Centavos(inst), schedule: sched, sched_name: sname });
        }
    }
    // Recurring bills.
    let mut st = conn.prepare(
        "SELECT b.name, b.amount, b.due_day, b.pay_event_schedule_id, s.name, b.category_id FROM recurring_bills b
         LEFT JOIN income_schedules s ON s.id = b.pay_event_schedule_id WHERE b.active = 1",
    )?;
    let bills = st
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)? as u32, r.get::<_, Option<i64>>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, i64>(5)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for (name, amt, day, sched, sname, cat) in bills {
        let mut due = clamp_day(today.year(), today.month(), day);
        // Paid already: an expense in the bill's category from 15 days before its due day.
        let from = manila_to_unix(due - Duration::days(15), 0, 0).unwrap_or(0);
        let paid: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM transactions WHERE type = 'expense' AND category_id = ?1 AND occurred_at >= ?2)",
            params![cat, from],
            |r| r.get(0),
        )?;
        if due < today || paid {
            let (y, m) = add_months(today.year(), today.month(), 1);
            due = clamp_day(y, m, day);
        }
        if due <= horizon {
            out.push(RawDue { date: due, name, amount: Centavos(amt), schedule: sched, sched_name: sname });
        }
    }
    // Card statements still open: the minimum is what must be covered.
    let mut st = conn.prepare(
        "SELECT a.name, s.due_date, s.minimum_due, c.pay_event_schedule_id, i.name FROM card_statements s
         JOIN accounts a ON a.id = s.account_id JOIN credit_cards c ON c.account_id = s.account_id
         LEFT JOIN income_schedules i ON i.id = c.pay_event_schedule_id
         WHERE s.status = 'open' AND s.due_date >= ?1 AND s.due_date <= ?2",
    )?;
    let cards = st
        .query_map(params![date_str(today), date_str(horizon)], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, Option<i64>>(3)?, r.get::<_, Option<String>>(4)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for (name, due, min, sched, sname) in cards {
        out.push(RawDue { date: parse_date(&due)?, name: format!("{name} minimum"), amount: Centavos(min), schedule: sched, sched_name: sname });
    }
    out.sort_by(|a, b| a.date.cmp(&b.date).then(a.name.cmp(&b.name)));
    Ok(out)
}

/// The figures several screens share, computed once.
pub struct Numbers {
    pub today: NaiveDate,
    pub safe: Centavos,
    pub spent_today: Centavos,
    pub day_budget: Centavos,
    pub days_left: i64,
    /// Spendable balances (bank, e-wallet, cash for spending or bills).
    pub spendable: Centavos,
    /// Dues before the next payroll that this period's payroll covers, largest first.
    pub aside_dues: Vec<(String, Centavos)>,
    /// Cash-on-delivery orders still to be paid.
    pub cod: Centavos,
}

pub fn numbers(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar) -> Result<Numbers> {
    let cx = context(conn, now, cal)?;
    let today = cx.today;
    let next_pay_day = cx.next_pay.as_ref().map(|(d, _)| *d);
    let dues_raw = upcoming_dues(conn, today, today + Duration::days(14))?;
    let mut aside_dues: Vec<(String, Centavos)> = dues_raw
        .iter()
        .filter(|d| next_pay_day.is_none_or(|n| d.date < n))
        .filter(|d| d.schedule.is_some() && d.schedule == cx.period_schedule)
        .map(|d| (d.name.clone(), d.amount))
        .collect();
    aside_dues.sort_by_key(|(_, a)| -a.get());
    let cod = crate::repo::pending_cod(conn)?;
    let set_aside: Centavos = aside_dues.iter().map(|(_, a)| *a).sum::<Centavos>() + cod;
    let spendable = spendable_balance(conn)?;
    let safe = safe_to_spend(spendable, set_aside);
    let days_left = cx.period.map(|p| p.days_left(today)).unwrap_or(1).max(1);
    let (t_from, t_to) = day_bounds(today);
    let spent_today = spent_between(conn, t_from, t_to)?;
    let day_budget = daily_allowance(safe + spent_today, days_left);
    Ok(Numbers { today, safe, spent_today, day_budget, days_left, spendable, aside_dues, cod })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    pub id: i64,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TagChoice {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAddView {
    pub when_label: String,
    pub categories: Vec<Choice>,
    pub accounts: Vec<Choice>,
    pub default_account: Option<i64>,
    /// Every active account, for transfers and card payments (§4B.1).
    pub all_accounts: Vec<Choice>,
    /// The fuel category, which shows liters / odometer fields (§4A.4).
    pub fuel_category: Option<i64>,
    pub platforms: Vec<Choice>,
    /// Suggested tag for this moment: weekday afternoon → pickup run, weekend → going out.
    pub tag: Option<TagChoice>,
}

pub fn quick_add(conn: &Connection, now: DateTime<Utc>) -> Result<QuickAddView> {
    let local = now.with_timezone(&manila());
    let mut st = conn.prepare(
        "SELECT c.id, c.name FROM categories c
         LEFT JOIN (SELECT category_id, count(*) n FROM transactions WHERE type = 'expense' AND loan_id IS NULL GROUP BY category_id) u
           ON u.category_id = c.id
         WHERE c.active = 1 AND (c.quick = 1 OR u.n > 0) AND c.group_id NOT IN (1, 2, 8, 10)
         ORDER BY COALESCE(u.n, 0) DESC, c.quick DESC, c.sort LIMIT 12",
    )?;
    let categories = st
        .query_map([], |r| Ok(Choice { id: r.get(0)?, label: short_category(&r.get::<_, String>(1)?) }))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut st = conn.prepare(
        "SELECT a.id, a.name FROM accounts a
         LEFT JOIN (SELECT account_id, count(*) n FROM transactions WHERE type = 'expense' AND loan_id IS NULL GROUP BY account_id) u ON u.account_id = a.id
         WHERE a.active = 1 AND a.purpose IN ('spending','bills') ORDER BY COALESCE(u.n, 0) DESC, a.id",
    )?;
    let accounts = st
        .query_map([], |r| Ok(Choice { id: r.get(0)?, label: r.get(1)? }))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let wd = local.weekday().number_from_monday();
    let hour = local.hour();
    let tag = if wd >= 6 {
        Some(TagChoice { key: "weekend_outing".into(), label: "Going out".into() })
    } else if (15..22).contains(&hour) {
        Some(TagChoice { key: "pickup_run".into(), label: "Pickup run".into() })
    } else {
        None
    };
    let mut st = conn.prepare("SELECT id, name FROM accounts WHERE active = 1 ORDER BY type = 'credit', id")?;
    let all_accounts = st
        .query_map([], |r| Ok(Choice { id: r.get(0)?, label: r.get(1)? }))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut st = conn.prepare("SELECT id, name FROM platforms WHERE active = 1 ORDER BY id")?;
    let platforms = st
        .query_map([], |r| Ok(Choice { id: r.get(0)?, label: r.get(1)? }))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let fuel_category = conn.query_row("SELECT id FROM categories WHERE key = 'fuel'", [], |r| r.get(0)).ok();
    Ok(QuickAddView {
        all_accounts,
        fuel_category,
        platforms,
        when_label: local.format("%a %-I:%M %p").to_string(),
        default_account: accounts.first().map(|a| a.id),
        categories,
        accounts,
        tag,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpendPreview {
    pub valid: bool,
    pub amount_text: String,
    pub status: StatusView,
    pub today_line: String,
    pub base_bp: i64,
    pub add_bp: i64,
    pub budget_bp: i64,
    pub coach: String,
}

/// Where a typed amount lands on today's bar before saving (§6A.3 pre-spend check).
pub fn preview_spend(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar, amount_text: &str, mine_bp: i64) -> Result<SpendPreview> {
    let n = numbers(conn, now, cal)?;
    let amount = budget_core::money::parse_amount(amount_text);
    let valid = amount.is_some_and(|a| a.get() > 0);
    let typed = amount.unwrap_or(Centavos::ZERO);
    let mine = budget_core::money::percent_bp(typed, mine_bp.clamp(0, 10_000));
    let after = n.spent_today + mine;
    // Bar scale: the larger of the budget and what today would reach, plus headroom.
    let scale = Centavos((n.day_budget.get().max(after.get()) as i128 * 115 / 100) as i64).max(Centavos(1));
    let status = if !valid {
        Status::Learn
    } else if after > n.day_budget {
        if after.get() as i128 * 100 > n.day_budget.get() as i128 * 115 { Status::Over } else { Status::Watch }
    } else {
        Status::Ok
    };
    let coach = match status {
        Status::Learn => "Type an amount and I'll show where it lands before you save.".to_string(),
        Status::Ok => format!("Still on track: {} left for today after this.", peso(n.day_budget - after)),
        _ => format!("This takes today {} over its {} budget. Tomorrow's allowance gets a little smaller to make up for it.", peso(after - n.day_budget), peso(n.day_budget)),
    };
    Ok(SpendPreview {
        valid,
        amount_text: if amount_text.trim().is_empty() { "₱0".into() } else { typed.format_peso() },
        status: status.into(),
        today_line: format!("{} + {} of {}", peso(n.spent_today), peso(mine), peso(n.day_budget)),
        base_bp: share_bp(n.spent_today, scale),
        add_bp: share_bp(mine, scale),
        budget_bp: share_bp(n.day_budget, scale),
        coach,
    })
}

pub(crate) struct UsualDay {
    pub lo: [i64; 16],
    pub mid: [i64; 16],
    pub hi: [i64; 16],
    pub label: String,
}

/// The usual day (§6A.3): cumulative my-share spending at each hour 7 AM … 10 PM over past
/// days with spending, preferring the same weekday over the last 8 weeks (≥ 3 such days),
/// else any day in the last 4 weeks (≥ 7 days). p25 / median / p75 per hour.
pub(crate) fn usual_day(conn: &Connection, today: NaiveDate) -> Result<Option<UsualDay>> {
    let collect = |days: Vec<NaiveDate>| -> Result<Vec<[i64; 16]>> {
        let mut out = Vec::new();
        for d in days {
            let (from, to) = day_bounds(d);
            let mut st = conn.prepare_cached(
                "SELECT occurred_at, my_share_amount FROM transactions WHERE type = 'expense' AND loan_id IS NULL AND occurred_at >= ?1 AND occurred_at < ?2",
            )?;
            let txs = st.query_map(params![from, to], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?.collect::<std::result::Result<Vec<_>, _>>()?;
            if txs.iter().map(|t| t.1).sum::<i64>() <= 0 {
                continue;
            }
            let mut cum = [0i64; 16];
            for (h, slot) in cum.iter_mut().enumerate() {
                let cutoff = from + ((7 + h as i64) * 3600);
                *slot = txs.iter().filter(|(ts, _)| *ts <= cutoff).map(|(_, a)| *a).sum();
            }
            out.push(cum);
        }
        Ok(out)
    };
    let same: Vec<NaiveDate> = (1..=8).map(|w| today - Duration::days(7 * w)).collect();
    let mut days = collect(same)?;
    let mut label = format!("vs. your usual {}", today.format("%A"));
    if days.len() < 3 {
        days = collect((1..=28).map(|i| today - Duration::days(i)).collect())?;
        label = "vs. your usual day".into();
        if days.len() < 7 {
            return Ok(None);
        }
    }
    let q = |h: usize, p: usize| {
        let mut v: Vec<i64> = days.iter().map(|d| d[h]).collect();
        v.sort_unstable();
        v[(v.len() - 1) * p / 100]
    };
    let mut u = UsualDay { lo: [0; 16], mid: [0; 16], hi: [0; 16], label };
    for h in 0..16 {
        u.lo[h] = q(h, 25);
        u.mid[h] = q(h, 50);
        u.hi[h] = q(h, 75);
    }
    Ok(Some(u))
}

/// Learns the spending pace from completed pay periods before `current_start` (§9B.1):
/// each period runs from one received payroll to the day before the next.
pub fn learned_profile(conn: &Connection, current_start: NaiveDate) -> Result<Option<budget_core::pace::PaceProfile>> {
    let mut st = conn.prepare(
        "SELECT DISTINCT actual_date FROM income_events WHERE type = 'payroll' AND actual_date IS NOT NULL AND actual_date <= ?1 ORDER BY actual_date",
    )?;
    let dates = st
        .query_map([date_str(current_start)], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?
        .iter()
        .map(|d| parse_date(d))
        .collect::<Result<Vec<_>>>()?;
    let mut periods = Vec::new();
    for w in dates.windows(2) {
        let (start, end) = (w[0], w[1]);
        let (from, _) = day_bounds(start);
        let (to, _) = day_bounds(end);
        let daily = crate::repo::daily_spending(conn, from, to)?;
        let n = (end - start).num_days();
        let series: Vec<Centavos> = (0..n).map(|i| daily.get(&(start + Duration::days(i))).copied().unwrap_or(Centavos::ZERO)).collect();
        periods.push(series);
    }
    // The most recent periods matter most: learn from the last six.
    let keep = periods.len().saturating_sub(6);
    Ok(budget_core::pace::learn(&periods[keep..]))
}

pub fn home(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar) -> Result<HomeView> {
    let cx = context(conn, now, cal)?;
    let today = cx.today;
    let local_now = now.with_timezone(&manila());

    let has_data: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM transactions)", [], |r| r.get(0))?;

    // Period, dues and safe-to-spend.
    let period = cx.period;
    let next_pay_day = cx.next_pay.as_ref().map(|(d, _)| *d);
    let horizon_14 = today + Duration::days(14);
    let dues_raw = upcoming_dues(conn, today, horizon_14)?;
    let set_aside: Centavos = dues_raw
        .iter()
        .filter(|d| next_pay_day.is_none_or(|n| d.date < n))
        .filter(|d| d.schedule.is_some() && d.schedule == cx.period_schedule)
        .map(|d| d.amount)
        .sum();
    let balance = spendable_balance(conn)?;
    let safe = safe_to_spend(balance, set_aside);
    let days_left = period.map(|p| p.days_left(today)).unwrap_or(1).max(1);

    let (p_from, _) = day_bounds(period.map(|p| p.start).unwrap_or(today));
    let (t_from, t_to) = day_bounds(today);
    let spent_period = spent_between(conn, p_from, t_to)?;
    let spent_today = spent_between(conn, t_from, t_to)?;
    let budget = safe + spent_period; // what the period had for spending
    let elapsed_days = period.map(|p| (today - p.start).num_days()).unwrap_or(0);
    let permille = ((local_now.hour() * 60 + local_now.minute()) as i64 * 1000) / (24 * 60);
    // Pace comes from the learned profile of past pay periods (§6A.2). Until two periods
    // exist the period shows Learning (§6A.1) and the tick marks an even spread of the budget.
    let profile = learned_profile(conn, period.map(|p| p.start).unwrap_or(today))?;
    let period_days = period.map(|p| p.days()).unwrap_or(1).max(1);
    let elapsed_permille = ((elapsed_days * 1000 + permille) / period_days).clamp(0, 1000);
    let expected = match &profile {
        Some(pr) => budget_core::pace::expected_by_now(pr, budget, elapsed_permille),
        None => linear_expected(budget, period_days, elapsed_days, permille),
    };
    let has_pace = profile.is_some();
    let p_status = if has_data && has_pace { pace_status(spent_period, expected) } else { Status::Learn };
    let hero_status = if safe.is_negative() { Status::Act } else if p_status == Status::Win { Status::Ok } else { p_status };
    let projected_left = if expected.get() > 0 {
        budget - Centavos((spent_period.get() as i128 * budget.get() as i128 / expected.get() as i128) as i64)
    } else {
        budget
    };
    let end_label = period.map(|p| md(p.end + Duration::days(1))).unwrap_or_default();

    // Today against today's allowance (safe was computed after today's spending).
    let day_budget = daily_allowance(safe + spent_today, days_left);
    // Same thresholds as the pre-spend check: up to 115% of today's allowance is Watch.
    let d_status = if !has_data { Status::Learn } else { pace_status(spent_today, day_budget.max(Centavos(1))).max_ok() };

    let mut st = conn.prepare(
        "SELECT t.my_share_amount, c.name, t.source, t.merchant,
                EXISTS(SELECT 1 FROM transaction_tags x JOIN tags g ON g.id = x.tag_id WHERE x.transaction_id = t.id AND g.key = 'pickup_run')
         FROM transactions t LEFT JOIN categories c ON c.id = t.category_id
         WHERE t.type = 'expense' AND t.loan_id IS NULL AND t.occurred_at >= ?1 AND t.occurred_at < ?2
         ORDER BY t.my_share_amount DESC",
    )?;
    let today_items = st
        .query_map(params![t_from, t_to], |r| {
            let amt: i64 = r.get(0)?;
            let cat: Option<String> = r.get(1)?;
            let source: String = r.get(2)?;
            let pickup: bool = r.get(4)?;
            let mut label = short_category(cat.as_deref().unwrap_or("Other"));
            if pickup {
                label.push_str(" · pickup");
            } else if source == "auto" {
                label.push_str(" · auto");
            }
            Ok(LineItem { label, amount: peso(Centavos(amt)) })
        })?
        .take(4)
        .collect::<std::result::Result<Vec<_>, _>>()?;

    // Last 7 days.
    let mut week = Vec::with_capacity(7);
    let mut vals = Vec::with_capacity(7);
    for i in (0..7).rev() {
        let d = today - Duration::days(i);
        let (a, b) = day_bounds(d);
        vals.push((d, spent_between(conn, a, b)?));
    }
    let max = vals.iter().map(|(_, v)| v.get()).max().unwrap_or(0).max(day_budget.get()).max(1);
    for (d, v) in vals {
        let st = if v.get() == 0 { Status::Learn } else { pace_status(v, day_budget.max(Centavos(1))).max_ok() };
        week.push(Bar {
            label: d.format("%a").to_string().chars().next().map(String::from).unwrap_or_default(),
            frac: v.get() as f64 / max as f64,
            status: st.into(),
            today: d == today,
        });
    }

    // Auto-logged.
    let pending_count: i64 = conn.query_row("SELECT count(*) FROM captures WHERE status = 'pending'", [], |r| r.get(0))?;
    let auto_count: i64 = conn.query_row(
        "SELECT count(*) FROM transactions WHERE source = 'auto' AND occurred_at >= ?1 AND occurred_at < ?2",
        params![t_from, t_to],
        |r| r.get(0),
    )?;
    let last_auto: Option<String> = conn
        .query_row(
            "SELECT COALESCE(t.merchant, c.name), t.amount, c.name FROM transactions t LEFT JOIN categories c ON c.id = t.category_id
             WHERE t.source = 'auto' ORDER BY t.occurred_at DESC LIMIT 1",
            [],
            |r| Ok(format!("{} {} → {}", r.get::<_, String>(0)?, peso(Centavos(r.get(1)?)), short_category(&r.get::<_, String>(2)?))),
        )
        .ok();

    // Live chart: cumulative today from 7 AM, one point per hour up to now.
    let mut st = conn.prepare(
        "SELECT occurred_at, my_share_amount FROM transactions
         WHERE type = 'expense' AND loan_id IS NULL AND occurred_at >= ?1 AND occurred_at < ?2 ORDER BY occurred_at",
    )?;
    let txs = st
        .query_map(params![t_from, t_to], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let now_h = ((local_now.hour() as f64 + local_now.minute() as f64 / 60.0) - 7.0).clamp(0.0, 15.0);
    let corridor = usual_day(conn, today)?;
    let hi_max = corridor.as_ref().map(|c| c.hi.last().copied().unwrap_or(0)).unwrap_or(0);
    let scale = (day_budget.get().max(spent_today.get()).max(hi_max) as f64 * 1.6).max(1.0);
    let mut chart_points = Vec::new();
    let mut h = 0.0;
    while h <= now_h + 1e-9 {
        let cutoff = t_from + ((7.0 + h) * 3600.0) as i64;
        let cum: i64 = txs.iter().filter(|(ts, _)| *ts <= cutoff).map(|(_, a)| *a).sum();
        chart_points.push(cum as f64 / scale);
        h += 1.0;
    }
    if (now_h - (h - 1.0)).abs() > 1e-6 {
        chart_points.push(spent_today.get() as f64 / scale);
    }

    // The forecast follows the usual day from now to 10 PM.
    let now_idx = (now_h.floor() as usize).min(15);
    let forecast_end = corridor.as_ref().map(|c| (spent_today.get() + (c.mid[15] - c.mid[now_idx]).max(0)) as f64 / scale);
    let (corridor_lo, corridor_hi) = match &corridor {
        Some(c) => (c.lo.iter().map(|v| *v as f64 / scale).collect(), c.hi.iter().map(|v| *v as f64 / scale).collect()),
        None => (Vec::new(), Vec::new()),
    };
    let usual_label = corridor.as_ref().map(|c| c.label.clone()).unwrap_or_else(|| "against today's budget".into());

    let dues = dues_raw
        .iter()
        .map(|d| {
            let set = d.schedule.is_some() && d.schedule == cx.period_schedule;
            let (status, note) = if set {
                (Status::Set, format!("Set aside from {}", d.sched_name.clone().unwrap_or_default().to_lowercase()))
            } else {
                (Status::Watch, "Not set aside yet · from safe-to-spend".to_string())
            };
            Due {
                date: date_str(d.date),
                day_label: format!("{}\n{}", d.date.format("%b").to_string().to_uppercase(), d.date.day()),
                name: d.name.clone(),
                amount: peso(d.amount),
                status: status.into(),
                note,
            }
        })
        .collect();

    Ok(HomeView {
        now_unix: now.timestamp(),
        level: crate::goals::level(conn)?,
        has_data,
        period_label: period
            .map(|p| format!("{} – {} · day {} of {}", md(p.start), md(p.end + Duration::days(1)), p.day_number(today).unwrap_or(1), p.days()))
            .unwrap_or_default(),
        status: hero_status.into(),
        safe_text: peso(safe),
        per_day_text: peso(daily_allowance(safe, days_left)),
        forecast_text: if !has_pace {
            // No learned pace yet: don't project, just say how long the money has to last.
            format!("{days_left} days to {end_label}")
        } else if projected_left.is_negative() {
            format!("{} short at this pace", peso(-projected_left))
        } else {
            format!("{} spare by {end_label}", peso(projected_left))
        },
        spent_text: peso(spent_period),
        expected_text: peso(expected),
        expected_label: if has_pace { "Usual by now".into() } else { "Even pace by now".into() },
        spent_bp: share_bp(spent_period, budget),
        expected_bp: share_bp(expected, budget),
        liquid_bp: (10_000 - share_bp(spent_period, budget)).max(600),
        next_pay_text: cx
            .next_pay
            .as_ref()
            .map(|(d, name)| {
                let n = (*d - today).num_days();
                if n <= 0 { format!("{name} today") } else if n == 1 { format!("{name} tomorrow") } else { format!("{name} in {n} days") }
            })
            .unwrap_or_default(),
        set_aside_text: format!("{} bills set aside", peso(set_aside)),
        today_status: d_status.into(),
        today_text: peso(spent_today),
        day_budget_text: format!("of {} {} budget", peso(day_budget), today.format("%A")),
        today_items,
        left_text: if spent_today <= day_budget { peso(day_budget - spent_today) } else { format!("+{}", peso(spent_today - day_budget)) },
        left_label: if spent_today <= day_budget { "left for today".into() } else { "over today".into() },
        ring_bp: share_bp(spent_today, day_budget),
        week,
        auto_count,
        pending_count,
        last_auto,
        chart_points,
        corridor_lo,
        corridor_hi,
        forecast_end,
        usual_label,
        chart_now_hour: now_h,
        chart_budget_frac: day_budget.get() as f64 / scale,
        chart_label: format!("Spent {} today against a {} budget", peso(spent_today), peso(day_budget)),
        dues,
        pay_prompt: pay_prompt(conn, today)?,
        coach_line: match hero_status {
            Status::Learn if !has_data => "Welcome. Add your first expense with the orange button, and I'll start learning your usual week.".into(),
            Status::Learn => format!("Still learning your usual pace. {} spent this pay so far, and {} is safe to spend until {end_label}.", peso(spent_period), peso(safe)),
            Status::Act => format!("Safe to spend is below zero: {} short before {end_label}. Pause wants until payday and check the dues below.", peso(-safe)),
            Status::Over => format!("Over pace: {} spent against {} usual by now. Keep the next few days light and you can still reach {end_label}.", peso(spent_period), peso(expected)),
            Status::Watch => format!("A little ahead of pace: {} spent, {} usual by now. A lighter weekend puts you back on track.", peso(spent_period), peso(expected)),
            _ => if projected_left.is_negative() {
                format!("On track so far: {} spent this pay. Keep tonight light.", peso(spent_period))
            } else {
                format!("You're on track: {} spent this pay. Keep this pace and you finish with about {} spare by {end_label}.", peso(spent_period), peso(projected_left))
            },
        },
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoanRow {
    pub id: i64,
    pub lender: String,
    pub purpose: String,
    /// The installment as display text, also the default for "Paid" and the edit form.
    pub installment: String,
    pub due_day: u32,
    /// Effective monthly rate once the amount borrowed is known (§4B.5).
    pub rate_text: Option<String>,
    pub mono: String,
    pub name: String,
    pub sub: String,
    pub left: String,
    pub paid_bp: i64,
    pub paid: String,
    pub ends: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoansView {
    pub has_loans: bool,
    pub burden_bp: i64,
    pub burden_text: String,
    pub burden_status: StatusView,
    pub payments_line: String,
    pub split_line: String,
    pub debt_free_text: String,
    pub debt_free_sub: String,
    pub loans: Vec<LoanRow>,
    /// Accounts a payment can come from.
    pub pay_accounts: Vec<Choice>,
    /// Cards a new installment plan can sit on.
    pub cards: Vec<Choice>,
}

pub(crate) fn ordinal(n: u32) -> String {
    let suf = match (n % 10, n % 100) {
        (1, 11) | (2, 12) | (3, 13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suf}")
}

pub fn loans(conn: &Connection, now: DateTime<Utc>) -> Result<LoansView> {
    use budget_core::loans::{payments_left, payoff_date, remaining_balance};
    use budget_core::status::loan_burden_status;
    let today = now.with_timezone(&manila()).date_naive();
    let take_home: i64 = conn.query_row(
        "SELECT COALESCE(SUM(expected_amount), 0) FROM income_schedules WHERE active = 1 AND type = 'payroll'",
        [],
        |r| r.get(0),
    )?;
    let mut st = conn.prepare(
        "SELECT l.id, l.type, l.lender, l.purpose, l.total_payable, l.installment_amount, l.frequency, l.due_day, l.term_count, l.principal,
                l.prior_payments + (SELECT count(*) FROM transactions t WHERE t.loan_id = l.id AND t.type = 'expense'),
                l.prior_paid + (SELECT COALESCE(SUM(amount), 0) FROM transactions t WHERE t.loan_id = l.id AND t.type = 'expense')
         FROM loans l WHERE l.status = 'active' ORDER BY l.id",
    )?;
    let raw = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, i64>(7)? as u32,
                r.get::<_, i64>(8)?,
                r.get::<_, i64>(10)?,
                r.get::<_, i64>(11)?,
                r.get::<_, i64>(9)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let (mut cash, mut product) = (Centavos::ZERO, Centavos::ZERO);
    let mut last_end: Option<NaiveDate> = None;
    let mut rows = Vec::new();
    for (id, ty, lender, purpose, total, inst, freq, due_day, term, paid_n, paid_sum, principal) in raw {
        let f = if freq == "semi_monthly" { Frequency::SemiMonthly } else { Frequency::Monthly };
        let monthly = Centavos(inst * if f == Frequency::SemiMonthly { 2 } else { 1 });
        if ty == "cash" { cash += monthly } else { product += monthly }
        let left = remaining_balance(Centavos(total), &[Centavos(paid_sum)]);
        let n_left = payments_left(left, Centavos(inst));
        let end = payoff_date(today, due_day, f, n_left);
        if let Some(e) = end {
            last_end = Some(last_end.map_or(e, |l: NaiveDate| l.max(e)));
        }
        let kind = match ty.as_str() { "cash" => "Cash loan", "bnpl" => "Buy now, pay later", _ => "Product loan" };
        let name = match purpose.as_deref() {
            Some(p) if !p.is_empty() => format!("{p} · {lender}"),
            _ => lender.clone(),
        };
        rows.push(LoanRow {
            id,
            lender: lender.clone(),
            purpose: purpose.clone().unwrap_or_default(),
            installment: Centavos(inst).format_peso(),
            due_day,
            rate_text: (principal < total && freq != "semi_monthly")
                .then(|| budget_core::loans::effective_monthly_rate_bp(Centavos(principal), Centavos(inst), term as u32))
                .flatten()
                .map(|bp| {
                    let tenths = (bp + 5) / 10;
                    if tenths % 10 == 0 { format!("about {}% a month", tenths / 10) } else { format!("about {}.{}% a month", tenths / 10, tenths % 10) }
                }),
            mono: name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default(),
            name,
            sub: format!("{kind} · {} on the {}", peso(Centavos(inst)), ordinal(due_day)),
            left: peso(left),
            paid_bp: if term > 0 { (paid_n.min(term) * 10_000) / term } else { 0 },
            paid: format!("{} of {} paid", paid_n.min(term), term),
            ends: end.map(|e| format!("Ends {}", e.format("%b %Y"))).unwrap_or_else(|| "Paid off".into()),
        });
    }
    let total = cash + product;
    let bp = if take_home > 0 { (total.get() as i128 * 10_000 / take_home as i128) as i64 } else { 0 };
    let pct_of = |c: Centavos| if take_home > 0 { (c.get() as i128 * 100 / take_home as i128) as i64 } else { 0 };
    let mut st = conn.prepare("SELECT id, name FROM accounts WHERE active = 1 AND type IN ('bank','ewallet','cash') ORDER BY purpose <> 'spending', id")?;
    let pay_accounts = st
        .query_map([], |r| Ok(Choice { id: r.get(0)?, label: r.get(1)? }))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut st = conn.prepare("SELECT a.id, a.name FROM credit_cards c JOIN accounts a ON a.id = c.account_id WHERE a.active = 1 ORDER BY a.id")?;
    let card_choices = st
        .query_map([], |r| Ok(Choice { id: r.get(0)?, label: r.get(1)? }))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(LoansView {
        cards: card_choices,
        pay_accounts,
        has_loans: !rows.is_empty(),
        burden_bp: bp,
        burden_text: format!("{}%", (bp + 50) / 100),
        burden_status: if rows.is_empty() { Status::Learn.into() } else { loan_burden_status(bp).into() },
        payments_line: format!("{} of {}", peso(total), peso(Centavos(take_home))),
        split_line: format!("Cash {}% · Product {}%", pct_of(cash), pct_of(product)),
        debt_free_text: last_end.map(|d| d.format("%B %Y").to_string()).unwrap_or_else(|| "Debt-free".into()),
        debt_free_sub: "Paying every installment on time, no extra payments".into(),
        loans: rows,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineRow {
    pub time: String,
    pub name: String,
    pub sub: String,
    pub amount: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodayView {
    /// "Today", "Yesterday" or the weekday, for the screen title.
    pub title: String,
    /// The day shown ('YYYY-MM-DD') and its neighbours for the day picker; no next after today.
    pub date: String,
    pub prev_date: String,
    pub next_date: Option<String>,
    pub title_sub: String,
    pub spent_text: String,
    pub status: StatusView,
    pub over_text: String,
    pub needs_bp: i64,
    pub wants_bp: i64,
    pub moto_bp: i64,
    pub budget_bp: i64,
    pub needs_text: String,
    pub wants_text: String,
    pub moto_text: String,
    /// My spending per hour 7 AM … 8 PM, as a fraction of the busiest hour.
    pub hours: Vec<f64>,
    pub pickup: Option<PickupCard>,
    /// Weekday with no pickup-run spending yet: offer "Nothing bought" (or show it's recorded).
    pub pickup_prompt: Option<String>,
    /// Weekend: the prompt is about going out ("Free day") instead of the pickup run.
    pub weekend: bool,
    /// This week's pickup runs (or this weekend's outings) against the usual.
    pub outing_budget_text: Option<String>,
    pub outing_budget_status: Option<StatusView>,
    /// Her share of costs I paid since the last settle-up (§10 shared costs).
    pub owed_text: Option<String>,
    pub owed_sub: String,
    pub timeline: Vec<TimelineRow>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickupCard {
    pub title: String,
    pub share_text: String,
    pub chips: Vec<String>,
}

pub fn today(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar) -> Result<TodayView> {
    today_fn(conn, now, cal)
}

fn today_fn(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar) -> Result<TodayView> {
    let n = numbers(conn, now, cal)?;
    let cx = context(conn, now, cal)?;
    let (t_from, t_to) = day_bounds(n.today);
    let mut st = conn.prepare(
        "SELECT t.id, t.occurred_at, t.amount, t.my_share_amount, t.share_mode, t.source, COALESCE(t.merchant, c.name), c.name, c.kind, g.key,
                EXISTS(SELECT 1 FROM transaction_tags x JOIN tags tg ON tg.id = x.tag_id WHERE x.transaction_id = t.id AND tg.key IN ('pickup_run','weekend_outing'))
         FROM transactions t LEFT JOIN categories c ON c.id = t.category_id LEFT JOIN category_groups g ON g.id = c.group_id
         WHERE t.type = 'expense' AND t.loan_id IS NULL AND t.occurred_at >= ?1 AND t.occurred_at < ?2
         ORDER BY t.occurred_at DESC",
    )?;
    struct Row { ts: i64, amount: i64, mine: i64, share: String, source: String, name: String, cat: String, kind: String, group: String, pickup: bool }
    let rows = st
        .query_map(params![t_from, t_to], |r| {
            Ok(Row {
                ts: r.get(1)?,
                amount: r.get(2)?,
                mine: r.get(3)?,
                share: r.get(4)?,
                source: r.get(5)?,
                name: r.get::<_, Option<String>>(6)?.unwrap_or_else(|| "Expense".into()),
                cat: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                kind: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
                group: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
                pickup: r.get(10)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let (mut needs, mut wants, mut moto) = (Centavos::ZERO, Centavos::ZERO, Centavos::ZERO);
    let mut hours = vec![0i64; 14];
    for r in &rows {
        let m = Centavos(r.mine);
        if r.group == "motorcycle" && r.kind != "want" { moto += m } else if r.kind == "want" { wants += m } else { needs += m }
        if let Some(dt) = DateTime::<Utc>::from_timestamp(r.ts, 0) {
            let h = dt.with_timezone(&manila()).hour() as i64;
            let i = (h - 7).clamp(0, 13) as usize;
            hours[i] += r.mine;
        }
    }
    let scale = Centavos(n.day_budget.get().max(n.spent_today.get()).max(1));
    let hmax = *hours.iter().max().unwrap_or(&0);
    let status = pace_status(n.spent_today, n.day_budget.max(Centavos(1))).max_ok();
    let owed = Some(crate::repo::shared_owed(conn)?);
    let wk = n.today.weekday().number_from_monday() >= 6;
    let ob = match outing_budget(conn, if wk { "weekend_outing" } else { "pickup_run" }, n.today)? {
        (this, Some(usual)) => Some((this, usual)),
        _ => None,
    };
    // Weekdays have the pickup run (§4A.2), weekends the outing (§4A.3).
    let weekend = n.today.weekday().number_from_monday() >= 6;
    let okey = if weekend { "weekend_outing" } else { "pickup_run" };
    let place: Option<String> = conn
        .query_row(
            "SELECT o.place FROM outings o JOIN tags t ON t.id = o.tag_id WHERE t.key = ?1 AND o.date = ?2 AND o.place IS NOT NULL ORDER BY o.id DESC LIMIT 1",
            params![okey, date_str(n.today)],
            |r| r.get(0),
        )
        .ok();
    let pickups: Vec<&Row> = rows.iter().filter(|r| r.pickup).collect();
    let pickup = (!pickups.is_empty()).then(|| PickupCard {
        title: match (weekend, place.as_deref()) {
            (true, Some(p)) => format!("Going out · {p}"),
            (true, None) => "Going out · today".into(),
            (false, _) => "Pickup run · today".into(),
        },
        share_text: peso(pickups.iter().map(|r| Centavos(r.mine)).sum()),
        chips: pickups
            .iter()
            .map(|r| format!("{} {}{}", r.name, peso(Centavos(r.amount)), if r.share == "split" { " · split" } else { "" }))
            .collect(),
    });
    let pickup_prompt = if pickup.is_none() {
        let st: Option<String> = conn
            .query_row(
                "SELECT o.status FROM outings o JOIN tags t ON t.id = o.tag_id WHERE t.key = ?1 AND o.date = ?2 ORDER BY o.id DESC LIMIT 1",
                params![okey, date_str(n.today)],
                |r| r.get(0),
            )
            .ok();
        Some(if st.as_deref() == Some("no_spend") { "no_spend".to_string() } else { "ask".to_string() })
    } else {
        None
    };
    let timeline = rows
        .iter()
        .map(|r| {
            let mut sub = vec![if r.kind == "want" { "Wants".to_string() } else if r.group == "motorcycle" { "Motorcycle".into() } else { "Needs".into() }];
            if r.pickup { sub.push(if weekend { "going out".into() } else { "pickup run".into() }) }
            if r.share == "split" { sub.push("split".into()) }
            match r.source.as_str() { "auto" => sub.push("auto-logged".into()), "receipt" => sub.push("scanned receipt".into()), _ => {} }
            TimelineRow {
                time: DateTime::<Utc>::from_timestamp(r.ts, 0)
                    .map(|d| d.with_timezone(&manila()).format("%-I:%M%P").to_string().trim_end_matches('m').to_uppercase())
                    .unwrap_or_default(),
                name: if r.name == r.cat { short_category(&r.cat) } else { format!("{} · {}", short_category(&r.cat), r.name) },
                sub: sub.join(" · "),
                amount: peso(Centavos(r.mine)),
            }
        })
        .collect();
    Ok(TodayView {
        title: "Today".into(),
        date: date_str(n.today),
        prev_date: date_str(n.today - Duration::days(1)),
        next_date: None,
        title_sub: format!(
            "{}{}",
            n.today.format("%a, %-d %b"),
            cx.period.and_then(|p| p.day_number(n.today).map(|d| format!(" · Day {d} of {}", p.days()))).unwrap_or_default()
        ),
        spent_text: peso(n.spent_today),
        status: status.into(),
        over_text: if n.spent_today > n.day_budget {
            format!("{} over", peso(n.spent_today - n.day_budget))
        } else {
            format!("{} left", peso(n.day_budget - n.spent_today))
        },
        needs_bp: share_bp(needs, scale),
        wants_bp: share_bp(wants, scale),
        moto_bp: share_bp(moto, scale),
        budget_bp: share_bp(n.day_budget, scale),
        needs_text: peso(needs),
        wants_text: peso(wants),
        moto_text: peso(moto),
        hours: hours.iter().map(|h| if hmax > 0 { *h as f64 / hmax as f64 } else { 0.0 }).collect(),
        pickup,
        pickup_prompt,
        weekend,
        outing_budget_text: ob.map(|(this, usual)| format!("{} {} of a usual {}", if weekend { "This weekend" } else { "This week" }, peso(this), peso(usual))),
        outing_budget_status: ob.map(|(this, usual)| pace_status(this, usual.max(Centavos(1))).max_ok().into()),
        owed_text: owed.filter(|(c, _)| c.get() > 0).map(|(c, _)| peso(c)),
        owed_sub: owed.map(|(_, n)| format!("Her part of {n} shared cost{} since you last settled", if n == 1 { "" } else { "s" })).unwrap_or_default(),
        timeline,
    })
}

/// Spending tagged to `tag` (my share) per week (Mon–Sun) or weekend (Sat–Sun): this one so
/// far and the usual over the 8 before it (§4A.2, §4A.3, §11 #12). The usual is `None`
/// until some of those 8 had tagged spending.
pub fn outing_budget(conn: &Connection, tag: &str, today: NaiveDate) -> Result<(Centavos, Option<Centavos>)> {
    let monday = today - Duration::days(today.weekday().num_days_from_monday() as i64);
    let (start, len) = if tag == "weekend_outing" { (monday + Duration::days(5), 2) } else { (monday, 7) };
    let sum = |from: NaiveDate, days: i64| -> Result<Centavos> {
        let v: i64 = conn.query_row(
            "SELECT COALESCE(SUM(t.my_share_amount), 0) FROM transactions t JOIN transaction_tags x ON x.transaction_id = t.id JOIN tags g ON g.id = x.tag_id
             WHERE g.key = ?1 AND t.type = 'expense' AND t.occurred_at >= ?2 AND t.occurred_at < ?3",
            params![tag, manila_to_unix(from, 0, 0).unwrap_or(0), manila_to_unix(from + Duration::days(days), 0, 0).unwrap_or(0)],
            |r| r.get(0),
        )?;
        Ok(Centavos(v))
    };
    let this = sum(start, len)?;
    let mut total = Centavos::ZERO;
    let mut any = false;
    for w in 1..=8 {
        let v = sum(start - Duration::days(7 * w), len)?;
        any |= v.get() > 0;
        total += v;
    }
    Ok((this, any.then(|| Centavos(total.get() / 8))))
}

/// The daily log for an earlier day (§10 Daily log): same breakdown and timeline. A past
/// day has no live allowance, so it shows its total without a pace judgement.
pub fn day(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar, date: NaiveDate) -> Result<TodayView> {
    let today = now.with_timezone(&manila()).date_naive();
    if date >= today {
        return today_fn(conn, now, cal);
    }
    let at = manila_to_unix(date, 23, 59).and_then(|s| DateTime::<Utc>::from_timestamp(s, 0)).unwrap_or(now);
    let mut v = today_fn(conn, at, cal)?;
    let spent = spent_between(conn, day_bounds(date).0, day_bounds(date).1)?;
    v.title = if Some(date) == today.pred_opt() { "Yesterday".into() } else { date.format("%A").to_string() };
    v.next_date = Some(date_str(date + Duration::days(1)));
    v.status = Status::Learn.into();
    v.over_text = if spent.get() == 0 { "No spending".into() } else { "Day total".into() };
    v.budget_bp = 0;
    if v.pickup_prompt.as_deref() == Some("ask") {
        v.pickup_prompt = None;
    }
    Ok(v)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardRow {
    pub id: i64,
    pub name: String,
    pub digits: String,
    pub balance: String,
    pub limit_line: String,
    pub util_bp: i64,
    pub util_status: StatusView,
    pub due_line: String,
    /// "Dec 30" and "12 days"; empty without a statement.
    pub due_short: String,
    pub due_in: String,
    pub statement_line: String,
    pub last_status: StatusView,
    pub last_word: String,
    pub minimum: String,
    /// "If you pay…" options, each with its outcome sentence from Rust.
    pub options: Vec<PayOption>,
    /// Installment plans on this card (§4B.1: product loans linked to the card).
    pub installments: Vec<CardInstallment>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardInstallment {
    pub mono: String,
    pub name: String,
    pub sub: String,
    pub amount: String,
}

fn card_installments(conn: &Connection, card: i64) -> Result<Vec<CardInstallment>> {
    let mut st = conn.prepare(
        "SELECT l.id, COALESCE(NULLIF(l.purpose, ''), l.lender), l.installment_amount, l.term_count, l.monthly_rate_bp, l.frequency
         FROM loans l WHERE l.card_account_id = ?1 AND l.status = 'active' ORDER BY l.id",
    )?;
    let rows = st
        .query_map([card], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?, r.get::<_, Option<i64>>(4)?, r.get::<_, String>(5)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut out = Vec::new();
    for (id, name, inst, term, rate, freq) in rows {
        let left = budget_core::loans::payments_left(crate::repo::loan_balance(conn, id)?, Centavos(inst));
        let rate_txt = match rate {
            Some(0) | None => "No add-on".to_string(),
            Some(bp) => format!("{}% add-on", bp as f64 / 100.0),
        };
        out.push(CardInstallment {
            mono: name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default(),
            name: format!("{name} · {term} months"),
            sub: format!("{rate_txt} · {left} payment{} left", if left == 1 { "" } else { "s" }),
            amount: format!("{}/{}", peso(Centavos(inst)), if freq == "semi_monthly" { "cutoff" } else { "mo" }),
        });
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PayOption {
    pub label: String,
    pub name: String,
    pub outcome: String,
    /// Paying this every month with no new charges (§4B.4).
    pub time_text: String,
    pub interest_text: String,
    /// Balance at the start of each of the next 37 months, in bp of today's balance (drawing).
    pub path_bp: Vec<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardsView {
    pub total_owed: String,
    pub util_bp: i64,
    pub util_text: String,
    pub util_status: StatusView,
    /// "48% of ₱80,000 limit used".
    pub limit_text: String,
    /// "Interest 2026" and its amount, once any is logged.
    pub interest_label: String,
    pub interest: Option<String>,
    /// How many cards ended their last statement each way.
    pub counts: Vec<CardCount>,
    /// Every debt, dearest first (Level 4 order).
    pub ranks: Vec<crate::reports::RankRow>,
    pub cards: Vec<CardRow>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardCount {
    pub text: String,
    pub status: StatusView,
}

pub fn cards(conn: &Connection, now: DateTime<Utc>) -> Result<CardsView> {
    use budget_core::cards::{minimum_due, next_month_interest};
    let today = now.with_timezone(&manila()).date_naive();
    let mut st = conn.prepare(
        "SELECT c.account_id, a.name, COALESCE(c.last_digits, ''), c.credit_limit, c.monthly_rate_bp, COALESCE(c.min_due_pct_bp, 300), COALESCE(c.min_due_floor, 50000),
                s.statement_date, s.due_date, s.statement_balance, s.minimum_due,
                (SELECT status FROM card_statements p WHERE p.account_id = c.account_id AND p.status <> 'open' ORDER BY p.statement_date DESC LIMIT 1)
         FROM credit_cards c JOIN accounts a ON a.id = c.account_id
         LEFT JOIN card_statements s ON s.id = (SELECT id FROM card_statements x WHERE x.account_id = c.account_id ORDER BY x.statement_date DESC LIMIT 1)
         WHERE a.active = 1 ORDER BY c.account_id",
    )?;
    let raw = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?, r.get::<_, i64>(6)?, r.get::<_, Option<String>>(7)?, r.get::<_, Option<String>>(8)?,
                r.get::<_, Option<i64>>(9)?, r.get::<_, Option<i64>>(10)?, r.get::<_, Option<String>>(11)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let util = |bal: Centavos, lim: Centavos| -> (i64, Status) {
        let bp = share_bp(bal, lim);
        (bp, if bp <= 3_000 { Status::Ok } else if bp <= 7_000 { Status::Watch } else { Status::Over })
    };
    let (mut total_bal, mut total_lim) = (Centavos::ZERO, Centavos::ZERO);
    let mut rows = Vec::new();
    for (id, name, digits, limit, rate, min_pct, min_floor, stmt, due, bal, min, last) in raw {
        let bal = Centavos(bal.unwrap_or(0));
        let lim = Centavos(limit);
        total_bal += bal;
        total_lim += lim;
        let (ubp, ust) = util(bal, lim);
        let minimum = min.map(Centavos).unwrap_or_else(|| minimum_due(bal, min_pct, Centavos(min_floor)));
        let due_d = due.as_deref().map(parse_date).transpose()?;
        let due_line = match (stmt.as_deref(), due_d) {
            (Some(sd), Some(dd)) => {
                let days = (dd - today).num_days();
                let when = if days > 1 { format!("in {days} days") } else if days == 1 { "tomorrow".into() } else if days == 0 { "today".into() } else { "past due".into() };
                format!("Statement {} · due {} ({when})", md(parse_date(sd)?), md(dd))
            }
            _ => "No statement yet".into(),
        };
        let due_in = match due_d.map(|d| (d - today).num_days()) {
            Some(n) if n > 1 => format!("{n} days"),
            Some(1) => "1 day".into(),
            Some(0) => "Today".into(),
            Some(_) => "Past due".into(),
            None => String::new(),
        };
        let statement_line = match stmt.as_deref() {
            Some(sd) => format!("Statement {}", md(parse_date(sd)?)),
            None => "No statement yet".into(),
        };
        let (last_status, last_word) = match last.as_deref() {
            Some("paid_in_full") => (Status::Win, "Paid in full"),
            Some("revolving") => (Status::Watch, "Revolving"),
            Some("late") => (Status::Act, "Late"),
            _ => (Status::Learn, "First statement"),
        };
        let due_txt = due_d.map(md).unwrap_or_default();
        let mut options = Vec::new();
        let dur = |m: Option<u32>| match m {
            None => "Never, at this rate".to_string(),
            Some(m) if m <= 1 => "This month".into(),
            Some(m) if m < 24 => format!("{m} months"),
            Some(m) => {
                let tenths = (m as i64 * 10 + 6) / 12;
                if tenths % 10 == 0 { format!("{} years", tenths / 10) } else { format!("{}.{} years", tenths / 10, tenths % 10) }
            }
        };
        let to_bp = |c: Centavos| if bal.get() > 0 { (c.get() as i128 * 10_000 / bal.get() as i128) as i64 } else { 0 };
        for (label, name, pay) in [
            ("Minimum", "Minimum only".to_string(), None),
            ("₱2,000", "₱2,000 a month".to_string(), Some(Centavos::from_pesos(2_000))),
            ("₱5,000", "₱5,000 a month".to_string(), Some(Centavos::from_pesos(5_000))),
            ("Full", "Full balance".to_string(), Some(bal)),
        ] {
            let sim = match pay {
                None => budget_core::cards::simulate(bal, rate, |b| minimum_due(b, min_pct, Centavos(min_floor)), 1_200, 37),
                Some(p) => budget_core::cards::simulate(bal, rate, |_| p, 1_200, 37),
            };
            let pay = pay.unwrap_or(minimum);
            let (rest, interest) = next_month_interest(bal, pay, rate);
            let outcome = if rest.get() == 0 {
                format!("Paid in full by {due_txt}: no interest, and your credit record stays clean.")
            } else {
                format!(
                    "Paying {} by {due_txt} leaves {} revolving: about {} interest on the next statement.{}",
                    peso(pay.min(bal)), peso(rest), peso(interest),
                    if pay < minimum { format!(" Pay at least {} to avoid a late fee.", peso(minimum)) } else { String::new() }
                )
            };
            options.push(PayOption {
                label: label.into(),
                name,
                outcome,
                time_text: dur(sim.months),
                interest_text: peso(sim.interest),
                path_bp: sim.path.iter().map(|c| to_bp(*c)).collect(),
            });
        }
        rows.push(CardRow {
            id,
            name,
            digits: if digits.is_empty() { String::new() } else { format!("•• {digits}") },
            balance: peso(bal),
            limit_line: format!("{}% of {} used", (ubp + 50) / 100, peso(lim)),
            util_bp: ubp,
            util_status: ust.into(),
            due_line,
            due_short: due_txt.clone(),
            due_in,
            statement_line,
            last_status: last_status.into(),
            last_word: last_word.into(),
            minimum: peso(minimum),
            options,
            installments: card_installments(conn, id)?,
        });
    }
    let (ubp, ust) = util(total_bal, total_lim);
    let mut counts: Vec<(i64, Status, &str)> = vec![(0, Status::Act, "late"), (0, Status::Watch, "revolving"), (0, Status::Win, "paid in full")];
    for c in &mut counts {
        c.0 = rows.iter().filter(|r: &&CardRow| r.last_word.eq_ignore_ascii_case(c.2)).count() as i64;
    }
    let interest = crate::reports::card_interest_this_year(conn, today)?;
    Ok(CardsView {
        limit_text: format!("{}% of {} limit used", (ubp + 50) / 100, peso(total_lim)),
        interest_label: format!("Interest {}", today.year()),
        interest: (interest.get() > 0).then(|| peso(interest)),
        counts: counts.into_iter().filter(|c| c.0 > 0).map(|(n, s, w)| CardCount { text: format!("{n} {w}"), status: s.into() }).collect(),
        ranks: crate::reports::costliest_first(conn)?,
        total_owed: peso(total_bal),
        util_bp: ubp,
        util_text: format!("{}% used", (ubp + 50) / 100),
        util_status: if rows.is_empty() { Status::Learn.into() } else { ust.into() },
        cards: rows,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TxRow {
    pub id: i64,
    /// Plain expenses can be edited here (not installments or order payments).
    pub editable: bool,
    /// A paid online order that can still be refunded.
    pub refund_order_id: Option<i64>,
    pub category_id: Option<i64>,
    pub account_id: i64,
    pub amount_text: String,
    pub note: String,
    pub time: String,
    pub name: String,
    pub sub: String,
    pub amount: String,
    /// "out" for spending, "in" for income, "move" for transfers (display only).
    pub flow: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TxDay {
    pub label: String,
    pub total: String,
    pub rows: Vec<TxRow>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransactionsView {
    pub groups: Vec<Choice>,
    pub accounts: Vec<Choice>,
    /// COD parcels not yet delivered (§4A.5): counted when they arrive.
    pub pending_cod: Vec<CodRow>,
    pub days: Vec<TxDay>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodRow {
    pub id: i64,
    pub label: String,
    pub amount: String,
}

fn pending_cod_rows(conn: &Connection) -> Result<Vec<CodRow>> {
    let mut st = conn.prepare(
        "SELECT o.id, p.name, (SELECT description FROM order_items i WHERE i.order_id = o.id ORDER BY i.id LIMIT 1), o.amount_paid
         FROM online_orders o JOIN platforms p ON p.id = o.platform_id
         WHERE o.payment_method = 'cod' AND o.status IN ('ordered','shipped') ORDER BY o.ordered_at",
    )?;
    let rows = st
        .query_map([], |r| {
            let desc: Option<String> = r.get(2)?;
            let platform: String = r.get(1)?;
            Ok(CodRow {
                id: r.get(0)?,
                label: match desc.filter(|d| d != "Order") { Some(d) => format!("{platform} · {d}"), None => format!("{platform} order") },
                amount: peso(Centavos(r.get(3)?)),
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Transactions, newest first, grouped by Manila day. `group` filters by category group key.
#[derive(Debug, Clone, Default)]
pub struct TxFilter<'a> {
    /// Category group key.
    pub group: Option<&'a str>,
    pub account: Option<i64>,
    /// Only the last N Manila days (today included).
    pub days: Option<i64>,
}

pub fn transactions(conn: &Connection, now: DateTime<Utc>, group: Option<&str>, limit: i64) -> Result<TransactionsView> {
    transactions_filtered(conn, now, &TxFilter { group, ..Default::default() }, limit)
}

pub fn transactions_filtered(conn: &Connection, now: DateTime<Utc>, f: &TxFilter<'_>, limit: i64) -> Result<TransactionsView> {
    let group = f.group;
    let today = now.with_timezone(&manila()).date_naive();
    let mut gs = conn.prepare("SELECT id, key, name FROM category_groups ORDER BY sort")?;
    let groups = gs
        .query_map([], |r| Ok(Choice { id: r.get(0)?, label: r.get(2)? }))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let since = f.days.and_then(|n| manila_to_unix(today - Duration::days(n.max(1) - 1), 0, 0)).unwrap_or(i64::MIN);
    let mut accts = conn.prepare("SELECT id, name FROM accounts WHERE active = 1 ORDER BY type = 'credit', id")?;
    let accounts = accts
        .query_map([], |r| Ok(Choice { id: r.get(0)?, label: r.get(1)? }))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut st = conn.prepare(
        "SELECT t.id, t.occurred_at, t.type, t.amount, t.my_share_amount, t.share_mode, t.source, t.merchant, c.name, a.name, ta.name, l.purpose, l.lender,
                t.category_id, t.account_id, t.note, t.loan_id IS NULL AND t.online_order_id IS NULL,
                (SELECT o.id FROM online_orders o WHERE o.id = t.online_order_id AND t.type = 'expense' AND o.payment_method <> 'bnpl' AND o.status NOT IN ('refunded','cancelled'))
         FROM transactions t
         LEFT JOIN categories c ON c.id = t.category_id LEFT JOIN category_groups g ON g.id = c.group_id
         JOIN accounts a ON a.id = t.account_id LEFT JOIN accounts ta ON ta.id = t.to_account_id
         LEFT JOIN loans l ON l.id = t.loan_id
         WHERE (?1 IS NULL OR g.key = ?1) AND (?3 IS NULL OR t.account_id = ?3 OR t.to_account_id = ?3) AND t.occurred_at >= ?4
         ORDER BY t.occurred_at DESC, t.id DESC LIMIT ?2",
    )?;
    let rows = st
        .query_map(params![group, limit, f.account, since], |r| {
            Ok((
                (r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?,
                r.get::<_, String>(5)?, r.get::<_, String>(6)?, r.get::<_, Option<String>>(7)?, r.get::<_, Option<String>>(8)?,
                r.get::<_, String>(9)?, r.get::<_, Option<String>>(10)?, r.get::<_, Option<String>>(11)?, r.get::<_, Option<String>>(12)?),
                (r.get::<_, Option<i64>>(13)?, r.get::<_, i64>(14)?, r.get::<_, Option<String>>(15)?, r.get::<_, bool>(16)?, r.get::<_, Option<i64>>(17)?),
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut days: Vec<(NaiveDate, Centavos, Vec<TxRow>)> = Vec::new();
    for ((id, ts, ty, amount, mine, share, source, merchant, cat, acct, to_acct, lpurpose, llender), (cat_id, acct_id, note, plain, refund_id)) in rows {
        let Some(dt) = DateTime::<Utc>::from_timestamp(ts, 0) else { continue };
        let local = dt.with_timezone(&manila());
        let d = local.date_naive();
        let (name, flow, shown) = match ty.as_str() {
            "income" => (merchant.clone().unwrap_or_else(|| "Income".into()), "in", Centavos(amount)),
            "transfer" => (format!("{acct} → {}", to_acct.clone().unwrap_or_default()), "move", Centavos(amount)),
            _ => {
                let base = match (&lpurpose, &llender) {
                    (Some(p), Some(lnd)) => format!("{p} · {lnd}"),
                    _ => short_category(cat.as_deref().unwrap_or("Expense")),
                };
                let name = match &merchant { Some(m) if Some(m) != cat.as_ref() => format!("{base} · {m}"), _ => base };
                (name, "out", Centavos(mine))
            }
        };
        let mut sub = vec![acct.clone()];
        if share == "split" { sub.push(format!("split · total {}", peso(Centavos(amount)))) }
        if share == "partner" { sub.push("hers".into()) }
        if source == "auto" { sub.push("auto-logged".into()) }
        if ty == "expense" && mine < amount && share == "mine" { sub.push(format!("refunded {}", peso(Centavos(amount - mine)))) }
        if lpurpose.is_some() { sub.push("installment".into()) }
        let row = TxRow {
            id,
            editable: ty == "expense" && plain,
            refund_order_id: refund_id,
            category_id: cat_id,
            account_id: acct_id,
            // Fills the edit form: exact, or saving an edited note would round the amount.
            amount_text: Centavos(amount).format_peso(),
            note: note.unwrap_or_default(),
            time: local.format("%-I:%M %p").to_string(),
            name,
            sub: sub.join(" · "),
            amount: if flow == "in" { format!("+{}", peso(shown)) } else { peso(shown) },
            flow,
        };
        let spend = if flow == "out" && lpurpose.is_none() { shown } else { Centavos::ZERO };
        match days.last_mut() {
            Some((day, total, rs)) if *day == d => {
                *total += spend;
                rs.push(row);
            }
            _ => days.push((d, spend, vec![row])),
        }
    }
    Ok(TransactionsView {
        groups,
        accounts,
        pending_cod: pending_cod_rows(conn)?,
        days: days
            .into_iter()
            .map(|(d, total, rows)| TxDay {
                label: if d == today { "Today".into() } else if Some(d) == today.pred_opt() { "Yesterday".into() } else { d.format("%a, %-d %b").to_string() },
                total: if total.get() == 0 { "No spending".into() } else { format!("{} spent", peso(total)) },
                rows,
            })
            .collect(),
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanLine {
    pub label: String,
    pub sub: String,
    pub amount: String,
    pub status: StatusView,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaydayPlan {
    pub title: String,
    pub pay_text: String,
    pub lines: Vec<PlanLine>,
    pub unassigned: String,
    pub coach: String,
}

/// The payday plan (§5.2, §9B.1) for a received pay event: dues matched to this pay, the
/// goal transfer first, then needs and wants until the next pay from the measured baseline.
/// The app never moves money: this is what to set aside and transfer by hand.
pub fn payday_plan(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar, event_id: i64) -> Result<PaydayPlan> {
    use budget_core::allocation::{assign_rest, plan};
    let (sched, ty, amount, name): (Option<i64>, String, i64, String) = conn.query_row(
        "SELECT e.schedule_id, e.type, COALESCE(e.actual_amount, e.expected_amount, 0), COALESCE(s.name, e.type)
         FROM income_events e LEFT JOIN income_schedules s ON s.id = e.schedule_id WHERE e.id = ?1",
        [event_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let pay = Centavos(amount);
    let name = {
        let mut c = name.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    };
    let cx = context(conn, now, cal)?;
    let today = cx.today;
    let days = cx.period.map(|p| p.days_left(today)).unwrap_or(15).clamp(1, 31);
    let (base, _) = crate::goals::baseline_split(conn, today)?;
    let base_amt = |label: &str| base.iter().find(|l| l.label == label).map(|l| l.bp).unwrap_or(0);
    let goal: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT g.name, a.name FROM goals g LEFT JOIN accounts a ON a.id = g.account_id WHERE g.status = 'active' ORDER BY g.id LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    let saved_bp = base_amt("Saved");
    let target_bp = budget_core::ladder::next_savings_target_bp(saved_bp, true, 2_000);

    if ty != "payroll" {
        // Windfalls go up the ladder: at least half to the current goal (§5.4).
        let (g, _) = budget_core::ladder::split_windfall(pay, 5_000);
        // Shown in whole pesos, so round the goal's half up to the peso.
        let g = Centavos((g.get() + 99) / 100 * 100).min(pay);
        let free = pay - g;
        let goal_name = goal.as_ref().map(|(n, _)| n.clone()).unwrap_or_else(|| "Savings".into());
        return Ok(PaydayPlan {
            title: format!("{name} plan"),
            pay_text: peso(pay),
            lines: vec![
                PlanLine { label: goal_name, sub: "Half of every windfall goes up the ladder".into(), amount: peso(g), status: Status::Win.into() },
                PlanLine { label: "Free to use".into(), sub: "Not part of the base budget".into(), amount: peso(free), status: Status::Ok.into() },
            ],
            unassigned: peso(Centavos::ZERO),
            coach: format!("Move {} to {} today, before it blends into spending.", peso(g), goal.and_then(|(_, a)| a).unwrap_or_else(|| "savings".into())),
        });
    }

    let dues: Vec<RawDue> = upcoming_dues(conn, today, today + Duration::days(days))?
        .into_iter()
        .filter(|d| sched.is_some() && d.schedule == sched)
        .collect();
    let bills: Centavos = dues.iter().map(|d| d.amount).sum();
    let goal_amt = if goal.is_some() { budget_core::money::percent_bp(pay, target_bp) } else { Centavos::ZERO };
    // Needs and wants until the next pay: the last 30 days' level, scaled to the days left.
    let take30 = |bp: i64| budget_core::money::percent_bp(pay, bp) ;
    let scale = |c: Centavos| Centavos((c.get() as i128 * days as i128 * 2 / 30) as i64);
    let needs = scale(take30(base_amt("Needs")));
    let wants = scale(take30(base_amt("Wants")));
    let pl = assign_rest(plan(pay, bills, goal_amt, needs, wants), [1, 1, 0]);
    let mut lines = vec![PlanLine {
        label: "Bills and dues".into(),
        sub: if dues.is_empty() { "Nothing matched to this pay".into() } else { dues.iter().map(|d| d.name.clone()).collect::<Vec<_>>().join(", ") },
        amount: peso(pl.bills),
        status: if pl.short.get() > 0 { Status::Act.into() } else { Status::Set.into() },
    }];
    if let Some((gname, acct)) = &goal {
        lines.push(PlanLine {
            label: gname.clone(),
            sub: format!("Pay yourself first · to {}", acct.clone().unwrap_or_else(|| "savings".into())),
            amount: peso(pl.goal),
            status: Status::Win.into(),
        });
    }
    lines.push(PlanLine { label: "Needs".into(), sub: format!("Groceries, fuel, bills for {days} days"), amount: peso(pl.needs), status: Status::Ok.into() });
    lines.push(PlanLine { label: "Wants".into(), sub: "Outings, snacks, shopping".into(), amount: peso(pl.wants), status: Status::Ok.into() });
    let coach = if pl.short.get() > 0 {
        format!("This pay is {} short of the dues matched to it. Pay those first and move one due to the next payroll.", peso(pl.short))
    } else if goal.is_some() {
        format!("Move {} to {} first, then the rest is yours for {days} days.", peso(pl.goal), goal.as_ref().and_then(|(_, a)| a.clone()).unwrap_or_else(|| "savings".into()))
    } else {
        "Bills first, then needs. Savings start once your numbers are known (Level 0).".into()
    };
    Ok(PaydayPlan { title: format!("{name} plan"), pay_text: peso(pay), lines, unassigned: peso(pl.unassigned), coach })
}

fn pay_prompt(conn: &Connection, today: NaiveDate) -> Result<Option<PayPrompt>> {
    let row: Option<(i64, String, String, i64, String, i64)> = conn
        .query_row(
            "SELECT e.id, COALESCE(s.name, e.type), e.expected_date, COALESCE(e.expected_amount, 0), e.status, s.window_start_day
             FROM income_events e JOIN income_schedules s ON s.id = e.schedule_id
             WHERE e.actual_date IS NULL AND e.status IN ('expected','delayed') AND e.expected_date <= ?1
             ORDER BY e.expected_date LIMIT 1",
            [date_str(today + Duration::days(3))],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .ok();
    let Some((id, name, exp, amount, status, start_day)) = row else { return Ok(None) };
    let exp = parse_date(&exp)?;
    // Show it from the window's first day (or the expected date, if earlier after a weekend move).
    let opens = clamp_day(exp.year(), exp.month(), start_day as u32).min(exp);
    if today < opens {
        return Ok(None);
    }
    let delayed = status == "delayed";
    Ok(Some(PayPrompt {
        event_id: id,
        title: if delayed { format!("{name} is late (expected {})", md(exp)) } else { format!("{name} expected {}", if exp == today { "today".to_string() } else { md(exp) }) },
        amount_text: peso(Centavos(amount)),
        amount_input: Centavos(amount).format_peso().replace(['₱', ','], ""),
        status: if delayed { Status::Watch.into() } else { Status::Set.into() },
    }))
}

pub(crate) trait MaxOk {
    fn max_ok(self) -> Status;
}

impl MaxOk for Status {
    /// Today's card shows "On track" rather than "Ahead" while the day is still running.
    fn max_ok(self) -> Status {
        if self == Status::Win { Status::Ok } else { self }
    }
}

pub(crate) fn short_category(name: &str) -> String {
    match name {
        "Motorcycle fuel" => "Fuel".into(),
        "Everyday meals" => "Meal".into(),
        "Snacks & merienda" => "Merienda".into(),
        "Restaurants / dates" => "Restaurant".into(),
        "Coffee & milk tea" => "Coffee".into(),
        "Parking / tolls" => "Parking".into(),
        "Cinema / movies" => "Cinema".into(),
        other => other.split(" / ").next().unwrap_or(other).to_string(),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DonutPart {
    pub name: String,
    pub pct: i64,
    pub pct_text: String,
    pub amount: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InsightsView {
    /// The group shares against the current level's targets (§5.3); empty at Level 0.
    pub targets_title: String,
    pub targets: Vec<TargetRow>,
    /// The month's days coloured by their own status (§6A.3), Monday first; blanks pad the week.
    pub heat_title: String,
    pub heat: Vec<HeatCell>,
    /// Learned budgets by pace (§6A.3 bullet bars), for the pay period or month.
    pub bullets: Vec<BulletRow>,
    pub pace_note: String,
    pub range_text: String,
    pub total_text: String,
    pub parts: Vec<DonutPart>,
    /// Status colours need learned targets (M3): until then the donut is drawn as Learning.
    pub status: StatusView,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BulletRow {
    pub name: String,
    pub spent: String,
    pub budget: String,
    pub status: StatusView,
    /// Fill, tick (usual by now), budget end and the ok/watch zone edges, in bp of the scale.
    pub fill_bp: i64,
    pub tick_bp: i64,
    pub end_bp: i64,
    pub watch_bp: i64,
    pub over_bp: i64,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetRow {
    pub name: String,
    pub value_text: String,
    pub goal_text: String,
    pub status: StatusView,
    /// Bar fill and target mark on a 0–70% scale, in bp of the bar.
    pub fill_bp: i64,
    pub mark_bp: i64,
}

fn target_rows(conn: &Connection, today: NaiveDate) -> Result<Vec<TargetRow>> {
    let Some(base) = crate::goals::baseline_shares(conn, today)? else { return Ok(Vec::new()) };
    let level = crate::goals::level(conn)?.clamp(0, 7) as u8;
    let t = budget_core::budget::level_targets(base, level);
    let a = crate::goals::current_shares(conn, today)?;
    let st = budget_core::budget::shares_status(a, t);
    let scale = |bp: i64| (bp.max(0) * 10_000 / 7_000).min(10_000);
    let pct = |bp: i64| format!("{}%", (bp + 50) / 100);
    Ok(vec![
        TargetRow { name: "Needs".into(), value_text: pct(a.needs), goal_text: format!("/ ≤ {}", pct(t.needs)), status: st[0].into(), fill_bp: scale(a.needs), mark_bp: scale(t.needs) },
        TargetRow { name: "Loans".into(), value_text: pct(a.loans), goal_text: "/ ≤ 20% healthy".into(), status: st[1].into(), fill_bp: scale(a.loans), mark_bp: scale(t.loans) },
        TargetRow { name: "Wants".into(), value_text: pct(a.wants), goal_text: format!("/ ≤ {}", pct(t.wants)), status: st[2].into(), fill_bp: scale(a.wants), mark_bp: scale(t.wants) },
        TargetRow { name: "Savings".into(), value_text: pct(a.saved), goal_text: format!("/ ≥ {}", pct(t.saved)), status: st[3].into(), fill_bp: scale(a.saved), mark_bp: scale(t.saved) },
    ])
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeatCell {
    /// Day of month, 0 for a padding cell.
    pub day: u32,
    /// None for padding, future days, or days before anything was logged.
    pub status: Option<StatusView>,
    pub today: bool,
    pub tip: String,
}

/// Each day of `today`'s month against that weekday's usual (the average of the 8 weeks
/// before the month; the overall daily average where a weekday has no history). No-spend
/// days are wins (★). Learning (grey) until 30 days are logged.
fn heatmap(conn: &Connection, today: NaiveDate) -> Result<Vec<HeatCell>> {
    let first = clamp_day(today.year(), today.month(), 1);
    let last = clamp_day(today.year(), today.month(), 31);
    let hist_from = first - Duration::days(56);
    let hist = crate::repo::daily_spending(conn, manila_to_unix(hist_from, 0, 0).unwrap_or(0), manila_to_unix(first, 0, 0).unwrap_or(0))?;
    let mut by_wd = [(0i64, 0i64); 7];
    let mut d = hist_from;
    while d < first {
        let w = d.weekday().num_days_from_monday() as usize;
        by_wd[w].0 += hist.get(&d).map(|c| c.get()).unwrap_or(0);
        by_wd[w].1 += 1;
        d += Duration::days(1);
    }
    let overall: i64 = by_wd.iter().map(|x| x.0).sum::<i64>() / 56;
    let usual = |w: usize| if by_wd[w].0 > 0 { by_wd[w].0 / by_wd[w].1.max(1) } else { overall };
    let month = crate::repo::daily_spending(conn, manila_to_unix(first, 0, 0).unwrap_or(0), manila_to_unix(today + Duration::days(1), 0, 0).unwrap_or(i64::MAX))?;
    let learned = crate::goals::days_logged(conn)? >= crate::goals::LEVEL0_DAYS;
    let first_logged: Option<i64> = conn.query_row("SELECT MIN(occurred_at) FROM transactions", [], |r| r.get(0))?;
    let first_day = first_logged.and_then(local_date_unix);
    let mut cells: Vec<HeatCell> = (0..first.weekday().num_days_from_monday()).map(|_| HeatCell { day: 0, status: None, today: false, tip: String::new() }).collect();
    let mut d = first;
    while d <= last {
        let spent = month.get(&d).copied().unwrap_or(Centavos::ZERO);
        let budget = Centavos(usual(d.weekday().num_days_from_monday() as usize));
        let status = if d > today || first_day.is_none_or(|f| d < f) {
            None
        } else if !learned {
            Some(Status::Learn)
        } else if spent.get() == 0 {
            Some(Status::Win)
        } else {
            Some(pace_status(spent, budget.max(Centavos(1))))
        };
        cells.push(HeatCell {
            day: d.day(),
            today: d == today,
            tip: match status {
                Some(st) => format!("{}: {} of {} · {}", d.format("%b %-d"), peso(spent), peso(budget), st.word()),
                None => d.format("%b %-d").to_string(),
            },
            status: status.map(Into::into),
        });
        d += Duration::days(1);
    }
    while cells.len() % 7 != 0 {
        cells.push(HeatCell { day: 0, status: None, today: false, tip: String::new() });
    }
    Ok(cells)
}

/// Budgets learned per category (§9B.1): the last 60 days before this range, spread per
/// day and scaled to the range. Shown for the six biggest everyday categories once 30 days
/// are logged; Learning until then.
fn bullets(conn: &Connection, today: NaiveDate, start: NaiveDate, end_excl: NaiveDate, elapsed_permille: i64, profile: Option<&budget_core::pace::PaceProfile>) -> Result<Vec<BulletRow>> {
    let hist_from = manila_to_unix(start - Duration::days(60), 0, 0).unwrap_or(0);
    let hist_to = manila_to_unix(start, 0, 0).unwrap_or(0);
    let from = hist_to;
    let to = manila_to_unix(today + Duration::days(1), 0, 0).unwrap_or(i64::MAX);
    let range_days = (end_excl - start).num_days().max(1);
    let mut st = conn.prepare(
        "SELECT c.id, c.name,
                COALESCE(SUM(CASE WHEN t.occurred_at >= ?1 AND t.occurred_at < ?2 THEN t.my_share_amount END), 0),
                COALESCE(SUM(CASE WHEN t.occurred_at >= ?3 AND t.occurred_at < ?4 THEN t.my_share_amount END), 0)
         FROM transactions t JOIN categories c ON c.id = t.category_id JOIN category_groups g ON g.id = c.group_id
         WHERE t.type = 'expense' AND t.loan_id IS NULL AND g.key NOT IN ('cash_loans','product_loans','savings')
           AND t.occurred_at >= ?1 AND t.occurred_at < ?4
         GROUP BY c.id ORDER BY 3 DESC LIMIT 6",
    )?;
    let rows = st
        .query_map(params![hist_from, hist_to, from, to], |r| Ok((r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let learned = crate::goals::days_logged(conn)? >= crate::goals::LEVEL0_DAYS;
    let mut out = Vec::new();
    for (name, hist, spent) in rows {
        if hist <= 0 {
            continue;
        }
        let budget = Centavos((hist as i128 * range_days as i128 / 60) as i64).max(Centavos(100));
        let spent = Centavos(spent);
        let share = profile.map(|p| budget_core::pace::expected_share_bp(&p.cum_bp, elapsed_permille)).unwrap_or(elapsed_permille * 10);
        let usual = budget_core::money::percent_bp(budget, share);
        let status = if learned { pace_status(spent, usual.max(Centavos(1))) } else { Status::Learn };
        let scale = Centavos((budget.get().max(spent.get()) as i128 * 106 / 100) as i64).max(Centavos(1));
        let note = match status {
            Status::Learn => "Still learning your usual here.".to_string(),
            Status::Over if spent > budget => format!("{} past the budget.", peso(spent - budget)),
            Status::Over => format!("{} ahead of your usual pace.", peso(spent - usual)),
            Status::Watch => format!("{} over your usual by today. {} left.", peso(spent - usual), peso(budget - spent)),
            Status::Win => format!("{} under your usual. {} left.", peso(usual - spent), peso(budget - spent)),
            _ => format!("Right on your usual pace. {} left.", peso((budget - spent).max(Centavos::ZERO))),
        };
        out.push(BulletRow {
            name: short_category(&name),
            spent: peso(spent),
            budget: peso(budget),
            status: status.into(),
            fill_bp: share_bp(spent, scale),
            tick_bp: share_bp(usual, scale),
            end_bp: share_bp(budget, scale),
            watch_bp: share_bp(usual, scale),
            over_bp: share_bp(budget_core::money::percent_bp(usual, 11_500), scale),
            note,
        });
    }
    Ok(out)
}

/// "Where it went" (§6 Insights, Dashboard month donut): outflow by group for the pay
/// period, the month or the year. Card payments are left out (the purchases already count).
pub fn insights(conn: &Connection, now: DateTime<Utc>, cal: &BankCalendar, range: &str) -> Result<InsightsView> {
    let cx = context(conn, now, cal)?;
    let today = cx.today;
    let start = match range {
        "period" => cx.period.map(|p| p.start).unwrap_or_else(|| clamp_day(today.year(), today.month(), 1)),
        "year" => NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap_or(today),
        _ => clamp_day(today.year(), today.month(), 1),
    };
    let from = manila_to_unix(start, 0, 0).unwrap_or(0);
    let to = manila_to_unix(today + Duration::days(1), 0, 0).unwrap_or(i64::MAX);
    let sum = |sql: &str| -> Result<Centavos> { Ok(Centavos(conn.query_row(sql, params![from, to], |r| r.get::<_, i64>(0))?)) };
    const BASE: &str = "FROM transactions t LEFT JOIN categories c ON c.id = t.category_id LEFT JOIN category_groups g ON g.id = c.group_id
         LEFT JOIN loans l ON l.id = t.loan_id WHERE t.type = 'expense' AND t.occurred_at >= ?1 AND t.occurred_at < ?2";
    let needs = sum(&format!("SELECT COALESCE(SUM(t.my_share_amount), 0) {BASE} AND t.loan_id IS NULL AND COALESCE(g.key, '') NOT IN ('motorcycle','cash_loans','product_loans') AND COALESCE(c.kind, 'need') <> 'want'"))?;
    let moto = sum(&format!("SELECT COALESCE(SUM(t.my_share_amount), 0) {BASE} AND t.loan_id IS NULL AND g.key = 'motorcycle'"))?;
    let wants = sum(&format!("SELECT COALESCE(SUM(t.my_share_amount), 0) {BASE} AND t.loan_id IS NULL AND COALESCE(g.key, '') NOT IN ('motorcycle','cash_loans','product_loans') AND c.kind = 'want'"))?;
    let cash_loans = sum(&format!("SELECT COALESCE(SUM(t.my_share_amount), 0) {BASE} AND ((t.loan_id IS NOT NULL AND l.type = 'cash') OR (t.loan_id IS NULL AND g.key = 'cash_loans'))"))?;
    let product_loans = sum(&format!("SELECT COALESCE(SUM(t.my_share_amount), 0) {BASE} AND ((t.loan_id IS NOT NULL AND l.type <> 'cash') OR (t.loan_id IS NULL AND g.key = 'product_loans'))"))?;
    let savings = Centavos(conn.query_row(
        "SELECT COALESCE(SUM(t.amount), 0) FROM transactions t JOIN accounts a ON a.id = t.to_account_id
         WHERE t.type = 'transfer' AND a.type <> 'credit' AND a.purpose IN ('emergency','sinking','goal') AND t.occurred_at >= ?1 AND t.occurred_at < ?2",
        params![from, to],
        |r| r.get(0),
    )?);
    let end_excl = match range {
        "period" => cx.period.map(|p| p.end + Duration::days(1)).unwrap_or(today + Duration::days(1)),
        "year" => NaiveDate::from_ymd_opt(today.year() + 1, 1, 1).unwrap_or(today),
        _ => {
            let (y, m) = add_months(today.year(), today.month(), 1);
            clamp_day(y, m, 1)
        }
    };
    let local = now.with_timezone(&manila());
    let total_days = (end_excl - start).num_days().max(1);
    let elapsed_permille = (((today - start).num_days() * 1000 + ((local.hour() * 60 + local.minute()) as i64 * 1000 / 1440)) / total_days).clamp(0, 1000);
    let profile = if range == "period" { learned_profile(conn, start)? } else { None };
    let bullet_rows = if range == "year" { Vec::new() } else { bullets(conn, today, start, end_excl, elapsed_permille, profile.as_ref())? };
    let pace_note = if range == "year" {
        "Pace shows for a pay period or month".to_string()
    } else {
        format!("Day {} of {total_days}", (today - start).num_days() + 1)
    };
    let named = [("Needs", needs), ("Motorcycle", moto), ("Wants", wants), ("Cash loans", cash_loans), ("Product loans", product_loans), ("Savings", savings)];
    let amounts: Vec<Centavos> = named.iter().map(|(_, a)| *a).collect();
    let pcts = budget_core::money::whole_percents(&amounts);
    let total: Centavos = amounts.iter().copied().sum();
    let parts = named
        .iter()
        .zip(pcts)
        .filter(|((_, a), _)| a.get() > 0)
        .map(|((n, a), p)| DonutPart { name: (*n).into(), pct: p, pct_text: format!("{p}%"), amount: peso(*a) })
        .collect();
    Ok(InsightsView {
        targets_title: format!("Against Level {} targets", crate::goals::level(conn)?),
        targets: target_rows(conn, today)?,
        heat_title: format!("{}, day by day", today.format("%B")),
        heat: heatmap(conn, today)?,
        bullets: bullet_rows,
        pace_note,
        range_text: if range == "year" { today.year().to_string() } else { format!("{} – today", start.format("%b %-d")) },
        total_text: peso(total),
        parts,
        status: Status::Learn.into(),
        note: "… Still learning your targets: grey until the app knows your usual mix. Each slice gets its status colour once budgets are set.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::load_design_state;
    use crate::{Db, DbKey};

    fn design_today_date() -> NaiveDate {
        crate::fixtures::design_today()
    }

    fn at(h: u32, m: u32) -> DateTime<Utc> {
        let secs = manila_to_unix(NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(), h, m).unwrap();
        DateTime::<Utc>::from_timestamp(secs, 0).unwrap()
    }

    #[test]
    fn home_matches_the_design_state() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        load_design_state(&mut db).unwrap();
        let v = home(db.conn(), at(17, 45), &BankCalendar::default()).unwrap();
        assert!(v.has_data);
        assert_eq!(v.today_text, "₱735");
        assert_eq!(v.spent_text, "₱1,915");
        assert_eq!(v.set_aside_text, "₱4,499 bills set aside");
        assert_eq!(v.safe_text, "₱9,622");
        assert_eq!(v.period_label, "Dec 17 – Jan 1 · day 2 of 15");
        // No learned pace yet: the period is Learning, not judged against an even spread.
        assert_eq!(v.status.key, Status::Learn);
        assert_eq!(v.expected_label, "Even pace by now");
        assert_eq!(v.next_pay_text, "1st payroll in 14 days");
        assert_eq!(v.today_items[0].label, "Fuel · auto");
        assert_eq!(v.today_items[1].label, "Merienda · pickup");
        let names: Vec<&str> = v.dues.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["Laptop installment", "Home internet", "Phone installment", "RCBC Visa minimum"]);
        assert_eq!(v.dues[0].status.key, Status::Set);
        assert_eq!(v.dues[2].status.key, Status::Watch);
        assert_eq!(v.week.len(), 7);
        assert!(v.week[6].today);
        assert!(!v.chart_points.is_empty());
    }

    #[test]
    fn quick_add_and_preview() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        let ids = load_design_state(&mut db).unwrap();
        let now = at(18, 20);
        let q = quick_add(db.conn(), now).unwrap();
        assert_eq!(q.tag.as_ref().unwrap().key, "pickup_run");
        assert!(q.categories.iter().any(|c| c.label == "Fuel"));
        // ₱5 left today: ₱45 coffee would put the day over its allowance.
        let p = preview_spend(db.conn(), now, &BankCalendar::default(), "45", 10_000).unwrap();
        assert!(p.valid);
        assert_eq!(p.amount_text, "₱45");
        assert_eq!(p.status.key, Status::Watch);
        let p = preview_spend(db.conn(), now, &BankCalendar::default(), "", 10_000).unwrap();
        assert!(!p.valid);

        // Saving a split pickup-run snack adds my half to today and links it to the outing.
        let coffee = crate::repo::category_id(db.conn(), "coffee").unwrap();
        let ts = now.timestamp();
        crate::repo::add_quick_expense(db.conn_mut(), &crate::repo::QuickExpense {
            occurred_at: ts, amount_text: "90", category_id: coffee, account_id: ids.gcash,
            share: budget_core::share::ShareMode::HALF, note: None, tag_key: Some("pickup_run"), place: None, fuel: None, online: None,
        }).unwrap();
        let v = home(db.conn(), now, &BankCalendar::default()).unwrap();
        assert_eq!(v.today_text, "₱780");
        // ₱780 of a ₱740 allowance is within 115%: Watch on Home too, as in the preview.
        assert_eq!(v.today_status.key, Status::Watch);
        assert_eq!(q.accounts[0].label, "GCash");
        let n: i64 = db.conn().query_row("SELECT count(*) FROM transaction_tags", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
        assert!(crate::repo::add_quick_expense(db.conn_mut(), &crate::repo::QuickExpense {
            occurred_at: ts, amount_text: "0", category_id: coffee, account_id: ids.gcash,
            share: budget_core::share::ShareMode::Mine, note: None, tag_key: None, place: None, fuel: None, online: None,
        }).is_err());
    }

    #[test]
    fn loans_match_the_design() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        load_design_state(&mut db).unwrap();
        let v = loans(db.conn(), at(17, 45)).unwrap();
        assert_eq!(v.payments_line, "₱10,210 of ₱35,000");
        assert_eq!(v.burden_text, "29%");
        assert_eq!(v.burden_status.key, Status::Watch);
        assert_eq!(v.split_line, "Cash 18% · Product 11%");
        assert_eq!(v.loans[0].name, "Salary loan · Bank");
        assert_eq!(v.loans[0].left, "₱59,500");
        assert_eq!(v.loans[0].paid, "10 of 24 paid");
        assert_eq!(v.loans[0].ends, "Ends Feb 2028");
        assert_eq!(v.loans[1].sub, "Product loan · ₱3,000 on the 20th");
        assert_eq!(v.debt_free_text, "February 2028");
    }

    #[test]
    fn today_matches_the_design() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        load_design_state(&mut db).unwrap();
        let v = today(db.conn(), at(17, 45), &BankCalendar::default()).unwrap();
        assert_eq!(v.spent_text, "₱735");
        assert_eq!((v.needs_text.as_str(), v.wants_text.as_str(), v.moto_text.as_str()), ("₱255", "₱180", "₱300"));
        assert_eq!(v.pickup.as_ref().unwrap().share_text, "₱180");
        assert_eq!(v.timeline.len(), 4);
        assert_eq!(v.timeline[0].time, "5:40P");
        assert_eq!(v.title_sub, "Fri, 18 Dec · Day 2 of 15");
        assert!(v.pickup_prompt.is_none());

        // A weekday with no pickup spending offers "Nothing bought"; tapping it records ₱0.
        let mut db = Db::open_in_memory(&DbKey::from_bytes([4; 32])).unwrap();
        let v = today(db.conn(), at(18, 30), &BankCalendar::default()).unwrap();
        assert_eq!(v.pickup_prompt.as_deref(), Some("ask"));
        crate::repo::mark_no_spend(db.conn_mut(), "pickup_run", design_today_date()).unwrap();
        let v = today(db.conn(), at(18, 30), &BankCalendar::default()).unwrap();
        assert_eq!(v.pickup_prompt.as_deref(), Some("no_spend"));
    }

    #[test]
    fn cards_match_the_design() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        load_design_state(&mut db).unwrap();
        let v = cards(db.conn(), at(17, 45)).unwrap();
        assert_eq!(v.total_owed, "₱38,450");
        assert_eq!(v.util_text, "48% used");
        assert_eq!(v.cards[0].name, "RCBC Visa");
        assert_eq!(v.cards[0].last_word, "Revolving");
        assert_eq!(v.cards[0].minimum, "₱789");
        assert_eq!(v.cards[0].due_line, "Statement Dec 10 · due Dec 30 (in 12 days)");
        assert_eq!(v.cards[1].last_word, "Paid in full");
        assert_eq!(v.limit_text, "48% of ₱80,000 limit used");
        assert_eq!((v.cards[0].due_short.as_str(), v.cards[0].due_in.as_str()), ("Dec 30", "12 days"));
        assert_eq!(v.counts.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["1 revolving", "1 paid in full"]);
        assert!(v.interest.is_none());
        let rank = |n: &str| v.ranks.iter().position(|r| r.name == n).unwrap();
        assert_eq!(v.ranks[rank("RCBC Visa")].rate, "3.0%");
        assert_eq!(rank("BPI Mastercard"), v.ranks.len() - 1);
        let interest = crate::repo::category_id(db.conn(), "card_interest").unwrap();
        crate::repo::insert_transaction(db.conn_mut(), &crate::repo::NewTransaction::expense(at(9, 0).timestamp(), Centavos::from_pesos(789), v.cards[0].id, interest)).unwrap();
        let v = cards(db.conn(), at(17, 45)).unwrap();
        assert_eq!((v.interest_label.as_str(), v.interest.as_deref()), ("Interest 2026", Some("₱789")));
        assert!(v.cards[0].options[2].outcome.contains("leaves ₱21,300 revolving: about ₱639 interest"));
    }

    #[test]
    fn transactions_grouped_by_day() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        load_design_state(&mut db).unwrap();
        let v = transactions(db.conn(), at(17, 45), None, 200).unwrap();
        assert_eq!(v.days[0].label, "Today");
        assert_eq!(v.days[0].total, "₱735 spent");
        assert_eq!(v.days[1].label, "Yesterday");
        assert_eq!(v.days[1].total, "₱1,180 spent");
        let wants = transactions(db.conn(), at(17, 45), Some("wants"), 200).unwrap();
        assert!(wants.days.iter().flat_map(|d| &d.rows).all(|r| r.flow == "out"));
        assert_eq!(wants.days[0].rows.len(), 1);
    }

    #[test]
    fn expected_pay_and_mark_received() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([5; 32])).unwrap();
        let c = db.conn();
        c.execute_batch("INSERT INTO accounts (id, name, type, purpose) VALUES (1, 'Payroll', 'bank', 'spending');
            INSERT INTO income_schedules (id, name, type, window_start_day, window_end_day, expected_amount, account_id)
            VALUES (1, '2nd payroll', 'payroll', 17, 18, 1750000, 1);").unwrap();
        let cal = BankCalendar::default();
        let d17 = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        crate::repo::ensure_expected_income(c, d17, &cal).unwrap();
        crate::repo::ensure_expected_income(c, d17, &cal).unwrap();
        let n: i64 = c.query_row("SELECT count(*) FROM income_events", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2, "Dec and Jan, created once");
        let p = pay_prompt(c, d17).unwrap().unwrap();
        assert_eq!(p.title, "2nd payroll expected Dec 18");
        assert_eq!(p.amount_text, "₱17,500");
        // Nothing logged by Saturday: delayed.
        let d19 = NaiveDate::from_ymd_opt(2026, 12, 19).unwrap();
        crate::repo::ensure_expected_income(c, d19, &cal).unwrap();
        let p = pay_prompt(c, d19).unwrap().unwrap();
        assert_eq!(p.status.key, Status::Watch);
        assert!(p.title.contains("is late"));
        let ts = manila_to_unix(d19, 9, 0).unwrap();
        crate::repo::mark_income_received(db.conn_mut(), p.event_id, "17500", ts).unwrap();
        assert!(pay_prompt(db.conn(), d19).unwrap().is_none());
        assert_eq!(spendable_balance(db.conn()).unwrap(), Centavos::from_pesos(17_500));
    }

    #[test]
    fn empty_database_is_learning() {
        let db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        let v = home(db.conn(), at(9, 0), &BankCalendar::default()).unwrap();
        assert!(!v.has_data);
        assert_eq!(v.status.key, Status::Learn);
        assert_eq!(v.today_text, "₱0");
    }

    #[test]
    fn transfers_fuel_orders_and_outings() {
        use crate::repo::{self, FuelDetails, OnlineDetails, QuickExpense, Saved};
        use budget_core::share::ShareMode;
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        let ids = load_design_state(&mut db).unwrap();
        let now = at(17, 45);
        let ts = now.timestamp();
        let cal = BankCalendar::default();
        let safe0 = numbers(db.conn(), now, &cal).unwrap().safe;
        let spent0 = numbers(db.conn(), now, &cal).unwrap().spent_today;

        // A card payment is a transfer: safe-to-spend drops, today's spending doesn't.
        repo::add_transfer(db.conn(), ts, "1,000", ids.payroll_account, ids.rcbc_visa).unwrap();
        let n = numbers(db.conn(), now, &cal).unwrap();
        assert_eq!(n.safe, safe0 - Centavos::from_pesos(1_000));
        assert_eq!(n.spent_today, spent0);
        assert!(repo::add_transfer(db.conn(), ts, "5", ids.gcash, ids.gcash).is_err());

        let cats: std::collections::HashMap<&str, i64> = ["fuel", "household", "cinema"].iter().map(|k| (*k, repo::category_id(db.conn(), k).unwrap())).collect();
        let base = |cat: &str, amt: &'static str| QuickExpense {
            occurred_at: ts, amount_text: amt, category_id: cats[cat], account_id: ids.gcash,
            share: ShareMode::Mine, note: None, tag_key: None, place: None, fuel: None, online: None,
        };
        // Fuel with liters and odometer: price per liter is worked out in Rust.
        let e = QuickExpense { fuel: Some(FuelDetails { liters_text: "3.2", odometer_text: "18,450", full_tank: true }), ..base("fuel", "320") };
        let Saved::Transaction(fid) = repo::add_quick_expense(db.conn_mut(), &e).unwrap() else { panic!() };
        let (ml, ppl, odo): (i64, i64, i64) = db.conn().query_row(
            "SELECT milliliters, price_per_liter, odometer_km FROM fuel_logs WHERE transaction_id = ?1", [fid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!((ml, ppl, odo), (3_200, 10_000, 18_450));

        // COD: nothing spent until delivered; it is held back from safe-to-spend meanwhile.
        let shopee: i64 = db.conn().query_row("SELECT id FROM platforms WHERE name = 'Shopee'", [], |r| r.get(0)).unwrap();
        let before = numbers(db.conn(), now, &cal).unwrap();
        let e = QuickExpense { online: Some(OnlineDetails { platform_id: shopee, shipping_text: "50", discount_text: "30", cod: true, bnpl: None }), ..base("household", "450") };
        let Saved::CodOrder(oid) = repo::add_quick_expense(db.conn_mut(), &e).unwrap() else { panic!() };
        let mid = numbers(db.conn(), now, &cal).unwrap();
        assert_eq!(mid.spent_today, before.spent_today);
        assert_eq!(mid.safe, before.safe - Centavos::from_pesos(450));
        let items: i64 = db.conn().query_row("SELECT items_total FROM online_orders WHERE id = ?1", [oid], |r| r.get(0)).unwrap();
        assert_eq!(items, Centavos::from_pesos(430).get());
        repo::cod_delivered(db.conn_mut(), oid, ts).unwrap();
        let after = numbers(db.conn(), now, &cal).unwrap();
        assert_eq!(after.spent_today, before.spent_today + Centavos::from_pesos(450));
        assert!(repo::cod_delivered(db.conn_mut(), oid, ts).is_err());
        // A ₱150 refund on it: back to the account, and today's spending drops by ₱150.
        let bal0 = crate::settings::account_balance(db.conn(), ids.gcash).unwrap();
        repo::refund_order(db.conn_mut(), oid, "150", ts).unwrap();
        let r = numbers(db.conn(), now, &cal).unwrap();
        assert_eq!(r.spent_today, after.spent_today - Centavos::from_pesos(150));
        assert_eq!(crate::settings::account_balance(db.conn(), ids.gcash).unwrap(), bal0 + Centavos::from_pesos(150));
        assert!(repo::refund_order(db.conn_mut(), oid, "400", ts).is_err());
        repo::refund_order(db.conn_mut(), oid, "", ts).unwrap();
        assert_eq!(numbers(db.conn(), now, &cal).unwrap().spent_today, before.spent_today);
        // Shipping larger than paid + voucher is refused.
        let bad = QuickExpense { online: Some(OnlineDetails { platform_id: shopee, shipping_text: "500", discount_text: "", cod: false, bnpl: None }), ..base("household", "100") };
        assert!(repo::add_quick_expense(db.conn_mut(), &bad).is_err());

        // PayLater: counted now in its category, cash untouched, a 3 × ₱350 BNPL loan created.
        let safe1 = numbers(db.conn(), now, &cal).unwrap().safe;
        let e = QuickExpense {
            online: Some(OnlineDetails { platform_id: shopee, shipping_text: "", discount_text: "", cod: false, bnpl: Some(repo::BnplTerms { installment_text: "350", term: 3 }) }),
            ..base("household", "1,000")
        };
        repo::add_quick_expense(db.conn_mut(), &e).unwrap();
        assert_eq!(numbers(db.conn(), now, &cal).unwrap().safe, safe1);
        let (lid, lender): (i64, String) = db.conn().query_row("SELECT id, lender FROM loans ORDER BY id DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(lender, "SPayLater");
        assert_eq!(repo::loan_balance(db.conn(), lid).unwrap(), Centavos::from_pesos(1_050));

        // A Saturday outing with a place shows as "Going out · SM".
        let sat = DateTime::<Utc>::from_timestamp(manila_to_unix(NaiveDate::from_ymd_opt(2026, 12, 19).unwrap(), 15, 0).unwrap(), 0).unwrap();
        let e = QuickExpense { occurred_at: sat.timestamp(), tag_key: Some("weekend_outing"), place: Some("SM"), ..base("cinema", "500") };
        repo::add_quick_expense(db.conn_mut(), &e).unwrap();
        let v = today(db.conn(), sat, &cal).unwrap();
        assert!(v.weekend);
        assert_eq!(v.pickup.as_ref().unwrap().title, "Going out · SM");
    }

    #[test]
    fn transactions_filter_and_edit() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        let ids = load_design_state(&mut db).unwrap();
        let now = at(17, 45);
        let c = db.conn();
        let v = transactions_filtered(c, now, &TxFilter { account: Some(ids.cash), ..Default::default() }, 300).unwrap();
        let rows: Vec<&TxRow> = v.days.iter().flat_map(|d| d.rows.iter()).collect();
        assert!(!rows.is_empty() && rows.iter().all(|r| r.account_id == ids.cash));
        let v = transactions_filtered(c, now, &TxFilter { days: Some(1), ..Default::default() }, 300).unwrap();
        assert_eq!(v.days.len(), 1);
        assert_eq!(v.days[0].label, "Today");
        // Edit the ₱95 Puregold groceries to ₱120 on GCash: today's spending follows.
        let row = v.days[0].rows.iter().find(|r| r.amount == "₱95").unwrap();
        assert!(row.editable);
        let before = numbers(c, now, &BankCalendar::default()).unwrap().spent_today;
        crate::repo::update_expense(c, row.id, "120", row.category_id.unwrap(), ids.gcash, Some("Puregold")).unwrap();
        let after = numbers(c, now, &BankCalendar::default()).unwrap().spent_today;
        assert_eq!(after, before + Centavos::from_pesos(25));
        // The split merienda keeps its split: my half of ₱400 is ₱200.
        let m = v.days[0].rows.iter().find(|r| r.sub.contains("split")).unwrap();
        crate::repo::update_expense(c, m.id, "400", m.category_id.unwrap(), ids.gcash, None).unwrap();
        let mine: i64 = c.query_row("SELECT my_share_amount FROM transactions WHERE id = ?1", [m.id], |r| r.get(0)).unwrap();
        assert_eq!(mine, Centavos::from_pesos(200).get());
        // Installments aren't editable here.
        let all = transactions(c, now, None, 300).unwrap();
        assert!(all.days.iter().flat_map(|d| d.rows.iter()).any(|r| r.sub.contains("installment") && !r.editable));
    }

    #[test]
    fn day_picker_shows_yesterday() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        load_design_state(&mut db).unwrap();
        let now = at(17, 45);
        let t = today(db.conn(), now, &BankCalendar::default()).unwrap();
        assert_eq!(t.prev_date, "2026-12-17");
        assert!(t.next_date.is_none());
        let y = day(db.conn(), now, &BankCalendar::default(), NaiveDate::from_ymd_opt(2026, 12, 17).unwrap()).unwrap();
        assert_eq!(y.title, "Yesterday");
        assert_eq!(y.spent_text, "₱1,180");
        assert_eq!(y.status.key, Status::Learn);
        assert_eq!(y.next_date.as_deref(), Some("2026-12-18"));
        assert_eq!(y.timeline.len(), 3);
    }

    #[test]
    fn where_it_went() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        load_design_state(&mut db).unwrap();
        let v = insights(db.conn(), at(17, 45), &BankCalendar::default(), "period").unwrap();
        assert_eq!(v.range_text, "Dec 17 – today");
        // Since the 2nd payroll: ₱1,915 spent (design) plus the ₱2,100 lending-app installment.
        assert_eq!(v.total_text, "₱4,015");
        assert_eq!(v.parts.iter().map(|p| p.pct).sum::<i64>(), 100);
        let m = insights(db.conn(), at(17, 45), &BankCalendar::default(), "month").unwrap();
        assert_eq!(m.range_text, "Dec 1 – today");
        assert!(m.parts.iter().any(|p| p.name == "Cash loans"));
    }

    #[test]
    fn pace_is_learned_after_two_periods() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        let ids = load_design_state(&mut db).unwrap();
        // The design has one finished period (2–16 Dec): still Learning.
        assert!(learned_profile(db.conn(), design_today_date() - Duration::days(1)).unwrap().is_none());
        // Add November's payrolls and some spending: two more finished periods.
        let c = db.conn();
        for d in ["2026-11-03", "2026-11-17"] {
            c.execute("INSERT INTO income_events (schedule_id, type, expected_date, actual_date, actual_amount, status) VALUES (1, 'payroll', ?1, ?1, 1750000, 'received')", [d]).unwrap();
        }
        let groceries = crate::repo::category_id(c, "groceries").unwrap();
        for day in 3..=30u32 {
            let ts = manila_to_unix(NaiveDate::from_ymd_opt(2026, 11, day).unwrap(), 12, 0).unwrap();
            let amt = if day == 3 || day == 17 { 2_000 } else { 300 };
            crate::repo::insert_transaction(c, &crate::repo::NewTransaction::expense(ts, Centavos::from_pesos(amt), ids.gcash, groceries)).unwrap();
        }
        let prof = learned_profile(c, design_today_date() - Duration::days(1)).unwrap().unwrap();
        // 3–16 Nov and 17 Nov–1 Dec; the design has no everyday spending logged 2–16 Dec.
        assert_eq!(prof.periods, 2);
        // Payday-heavy: well over a sixteenth is spent in the first slot.
        assert!(prof.cum_bp[0] > 1_000, "{:?}", prof.cum_bp);
        let v = home(c, at(17, 45), &BankCalendar::default()).unwrap();
        assert_ne!(v.status.key, Status::Learn);
    }

    #[test]
    fn payday_plan_adds_up() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        load_design_state(&mut db).unwrap();
        let c = db.conn();
        // The 2nd payroll (event 3, ₱17,500) in the design state.
        let p = payday_plan(c, at(17, 45), &BankCalendar::default(), 3).unwrap();
        assert_eq!(p.pay_text, "₱17,500");
        assert_eq!(p.unassigned, "₱0");
        assert_eq!(p.lines[0].label, "Bills and dues");
        assert!(p.lines.iter().any(|l| l.label == "Starter buffer"));
        // Incentives: half to the goal.
        let i = payday_plan(c, at(17, 45), &BankCalendar::default(), 2).unwrap();
        assert_eq!(i.lines[0].amount, "₱1,675");
        assert_eq!(i.lines[1].amount, "₱1,675");
        // A freelance payment: logged as income, half planned for the goal.
        let gcash: i64 = c.query_row("SELECT id FROM accounts WHERE name = 'GCash'", [], |r| r.get(0)).unwrap();
        let before = spendable_balance(c).unwrap();
        let ev = crate::repo::add_side_income(db.conn_mut(), at(17, 45).timestamp(), "2,001", gcash, "freelance", Some("USD 35 @ 57.17")).unwrap();
        let c = db.conn();
        assert_eq!(spendable_balance(c).unwrap(), before + Centavos::from_pesos(2_001));
        let f = payday_plan(c, at(17, 45), &BankCalendar::default(), ev).unwrap();
        assert_eq!((f.lines[0].amount.as_str(), f.lines[1].amount.as_str()), ("₱1,001", "₱1,000"));
        assert_eq!(f.title, "Freelance plan");
    }

    #[test]
    fn shared_costs_owed_and_settled() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        load_design_state(&mut db).unwrap();
        // The split merienda (₱360): she owes ₱180.
        let v = today(db.conn(), at(17, 45), &BankCalendar::default()).unwrap();
        assert_eq!(v.owed_text.as_deref(), Some("₱180"));
        crate::repo::settle_shared(db.conn(), at(17, 45).timestamp()).unwrap();
        let v = today(db.conn(), at(17, 50), &BankCalendar::default()).unwrap();
        assert!(v.owed_text.is_none());
    }

    #[test]
    fn learned_budget_bullets() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        let ids = load_design_state(&mut db).unwrap();
        let c = db.conn();
        // 60 days of ₱300 groceries before December: a ₱9,300 December budget (31 days).
        let groceries = crate::repo::category_id(c, "groceries").unwrap();
        for i in 1..=60 {
            let d = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap() - Duration::days(i);
            let ts = manila_to_unix(d, 12, 0).unwrap();
            crate::repo::insert_transaction(c, &crate::repo::NewTransaction::expense(ts, Centavos::from_pesos(300), ids.gcash, groceries)).unwrap();
        }
        let v = insights(c, at(17, 45), &BankCalendar::default(), "month").unwrap();
        let g = v.bullets.iter().find(|b| b.name == "Groceries").unwrap();
        assert_eq!(g.budget, "₱9,300");
        assert_eq!(g.spent, "₱505");
        // ₱505 by the 18th of a ₱9,300 month is far under pace.
        assert_eq!(g.status.key, Status::Win);
        assert_eq!(v.pace_note, "Day 18 of 31");
        assert!(insights(c, at(17, 45), &BankCalendar::default(), "year").unwrap().bullets.is_empty());
        // Heatmap: 1 Dec 2026 is a Tuesday (one blank), 31 days, padded to full weeks.
        assert_eq!(v.heat_title, "December, day by day");
        assert_eq!(v.heat[0].day, 0);
        assert_eq!(v.heat[1].day, 1);
        assert_eq!(v.heat.len() % 7, 0);
        let today = v.heat.iter().find(|h| h.today).unwrap();
        assert_eq!(today.day, 18);
        // 60 logged days: judged. 16 Dec had no everyday spending → a win (★).
        assert_eq!(v.heat.iter().find(|h| h.day == 16).unwrap().status.as_ref().unwrap().key, Status::Win);
        assert!(v.heat.iter().find(|h| h.day == 25).unwrap().status.is_none());
    }

    #[test]
    fn level_targets_on_insights() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        load_design_state(&mut db).unwrap();
        // The design is at Level 2: the baseline is stored on first use and kept.
        let v = insights(db.conn(), at(17, 45), &BankCalendar::default(), "month").unwrap();
        assert_eq!(v.targets_title, "Against Level 2 targets");
        assert_eq!(v.targets.len(), 4);
        assert_eq!(v.targets[1].goal_text, "/ ≤ 20% healthy");
        assert!(crate::repo::get_setting(db.conn(), "baseline_shares").unwrap().is_some());
        // At Level 0 there is no baseline yet.
        let db0 = Db::open_in_memory(&DbKey::from_bytes([4; 32])).unwrap();
        assert!(insights(db0.conn(), at(17, 45), &BankCalendar::default(), "month").unwrap().targets.is_empty());
    }

    #[test]
    fn pickup_week_budget_is_learned() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        let ids = load_design_state(&mut db).unwrap();
        let today = design_today_date();
        // No earlier pickup runs: no usual yet.
        assert_eq!(outing_budget(db.conn(), "pickup_run", today).unwrap(), (Centavos::from_pesos(180), None));
        // Four earlier weeks with ₱400 of pickup snacks (my share): usual ₱200 over 8 weeks.
        let snacks = crate::repo::category_id(db.conn(), "snacks").unwrap();
        for w in 1..=4 {
            let d = today - Duration::days(7 * w);
            crate::repo::add_quick_expense(db.conn_mut(), &crate::repo::QuickExpense {
                occurred_at: manila_to_unix(d, 16, 30).unwrap(), amount_text: "400", category_id: snacks, account_id: ids.gcash,
                share: budget_core::share::ShareMode::Mine, note: None, tag_key: Some("pickup_run"), place: None, fuel: None, online: None,
            }).unwrap();
        }
        assert_eq!(outing_budget(db.conn(), "pickup_run", today).unwrap(), (Centavos::from_pesos(180), Some(Centavos::from_pesos(200))));
        let v = today_fn(db.conn(), at(17, 45), &BankCalendar::default()).unwrap();
        assert_eq!(v.outing_budget_text.as_deref(), Some("This week ₱180 of a usual ₱200"));
    }

    #[test]
    fn card_installment_rows() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        let ids = load_design_state(&mut db).unwrap();
        let c = db.conn();
        c.execute(
            "INSERT INTO loans (type, lender, purpose, principal, total_payable, card_account_id, monthly_rate_bp, installment_amount, due_day, term_count, start_date, prior_payments, prior_paid)
             VALUES ('product', 'RCBC', 'Refrigerator', 1800000, 1896000, ?1, 100, 158000, 30, 12, '2026-06-01', 7, 1106000)",
            [ids.rcbc_visa],
        ).unwrap();
        let v = cards(c, at(17, 45)).unwrap();
        let i = &v.cards[0].installments[0];
        assert_eq!((i.name.as_str(), i.sub.as_str(), i.amount.as_str()), ("Refrigerator · 12 months", "1% add-on · 5 payments left", "₱1,580/mo"));
        assert!(v.cards[1].installments.is_empty());
    }

    #[test]
    fn usual_day_corridor() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        let ids = load_design_state(&mut db).unwrap();
        let c = db.conn();
        let today = design_today_date();
        assert!(usual_day(c, today).unwrap().is_none());
        // Four earlier Fridays: ₱160 lunch at noon and ₱300 fuel at 3 PM.
        let meal = crate::repo::category_id(c, "meal").unwrap();
        let fuel = crate::repo::category_id(c, "fuel").unwrap();
        for w in 1..=4 {
            let d = today - Duration::days(7 * w);
            crate::repo::insert_transaction(c, &crate::repo::NewTransaction::expense(manila_to_unix(d, 12, 0).unwrap(), Centavos::from_pesos(160), ids.gcash, meal)).unwrap();
            crate::repo::insert_transaction(c, &crate::repo::NewTransaction::expense(manila_to_unix(d, 15, 0).unwrap(), Centavos::from_pesos(300), ids.maya, fuel)).unwrap();
        }
        let u = usual_day(c, today).unwrap().unwrap();
        assert_eq!(u.label, "vs. your usual Friday");
        assert_eq!(u.mid[4], Centavos::from_pesos(0).get()); // 11 AM
        assert_eq!(u.mid[5], Centavos::from_pesos(160).get()); // noon
        assert_eq!(u.mid[15], Centavos::from_pesos(460).get()); // 10 PM
        let v = home(c, at(17, 45), &BankCalendar::default()).unwrap();
        assert_eq!(v.corridor_lo.len(), 16);
        assert!(v.forecast_end.is_some());
    }

    #[test]
    fn new_statement_entry() {
        let mut db = Db::open_in_memory(&DbKey::from_bytes([3; 32])).unwrap();
        let ids = load_design_state(&mut db).unwrap();
        let c = db.conn();
        // January's RCBC statement (10 Jan), minimum from the card's rule (3%, ₱500 floor).
        let jan = NaiveDate::from_ymd_opt(2027, 1, 12).unwrap();
        crate::repo::add_statement(c, ids.rcbc_visa, "25,000", "", jan).unwrap();
        let (bal, min, due): (i64, i64, String) = c.query_row(
            "SELECT statement_balance, minimum_due, due_date FROM card_statements WHERE account_id = ?1 AND statement_date = '2027-01-10'",
            [ids.rcbc_visa], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!((bal, min, due.as_str()), (Centavos::from_pesos(25_000).get(), Centavos::from_pesos(750).get(), "2027-01-30"));
        // Entering it again replaces it; a minimum above the balance is refused.
        crate::repo::add_statement(c, ids.rcbc_visa, "24,000", "800", jan).unwrap();
        let n: i64 = c.query_row("SELECT count(*) FROM card_statements WHERE account_id = ?1", [ids.rcbc_visa], |r| r.get(0)).unwrap();
        assert_eq!(n, 3);
        assert!(crate::repo::add_statement(c, ids.rcbc_visa, "100", "200", jan).is_err());
    }
}
