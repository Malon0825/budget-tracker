//! Local time for the Philippines. Asia/Manila is UTC+8 all year (no daylight saving
//! since 1978), so a fixed offset is exact. Daily totals group by this local date (PLAN §8).

use std::collections::BTreeMap;

use chrono::{DateTime, FixedOffset, NaiveDate, TimeZone, Utc};

use crate::money::Centavos;

pub const MANILA_OFFSET_SECS: i32 = 8 * 3600;

pub fn manila() -> FixedOffset {
    FixedOffset::east_opt(MANILA_OFFSET_SECS).expect("valid offset")
}

/// The Manila calendar date of a UTC instant.
pub fn local_date(ts: DateTime<Utc>) -> NaiveDate {
    ts.with_timezone(&manila()).date_naive()
}

/// The Manila calendar date of a unix timestamp in seconds (how `occurred_at` is stored).
pub fn local_date_unix(secs: i64) -> Option<NaiveDate> {
    Utc.timestamp_opt(secs, 0).single().map(local_date)
}

/// Unix seconds for a Manila wall-clock time.
pub fn manila_to_unix(date: NaiveDate, hour: u32, min: u32) -> Option<i64> {
    let naive = date.and_hms_opt(hour, min, 0)?;
    manila().from_local_datetime(&naive).single().map(|dt| dt.timestamp())
}

/// Sums amounts per Manila calendar day.
pub fn daily_totals<I>(items: I) -> BTreeMap<NaiveDate, Centavos>
where
    I: IntoIterator<Item = (DateTime<Utc>, Centavos)>,
{
    let mut out = BTreeMap::new();
    for (ts, amt) in items {
        *out.entry(local_date(ts)).or_insert(Centavos::ZERO) += amt;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(y: i32, m: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, h, mi, 0).unwrap()
    }

    #[test]
    fn manila_day_starts_at_16_00_utc() {
        // 15:59 UTC is 23:59 in Manila, still the same day; 16:00 UTC is midnight next day.
        assert_eq!(local_date(utc(2026, 12, 17, 15, 59)), NaiveDate::from_ymd_opt(2026, 12, 17).unwrap());
        assert_eq!(local_date(utc(2026, 12, 17, 16, 0)), NaiveDate::from_ymd_opt(2026, 12, 18).unwrap());
    }

    #[test]
    fn groups_late_night_spending_into_the_manila_day() {
        let items = vec![
            (utc(2026, 12, 17, 23, 30), Centavos::from_pesos(140)), // 07:30 Dec 18 Manila
            (utc(2026, 12, 18, 8, 0), Centavos::from_pesos(300)),   // 16:00 Dec 18 Manila
            (utc(2026, 12, 18, 15, 59), Centavos::from_pesos(45)),  // 23:59 Dec 18 Manila
            (utc(2026, 12, 18, 16, 1), Centavos::from_pesos(50)),   // 00:01 Dec 19 Manila
        ];
        let totals = daily_totals(items);
        let d18 = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let d19 = NaiveDate::from_ymd_opt(2026, 12, 19).unwrap();
        assert_eq!(totals.len(), 2);
        assert_eq!(totals[&d18], Centavos::from_pesos(485));
        assert_eq!(totals[&d19], Centavos::from_pesos(50));
    }

    #[test]
    fn unix_round_trip() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let secs = manila_to_unix(d, 0, 0).unwrap();
        assert_eq!(local_date_unix(secs), Some(d));
        assert_eq!(local_date_unix(secs - 1), d.pred_opt());
    }
}
