//! Pay schedules, expected pay dates, delayed pay and pay periods (PLAN §2.1, §5.1, §11 #2).

use chrono::{Datelike, Duration, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::calendar::{BankCalendar, add_months, clamp_day};

/// What to do when the expected payday is not a banking day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WeekendRule {
    /// Paid on the last banking day before (the default, PLAN §11 #2).
    #[default]
    Earlier,
    /// Paid on the next banking day.
    Later,
    /// Paid on the calendar day regardless.
    None,
}

impl WeekendRule {
    pub fn db_tag(self) -> &'static str {
        match self {
            WeekendRule::Earlier => "earlier",
            WeekendRule::Later => "later",
            WeekendRule::None => "none",
        }
    }
}

/// A recurring income such as "1st payroll, 2nd–3rd".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomeSchedule {
    pub id: i64,
    pub window_start_day: u32,
    pub window_end_day: u32,
    pub weekend_rule: WeekendRule,
}

impl IncomeSchedule {
    /// The window in a given month, clamped to the month's length.
    pub fn window(&self, year: i32, month: u32) -> (NaiveDate, NaiveDate) {
        let start = clamp_day(year, month, self.window_start_day);
        let end = clamp_day(year, month, self.window_end_day.max(self.window_start_day));
        (start, end)
    }

    /// The date budgets plan on: the end of the window (the latest the money should
    /// arrive, so nothing is spent before it lands), moved by the weekend rule.
    pub fn expected_date(&self, year: i32, month: u32, cal: &BankCalendar) -> NaiveDate {
        let (_, end) = self.window(year, month);
        match self.weekend_rule {
            WeekendRule::Earlier => cal.on_or_before(end),
            WeekendRule::Later => cal.on_or_after(end),
            WeekendRule::None => end,
        }
    }

    /// Expected dates for `months` months starting at (`year`, `month`).
    pub fn expected_dates(&self, year: i32, month: u32, months: u32, cal: &BankCalendar) -> Vec<NaiveDate> {
        (0..months as i32)
            .map(|i| {
                let (y, m) = add_months(year, month, i);
                self.expected_date(y, m, cal)
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncomeStatus {
    Expected,
    Received,
    /// Today is past the expected date and nothing was logged (PLAN §2.1).
    Delayed,
    Skipped,
}

impl IncomeStatus {
    pub fn db_tag(self) -> &'static str {
        match self {
            IncomeStatus::Expected => "expected",
            IncomeStatus::Received => "received",
            IncomeStatus::Delayed => "delayed",
            IncomeStatus::Skipped => "skipped",
        }
    }
}

pub fn income_status(expected: NaiveDate, received_on: Option<NaiveDate>, today: NaiveDate) -> IncomeStatus {
    match received_on {
        Some(_) => IncomeStatus::Received,
        None if today > expected => IncomeStatus::Delayed,
        None => IncomeStatus::Expected,
    }
}

/// From one pay event to the day before the next one, both ends inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayPeriod {
    pub start: NaiveDate,
    pub end: NaiveDate,
}

impl PayPeriod {
    pub fn days(&self) -> i64 {
        (self.end - self.start).num_days() + 1
    }

    pub fn contains(&self, d: NaiveDate) -> bool {
        d >= self.start && d <= self.end
    }

    /// 1-based day number ("day 2 of 17"), or `None` outside the period.
    pub fn day_number(&self, d: NaiveDate) -> Option<i64> {
        self.contains(d).then(|| (d - self.start).num_days() + 1)
    }

    /// Days left including today.
    pub fn days_left(&self, today: NaiveDate) -> i64 {
        if today > self.end { 0 } else { (self.end - today.max(self.start)).num_days() + 1 }
    }
}

/// Builds back-to-back periods from pay dates (any order, duplicates ignored).
/// The last date starts no period, because its end isn't known yet.
pub fn periods_from_pay_dates(dates: &[NaiveDate]) -> Vec<PayPeriod> {
    let mut ds = dates.to_vec();
    ds.sort();
    ds.dedup();
    ds.windows(2)
        .map(|w| PayPeriod { start: w[0], end: w[1] - Duration::days(1) })
        .collect()
}

/// Expected base-budget pay dates (the payroll schedules only, PLAN §5.4) around `today`:
/// from two months before to three months after.
pub fn payroll_dates_around(schedules: &[IncomeSchedule], today: NaiveDate, cal: &BankCalendar) -> Vec<NaiveDate> {
    let (y, m) = add_months(today.year(), today.month(), -2);
    let mut out: Vec<NaiveDate> = schedules.iter().flat_map(|s| s.expected_dates(y, m, 6, cal)).collect();
    out.sort();
    out.dedup();
    out
}

/// The pay period containing `today`, built from the payroll schedules.
/// `received` lets an actual pay date replace the expected one (pay can come early).
pub fn current_period(
    schedules: &[IncomeSchedule],
    received: &[NaiveDate],
    today: NaiveDate,
    cal: &BankCalendar,
) -> Option<PayPeriod> {
    let mut dates = payroll_dates_around(schedules, today, cal);
    for r in received {
        // An actual credit replaces the expected date it belongs to (the nearest within 7 days).
        if let Some(pos) = dates.iter().position(|e| (*e - *r).num_days().abs() <= 7) {
            dates[pos] = *r;
        } else {
            dates.push(*r);
        }
    }
    periods_from_pay_dates(&dates).into_iter().find(|p| p.contains(today))
}

/// Learns a payroll from its last two actual credits (§11 #2, #3): a new window when both
/// landed outside the current one, and a new usual amount when both were the same and
/// differ from the expected one. `credits`: (day of month, amount), oldest first.
pub fn learn_schedule(credits: &[(u32, crate::money::Centavos)], window: (u32, u32), expected: crate::money::Centavos)
    -> (Option<(u32, u32)>, Option<crate::money::Centavos>) {
    if credits.len() < 2 {
        return (None, None);
    }
    let last = &credits[credits.len() - 2..];
    let outside = last.iter().all(|(d, _)| *d < window.0 || *d > window.1);
    let new_window = outside.then(|| {
        let lo = last.iter().map(|(d, _)| *d).min().unwrap_or(window.0);
        let hi = last.iter().map(|(d, _)| *d).max().unwrap_or(window.1);
        (lo, hi)
    });
    let new_amount = (last[0].1 == last[1].1 && last[1].1 != expected && last[1].1.get() > 0).then_some(last[1].1);
    (new_window, new_amount)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_from_two_credits() {
        use crate::money::Centavos;
        let p = Centavos::from_pesos;
        // Window 17–18, but pay came on the 16th twice, at ₱17,850 both times.
        assert_eq!(learn_schedule(&[(16, p(17_850)), (16, p(17_850))], (17, 18), p(17_500)), (Some((16, 16)), Some(p(17_850))));
        // One early credit isn't a pattern; inside the window nothing changes.
        assert_eq!(learn_schedule(&[(16, p(17_500))], (17, 18), p(17_500)), (None, None));
        assert_eq!(learn_schedule(&[(17, p(17_500)), (18, p(17_500))], (17, 18), p(17_500)), (None, None));
        // Different amounts: keep the expected one.
        assert_eq!(learn_schedule(&[(17, p(17_500)), (17, p(18_000))], (17, 18), p(17_500)).1, None);
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn payrolls() -> Vec<IncomeSchedule> {
        vec![
            IncomeSchedule { id: 1, window_start_day: 2, window_end_day: 3, weekend_rule: WeekendRule::Earlier },
            IncomeSchedule { id: 2, window_start_day: 17, window_end_day: 18, weekend_rule: WeekendRule::Earlier },
        ]
    }

    fn ph_holidays() -> BankCalendar {
        BankCalendar::new([d(2026, 12, 24), d(2026, 12, 25), d(2026, 12, 30), d(2026, 12, 31), d(2027, 1, 1)])
    }

    #[test]
    fn expected_date_is_window_end_on_a_banking_day() {
        let cal = BankCalendar::default();
        let s = &payrolls()[1];
        // Fri 18 Dec 2026: already a banking day.
        assert_eq!(s.expected_date(2026, 12, &cal), d(2026, 12, 18));
        // Sat 18 Apr 2026 → Fri 17 Apr with the "earlier" rule.
        assert_eq!(s.expected_date(2026, 4, &cal), d(2026, 4, 17));
        // Same with "later" → Mon 20 Apr; "none" keeps Saturday.
        let later = IncomeSchedule { weekend_rule: WeekendRule::Later, ..s.clone() };
        assert_eq!(later.expected_date(2026, 4, &cal), d(2026, 4, 20));
        let none = IncomeSchedule { weekend_rule: WeekendRule::None, ..s.clone() };
        assert_eq!(none.expected_date(2026, 4, &cal), d(2026, 4, 18));
    }

    #[test]
    fn weekend_rule_walks_back_over_holidays() {
        // Window 2–3 Jan 2027: Sun 3 → Sat 2 → Fri 1 (New Year) → Thu 31 (holiday) → Wed 30 (holiday) → Tue 29.
        let s = &payrolls()[0];
        assert_eq!(s.expected_date(2027, 1, &ph_holidays()), d(2026, 12, 29));
        assert_eq!(s.expected_date(2027, 1, &BankCalendar::default()), d(2027, 1, 1));
    }

    #[test]
    fn windows_clamp_to_short_months() {
        let s = IncomeSchedule { id: 9, window_start_day: 30, window_end_day: 31, weekend_rule: WeekendRule::None };
        assert_eq!(s.window(2026, 2), (d(2026, 2, 28), d(2026, 2, 28)));
    }

    #[test]
    fn delayed_when_past_expected_with_nothing_logged() {
        let exp = d(2026, 12, 18);
        assert_eq!(income_status(exp, None, d(2026, 12, 18)), IncomeStatus::Expected);
        assert_eq!(income_status(exp, None, d(2026, 12, 19)), IncomeStatus::Delayed);
        assert_eq!(income_status(exp, Some(d(2026, 12, 17)), d(2026, 12, 19)), IncomeStatus::Received);
    }

    #[test]
    fn periods_run_from_pay_to_the_day_before_next_pay() {
        let ps = periods_from_pay_dates(&[d(2026, 12, 18), d(2026, 12, 2), d(2027, 1, 1), d(2026, 12, 18)]);
        assert_eq!(ps, vec![
            PayPeriod { start: d(2026, 12, 2), end: d(2026, 12, 17) },
            PayPeriod { start: d(2026, 12, 18), end: d(2026, 12, 31) },
        ]);
        let p = ps[1];
        assert_eq!(p.days(), 14);
        assert_eq!(p.day_number(d(2026, 12, 19)), Some(2));
        assert_eq!(p.day_number(d(2027, 1, 1)), None);
        assert_eq!(p.days_left(d(2026, 12, 19)), 13);
        assert_eq!(p.days_left(d(2027, 1, 5)), 0);
    }

    #[test]
    fn current_period_uses_actual_credit_dates() {
        let cal = BankCalendar::default();
        // Expected Fri 18 Dec, but pay landed Thu 17 Dec (as in the designs).
        let p = current_period(&payrolls(), &[d(2026, 12, 17)], d(2026, 12, 18), &cal).unwrap();
        assert_eq!(p.start, d(2026, 12, 17));
        // Next expected: window 2–3 Jan 2027 → Sun 3 → Fri 1 (no holidays in this calendar).
        assert_eq!(p.end, d(2026, 12, 31));
        assert_eq!(p.day_number(d(2026, 12, 18)), Some(2));

        // With PH holidays the next payday moves to Tue 29 Dec.
        let p = current_period(&payrolls(), &[d(2026, 12, 17)], d(2026, 12, 18), &ph_holidays()).unwrap();
        assert_eq!(p.end, d(2026, 12, 28));
    }

    #[test]
    fn every_day_is_in_exactly_one_period() {
        let cal = ph_holidays();
        let dates = payroll_dates_around(&payrolls(), d(2026, 12, 18), &cal);
        let ps = periods_from_pay_dates(&dates);
        let mut day = ps.first().unwrap().start;
        while day <= ps.last().unwrap().end {
            assert_eq!(ps.iter().filter(|p| p.contains(day)).count(), 1, "{day}");
            day += Duration::days(1);
        }
    }
}
