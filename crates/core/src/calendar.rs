//! Calendar helpers: month lengths, banking days and holidays.

use std::collections::BTreeSet;

use chrono::{Datelike, Duration, NaiveDate, Weekday};

pub fn days_in_month(year: i32, month: u32) -> u32 {
    let (ny, nm) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    NaiveDate::from_ymd_opt(ny, nm, 1)
        .and_then(|d| d.pred_opt())
        .map(|d| d.day())
        .expect("valid month")
}

/// The given day of the month, clamped to the month's last day (31 → 28 in February).
pub fn clamp_day(year: i32, month: u32, day: u32) -> NaiveDate {
    let d = day.clamp(1, days_in_month(year, month));
    NaiveDate::from_ymd_opt(year, month, d).expect("clamped day is valid")
}

pub fn add_months(year: i32, month: u32, n: i32) -> (i32, u32) {
    let idx = year * 12 + (month as i32 - 1) + n;
    (idx.div_euclid(12), (idx.rem_euclid(12) + 1) as u32)
}

/// Banking days are Monday–Friday that are not in the holiday list.
#[derive(Debug, Clone, Default)]
pub struct BankCalendar {
    holidays: BTreeSet<NaiveDate>,
}

impl BankCalendar {
    pub fn new<I: IntoIterator<Item = NaiveDate>>(holidays: I) -> Self {
        BankCalendar { holidays: holidays.into_iter().collect() }
    }

    pub fn is_banking_day(&self, d: NaiveDate) -> bool {
        !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) && !self.holidays.contains(&d)
    }

    /// `d` if it's a banking day, else the last banking day before it.
    pub fn on_or_before(&self, mut d: NaiveDate) -> NaiveDate {
        while !self.is_banking_day(d) {
            d -= Duration::days(1);
        }
        d
    }

    /// `d` if it's a banking day, else the first banking day after it.
    pub fn on_or_after(&self, mut d: NaiveDate) -> NaiveDate {
        while !self.is_banking_day(d) {
            d += Duration::days(1);
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn month_lengths_and_clamping() {
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2026, 12), 31);
        assert_eq!(clamp_day(2026, 2, 31), d(2026, 2, 28));
        assert_eq!(add_months(2026, 12, 1), (2027, 1));
        assert_eq!(add_months(2027, 1, -1), (2026, 12));
        assert_eq!(add_months(2026, 5, 20), (2028, 1));
    }

    #[test]
    fn banking_days_skip_weekends_and_holidays() {
        let cal = BankCalendar::new([d(2026, 12, 25), d(2027, 1, 1)]);
        // Sat 19 Dec 2026 → Fri 18 Dec, or Mon 21 Dec.
        assert_eq!(cal.on_or_before(d(2026, 12, 19)), d(2026, 12, 18));
        assert_eq!(cal.on_or_after(d(2026, 12, 19)), d(2026, 12, 21));
        // Christmas Friday → Thursday 24.
        assert_eq!(cal.on_or_before(d(2026, 12, 25)), d(2026, 12, 24));
        // Sat 2 Jan 2027: Fri 1 Jan is a holiday, so Thu 31 Dec.
        assert_eq!(cal.on_or_before(d(2027, 1, 2)), d(2026, 12, 31));
    }
}
