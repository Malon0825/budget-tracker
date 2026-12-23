//! Loans: remaining balance, payments left, payoff date, interest cost (PLAN §4).
//! The balance is derived from payments and never stored (PLAN §8 notes).

use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::calendar::{add_months, clamp_day};
use crate::money::Centavos;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Frequency {
    Monthly,
    /// Twice a month: on the due day and 15 days later (clamped to the month).
    SemiMonthly,
}

/// `total_payable − Σ payments`, never below zero (overpayment shows as paid off).
pub fn remaining_balance(total_payable: Centavos, payments: &[Centavos]) -> Centavos {
    let paid: Centavos = payments.iter().copied().sum();
    let left = total_payable - paid;
    if left.is_negative() { Centavos::ZERO } else { left }
}

/// For a loan already running when it is entered (onboarding): what is still to pay and
/// what was paid before, from the installment, the term and the payments left.
/// Returns `(total_payable, paid_before)`; `None` on overflow or `left > term`.
pub fn from_installments(installment: Centavos, term: u32, left: u32) -> Option<(Centavos, Centavos)> {
    if left > term || installment.is_negative() {
        return None;
    }
    let total = installment.get().checked_mul(i64::from(term))?;
    let paid = installment.get().checked_mul(i64::from(term - left))?;
    Some((Centavos(total), Centavos(paid)))
}

/// Effective monthly rate of an installment loan (§4B.5 "BNPL effective rates"): the rate
/// at which `term` equal payments of `installment` repay `principal`. Basis points, by
/// bisection; `None` if the payments don't cover the principal or the inputs are empty.
/// The rate is a display figure, not money: floats are fine here.
pub fn effective_monthly_rate_bp(principal: Centavos, installment: Centavos, term: u32) -> Option<i64> {
    if principal.get() <= 0 || installment.get() <= 0 || term == 0 {
        return None;
    }
    let (p, a, n) = (principal.get() as f64, installment.get() as f64, term as i32);
    if a * n as f64 <= p {
        return if (a * n as f64 - p).abs() < 1.0 { Some(0) } else { None };
    }
    let pv = |r: f64| a * (1.0 - (1.0 + r).powi(-n)) / r;
    let (mut lo, mut hi) = (1e-9, 1.0);
    for _ in 0..100 {
        let mid = (lo + hi) / 2.0;
        if pv(mid) > p { lo = mid } else { hi = mid }
    }
    Some(((lo + hi) / 2.0 * 10_000.0).round() as i64)
}

/// Installments still needed to clear `remaining` (the last one may be smaller).
pub fn payments_left(remaining: Centavos, installment: Centavos) -> u32 {
    if remaining.get() <= 0 || installment.get() <= 0 {
        return 0;
    }
    let r = remaining.get();
    let i = installment.get();
    u32::try_from((r + i - 1) / i).unwrap_or(u32::MAX)
}

/// The due date following `after` (exclusive) for a loan due on `due_day`.
pub fn next_due_after(after: NaiveDate, due_day: u32, freq: Frequency) -> NaiveDate {
    let mut candidates = Vec::with_capacity(4);
    for k in 0..2 {
        let (y, m) = add_months(after.year(), after.month(), k);
        candidates.push(clamp_day(y, m, due_day));
        if freq == Frequency::SemiMonthly {
            let second = if due_day <= 15 { due_day + 15 } else { due_day - 15 };
            candidates.push(clamp_day(y, m, second));
        }
    }
    candidates.sort();
    candidates.into_iter().find(|d| *d > after).expect("a due date within two months")
}

/// The date of the last payment if every remaining installment is paid on time,
/// starting from the first due date on or after `today`.
pub fn payoff_date(today: NaiveDate, due_day: u32, freq: Frequency, payments_left: u32) -> Option<NaiveDate> {
    if payments_left == 0 {
        return None;
    }
    let mut d = next_due_after(today.pred_opt()?, due_day, freq);
    for _ in 1..payments_left {
        d = next_due_after(d, due_day, freq);
    }
    Some(d)
}

/// A what-if on a loan (§9A.4): installments left now, and after paying `extra_now` once
/// today and/or `extra_each` on top of every installment. Fixed add-on loans don't shrink
/// their interest when prepaid, so this only answers "how many payments, until when".
pub fn what_if(remaining: Centavos, installment: Centavos, extra_now: Centavos, extra_each: Centavos) -> (u32, u32) {
    let before = payments_left(remaining, installment);
    let after = payments_left(remaining - extra_now, installment + extra_each);
    (before, after)
}

/// What the loan costs on top of what was borrowed: total payable − principal.
pub fn interest_cost(principal: Centavos, total_payable: Centavos) -> Centavos {
    let c = total_payable - principal;
    if c.is_negative() { Centavos::ZERO } else { c }
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_if_extra_payments() {
        use super::*;
        let p = |x: i64| Centavos(x * 100);
        // ₱10,000 left at ₱2,500: 4 payments; ₱2,000 now leaves ₱8,000 → still 4 (last one smaller).
        assert_eq!(what_if(p(10_000), p(2_500), p(2_000), Centavos::ZERO), (4, 4));
        // ₱2,500 now → 3.
        assert_eq!(what_if(p(10_000), p(2_500), p(2_500), Centavos::ZERO), (4, 3));
        // ₱1,000 more each time → ₱3,500 per payment → 3.
        assert_eq!(what_if(p(10_000), p(2_500), Centavos::ZERO, p(1_000)), (4, 3));
        // Paying it all off now → 0.
        assert_eq!(what_if(p(10_000), p(2_500), p(12_000), Centavos::ZERO), (4, 0));
    }

    use super::*;

    #[test]
    fn effective_rates() {
        let p = Centavos::from_pesos;
        // ₱10,000 repaid as 12 × ₱1,000 (a "1.67% add-on") is about 2.92% a month effective.
        assert_eq!(effective_monthly_rate_bp(p(10_000), p(1_000), 12), Some(292));
        assert_eq!(effective_monthly_rate_bp(p(12_000), p(1_000), 12), Some(0));
        assert_eq!(effective_monthly_rate_bp(p(12_000), p(900), 12), None);
        assert_eq!(effective_monthly_rate_bp(Centavos::ZERO, p(1), 1), None);
    }

    #[test]
    fn running_loan_from_installments() {
        let (total, paid) = from_installments(Centavos::from_pesos(3_000), 12, 3).unwrap();
        assert_eq!(total, Centavos::from_pesos(36_000));
        assert_eq!(paid, Centavos::from_pesos(27_000));
        assert_eq!(remaining_balance(total, &[paid]), Centavos::from_pesos(9_000));
        assert!(from_installments(Centavos::from_pesos(1), 3, 4).is_none());
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn balance_is_total_minus_payments() {
        let total = Centavos::from_pesos(36_000);
        let pays = [Centavos::from_pesos(3_000); 4];
        assert_eq!(remaining_balance(total, &pays), Centavos::from_pesos(24_000));
        assert_eq!(remaining_balance(total, &[]), total);
        assert_eq!(remaining_balance(Centavos::from_pesos(100), &[Centavos::from_pesos(150)]), Centavos::ZERO);
    }

    #[test]
    fn payments_left_rounds_up() {
        assert_eq!(payments_left(Centavos::from_pesos(24_000), Centavos::from_pesos(3_000)), 8);
        assert_eq!(payments_left(Centavos::from_pesos(24_001), Centavos::from_pesos(3_000)), 9);
        assert_eq!(payments_left(Centavos::ZERO, Centavos::from_pesos(3_000)), 0);
        assert_eq!(payments_left(Centavos::from_pesos(5), Centavos::ZERO), 0);
    }

    #[test]
    fn due_dates_monthly_and_semi_monthly() {
        assert_eq!(next_due_after(d(2026, 12, 18), 20, Frequency::Monthly), d(2026, 12, 20));
        assert_eq!(next_due_after(d(2026, 12, 20), 20, Frequency::Monthly), d(2027, 1, 20));
        assert_eq!(next_due_after(d(2027, 1, 31), 31, Frequency::Monthly), d(2027, 2, 28));
        assert_eq!(next_due_after(d(2026, 12, 5), 5, Frequency::SemiMonthly), d(2026, 12, 20));
        assert_eq!(next_due_after(d(2026, 12, 20), 5, Frequency::SemiMonthly), d(2027, 1, 5));
    }

    #[test]
    fn payoff_date_counts_installments() {
        // Laptop: ₱3,000 due on the 20th, 3 payments left → Feb 2027.
        assert_eq!(payoff_date(d(2026, 12, 18), 20, Frequency::Monthly, 3), Some(d(2027, 2, 20)));
        // Due today counts as the first one.
        assert_eq!(payoff_date(d(2026, 12, 20), 20, Frequency::Monthly, 1), Some(d(2026, 12, 20)));
        assert_eq!(payoff_date(d(2026, 12, 18), 20, Frequency::Monthly, 0), None);
    }

    #[test]
    fn interest_cost_never_negative() {
        assert_eq!(interest_cost(Centavos::from_pesos(30_000), Centavos::from_pesos(36_000)), Centavos::from_pesos(6_000));
        assert_eq!(interest_cost(Centavos::from_pesos(30_000), Centavos::from_pesos(29_000)), Centavos::ZERO);
    }
}
