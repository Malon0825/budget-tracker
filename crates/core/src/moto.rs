//! Motorcycle maintenance and renewals (PLAN §4A.4): service items due by km or by months.

use chrono::{Datelike, NaiveDate};

use crate::calendar::{add_months, clamp_day};
use crate::status::Status;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceDue {
    /// Km until due (negative = overdue), when the item has a km interval and a reading.
    pub km_left: Option<i64>,
    /// The date it's due by months, when the item has a month interval.
    pub due_date: Option<NaiveDate>,
    pub status: Status,
}

/// Due-ness of one item. "Soon" (watch) within 200 km or 14 days; over once past due.
pub fn service_due(
    interval_km: Option<i64>,
    interval_months: Option<u32>,
    last_km: Option<i64>,
    last_date: Option<NaiveDate>,
    odometer_now: Option<i64>,
    today: NaiveDate,
) -> ServiceDue {
    let km_left = match (interval_km, last_km, odometer_now) {
        (Some(i), Some(l), Some(n)) if i > 0 => Some(l + i - n),
        _ => None,
    };
    let due_date = match (interval_months, last_date) {
        (Some(m), Some(d)) if m > 0 => {
            let (y, mo) = add_months(d.year(), d.month(), m as i32);
            Some(clamp_day(y, mo, d.day()))
        }
        _ => None,
    };
    let days_left = due_date.map(|d| (d - today).num_days());
    let over = km_left.is_some_and(|k| k < 0) || days_left.is_some_and(|d| d < 0);
    let soon = km_left.is_some_and(|k| k <= 200) || days_left.is_some_and(|d| d <= 14);
    let status = if km_left.is_none() && due_date.is_none() {
        Status::Learn
    } else if over {
        Status::Over
    } else if soon {
        Status::Watch
    } else {
        Status::Ok
    };
    ServiceDue { km_left, due_date, status }
}

/// Sinking fund (§4A.4): what to set aside each payday so a yearly cost is ready by its
/// due date, with two paydays a month. Rounded up to the centavo; the whole amount when
/// it's due before the next payday.
pub fn sinking_per_payday(amount: crate::money::Centavos, today: NaiveDate, due: NaiveDate) -> crate::money::Centavos {
    let days = (due - today).num_days();
    let paydays = (days / 15).max(1);
    crate::money::Centavos((amount.get().max(0) + paydays - 1) / paydays)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn sinking_fund() {
        use crate::money::Centavos;
        // ₱1,800 registration due in ~6 months: 12 paydays of ₱150.
        assert_eq!(sinking_per_payday(Centavos::from_pesos(1_800), d(2026, 12, 18), d(2027, 6, 18)), Centavos::from_pesos(150));
        assert_eq!(sinking_per_payday(Centavos::from_pesos(1_800), d(2026, 12, 18), d(2026, 12, 20)), Centavos::from_pesos(1_800));
    }

    #[test]
    fn by_km_and_by_months() {
        let today = d(2026, 12, 18);
        // Oil every 2,000 km, last at 16,500; now 18,320 → 180 km left: soon.
        let s = service_due(Some(2_000), None, Some(16_500), None, Some(18_320), today);
        assert_eq!((s.km_left, s.status), (Some(180), Status::Watch));
        // Registration yearly, last 20 Jan 2026 → due 20 Jan 2027: fine today.
        let r = service_due(None, Some(12), None, Some(d(2026, 1, 20)), None, today);
        assert_eq!((r.due_date, r.status), (Some(d(2027, 1, 20)), Status::Ok));
        // Overdue by months.
        assert_eq!(service_due(None, Some(6), None, Some(d(2026, 5, 1)), None, today).status, Status::Over);
        // Nothing to go on.
        assert_eq!(service_due(Some(2_000), None, None, None, Some(1), today).status, Status::Learn);
    }
}
