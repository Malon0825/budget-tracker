//! Credit card statements (PLAN §4B.3).

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::money::Centavos;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatementStatus {
    /// Due date not reached and not yet paid in full.
    Open,
    /// Payments ≥ statement balance: no interest.
    PaidInFull,
    /// At least the minimum but less than the balance, by the due date.
    Revolving,
    /// Less than the minimum by the due date.
    Late,
}

impl StatementStatus {
    pub fn db_tag(self) -> &'static str {
        match self {
            StatementStatus::Open => "open",
            StatementStatus::PaidInFull => "paid_in_full",
            StatementStatus::Revolving => "revolving",
            StatementStatus::Late => "late",
        }
    }
}

/// Classifies a statement. `paid_by_due` is the sum of payments to the card from the
/// statement date up to and including the due date (payments after it don't rescue it).
pub fn statement_status(
    statement_balance: Centavos,
    minimum_due: Centavos,
    due_date: NaiveDate,
    paid_by_due: Centavos,
    today: NaiveDate,
) -> StatementStatus {
    if paid_by_due >= statement_balance {
        StatementStatus::PaidInFull
    } else if today <= due_date {
        StatementStatus::Open
    } else if paid_by_due >= minimum_due {
        StatementStatus::Revolving
    } else {
        StatementStatus::Late
    }
}

/// Interest on what is left after a payment, for one month at `monthly_rate_bp`
/// (300 = 3%, the BSP ceiling), rounded half away from zero (§4B.4).
pub fn next_month_interest(statement_balance: Centavos, payment: Centavos, monthly_rate_bp: i64) -> (Centavos, Centavos) {
    let rest = statement_balance - payment.min(statement_balance);
    let rest = if rest.is_negative() { Centavos::ZERO } else { rest };
    (rest, crate::money::percent_bp(rest, monthly_rate_bp))
}

/// Minimum due: the higher of a floor or a share of the balance, never more than the balance.
pub fn minimum_due(balance: Centavos, pct_bp: i64, floor: Centavos) -> Centavos {
    crate::money::percent_bp(balance, pct_bp).max(floor).min(balance.max(Centavos::ZERO))
}

/// The minimum-payment trap (§4B.4): paying only the minimum each month at `monthly_rate_bp`.
/// Returns (months to clear, total interest), or `None` if it never clears within `max_months`.
pub fn minimum_only_projection(balance: Centavos, monthly_rate_bp: i64, min_pct_bp: i64, floor: Centavos, max_months: u32) -> Option<(u32, Centavos)> {
    let mut bal = balance.max(Centavos::ZERO);
    let mut interest = Centavos::ZERO;
    for m in 1..=max_months {
        if bal.get() == 0 {
            return Some((m - 1, interest));
        }
        let pay = minimum_due(bal, min_pct_bp, floor);
        let (rest, i) = next_month_interest(bal, pay, monthly_rate_bp);
        interest += i;
        bal = rest + i;
        if rest.get() == 0 {
            return Some((m, interest));
        }
    }
    None
}

/// The same balance paid with a fixed amount each month: (months, total interest), or
/// `None` when the payment doesn't even cover the interest.
pub fn fixed_payment_projection(balance: Centavos, monthly_rate_bp: i64, payment: Centavos, max_months: u32) -> Option<(u32, Centavos)> {
    let mut bal = balance.max(Centavos::ZERO);
    let mut interest = Centavos::ZERO;
    for m in 1..=max_months {
        if bal.get() == 0 {
            return Some((m - 1, interest));
        }
        let (rest, i) = next_month_interest(bal, payment, monthly_rate_bp);
        if rest.get() > 0 && i >= payment.min(bal) {
            return None;
        }
        interest += i;
        bal = rest + i;
        if rest.get() == 0 {
            return Some((m, interest));
        }
    }
    None
}

/// A month-by-month payoff: months to clear (`None` if not within `max_months` or the
/// payment never beats the interest), total interest, and the balance at the start of each
/// of the first `path_len` months (for the chart).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payoff {
    pub months: Option<u32>,
    pub interest: Centavos,
    pub path: Vec<Centavos>,
}

/// Pays `pay(balance)` every month, then interest on what's left (§4B.4).
pub fn simulate(balance: Centavos, monthly_rate_bp: i64, pay: impl Fn(Centavos) -> Centavos, max_months: u32, path_len: usize) -> Payoff {
    let mut bal = balance.max(Centavos::ZERO);
    let mut interest = Centavos::ZERO;
    let mut path = vec![bal];
    let mut months = None;
    for m in 1..=max_months {
        if bal.get() == 0 {
            months = Some(m - 1);
            break;
        }
        let p = pay(bal).max(Centavos::ZERO).min(bal);
        let (rest, i) = next_month_interest(bal, p, monthly_rate_bp);
        if rest.get() > 0 && i >= p {
            break; // never clears
        }
        interest += i;
        bal = rest + i;
        if path.len() < path_len {
            path.push(bal);
        }
        if rest.get() == 0 {
            months = Some(m);
            break;
        }
    }
    while path.len() < path_len {
        path.push(if months.is_some() { Centavos::ZERO } else { bal });
    }
    Payoff { months, interest, path }
}

/// The latest statement on or before `today` and its due date: the first `due_day` after
/// the statement date (days past the month's end are clamped).
pub fn latest_statement(today: NaiveDate, statement_day: u32, due_day: u32) -> (NaiveDate, NaiveDate) {
    use crate::calendar::{add_months, clamp_day};
    use chrono::Datelike;
    let this = clamp_day(today.year(), today.month(), statement_day);
    let stmt = if this <= today {
        this
    } else {
        let (y, m) = add_months(today.year(), today.month(), -1);
        clamp_day(y, m, statement_day)
    };
    let same = clamp_day(stmt.year(), stmt.month(), due_day);
    let due = if same > stmt {
        same
    } else {
        let (y, m) = add_months(stmt.year(), stmt.month(), 1);
        clamp_day(y, m, due_day)
    };
    (stmt, due)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulate_matches_the_projections() {
        let p = Centavos::from_pesos;
        let s = simulate(p(26_300), 300, |b| minimum_due(b, 300, p(500)), 1_200, 37);
        assert_eq!(s.path.len(), 37);
        assert_eq!(Some((s.months.unwrap(), s.interest)), minimum_only_projection(p(26_300), 300, 300, p(500), 1_200));
        let f = simulate(p(26_300), 300, |_| p(5_000), 1_200, 37);
        assert_eq!(Some((f.months.unwrap(), f.interest)), fixed_payment_projection(p(26_300), 300, p(5_000), 1_200));
        assert_eq!(*f.path.last().unwrap(), Centavos::ZERO);
        assert_eq!(simulate(p(26_300), 300, |b| b, 12, 3).months, Some(1));
    }

    #[test]
    fn minimum_payment_trap() {
        let p = Centavos::from_pesos;
        // Design: RCBC ₱26,300 at 3% a month, minimum 3% (floor ₱500).
        let (months, interest) = minimum_only_projection(p(26_300), 300, 300, p(500), 1_200).unwrap();
        let (fm, fi) = fixed_payment_projection(p(26_300), 300, p(5_000), 1_200).unwrap();
        assert!(months > 40, "minimum-only takes {months} months");
        assert!(fm <= 7 && fi.get() < interest.get() / 5, "fixed ₱5,000: {fm} months, {fi:?} interest");
        // A payment that only covers the interest never clears.
        assert_eq!(fixed_payment_projection(p(26_300), 300, p(700), 1_200), None);
        assert_eq!(fixed_payment_projection(p(26_300), 300, p(789), 1_200).map(|x| x.0), Some(120));
        assert_eq!(fixed_payment_projection(Centavos::ZERO, 300, p(100), 12), Some((0, Centavos::ZERO)));
    }

    #[test]
    fn latest_statement_and_due() {
        // Design: RCBC statement on the 10th, due the 30th; BPI on the 16th, due the 5th.
        assert_eq!(latest_statement(d(2026, 12, 18), 10, 30), (d(2026, 12, 10), d(2026, 12, 30)));
        assert_eq!(latest_statement(d(2026, 12, 18), 16, 5), (d(2026, 12, 16), d(2027, 1, 5)));
        assert_eq!(latest_statement(d(2026, 12, 9), 10, 30), (d(2026, 11, 10), d(2026, 11, 30)));
        assert_eq!(latest_statement(d(2027, 3, 1), 31, 20), (d(2027, 2, 28), d(2027, 3, 20)));
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn statuses() {
        let bal = Centavos::from_pesos(18_450);
        let min = Centavos::from_pesos(850);
        let due = d(2026, 12, 30);
        let p = Centavos::from_pesos;
        // Paid in full, even before the due date.
        assert_eq!(statement_status(bal, min, due, bal, d(2026, 12, 20)), StatementStatus::PaidInFull);
        // Not due yet: open, even with nothing paid.
        assert_eq!(statement_status(bal, min, due, p(0), d(2026, 12, 30)), StatementStatus::Open);
        // After the due date.
        assert_eq!(statement_status(bal, min, due, p(5_000), d(2026, 12, 31)), StatementStatus::Revolving);
        assert_eq!(statement_status(bal, min, due, min, d(2026, 12, 31)), StatementStatus::Revolving);
        assert_eq!(statement_status(bal, min, due, p(849), d(2026, 12, 31)), StatementStatus::Late);
        assert_eq!(statement_status(bal, min, due, p(0), d(2027, 1, 2)), StatementStatus::Late);
    }

    #[test]
    fn interest_on_what_is_left() {
        let p = Centavos::from_pesos;
        assert_eq!(next_month_interest(p(26_300), p(5_000), 300), (p(21_300), p(639)));
        assert_eq!(next_month_interest(p(26_300), p(30_000), 300), (Centavos::ZERO, Centavos::ZERO));
        assert_eq!(minimum_due(p(26_300), 300, p(500)), p(789));
        assert_eq!(minimum_due(p(10_000), 300, p(500)), p(500));
        assert_eq!(minimum_due(p(300), 300, p(500)), p(300));
    }

    #[test]
    fn zero_balance_statement_is_paid_in_full() {
        assert_eq!(
            statement_status(Centavos::ZERO, Centavos::ZERO, d(2026, 12, 30), Centavos::ZERO, d(2027, 1, 5)),
            StatementStatus::PaidInFull
        );
    }
}
