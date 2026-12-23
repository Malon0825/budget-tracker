//! Paying debts off one at a time (PLAN §10 Phase 3): avalanche (dearest first) against
//! snowball (smallest first), and when each paid-off debt frees its payment.

use crate::money::{Centavos, percent_bp};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Debt {
    pub name: String,
    pub balance: Centavos,
    /// What must be paid each month.
    pub payment: Centavos,
    /// What the debt costs a month, for ranking.
    pub rate_bp: i64,
    /// Interest still added to the balance (a revolving card). A loan's interest is already
    /// inside its total, so paying it early adds nothing and by itself saves nothing.
    pub accrues: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Avalanche,
    Snowball,
    /// Every debt gets only its own payment; nothing rolls over.
    AsIs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The month (1 = this one) each debt is cleared, in the order given.
    pub cleared: Vec<Option<u32>>,
    /// The month the last one is cleared; `None` if some never is.
    pub months: Option<u32>,
    pub interest: Centavos,
}

const MAX_MONTHS: u32 = 600;

/// Each month: interest is added, every debt gets its payment, then `extra` plus the payments
/// of cleared debts go to one debt at a time in `order`.
pub fn plan(debts: &[Debt], extra: Centavos, order: Order) -> Plan {
    let mut left: Vec<Centavos> = debts.iter().map(|d| d.balance.max(Centavos::ZERO)).collect();
    let mut cleared: Vec<Option<u32>> = left.iter().map(|b| (b.get() == 0).then_some(0)).collect();
    let mut queue: Vec<usize> = (0..debts.len()).collect();
    match order {
        Order::Avalanche => queue.sort_by_key(|i| (-debts[*i].rate_bp, debts[*i].balance)),
        Order::Snowball => queue.sort_by_key(|i| (debts[*i].balance, -debts[*i].rate_bp)),
        Order::AsIs => {}
    }
    let budget: Centavos = debts.iter().map(|d| d.payment).sum::<Centavos>() + extra.max(Centavos::ZERO);
    let mut interest = Centavos::ZERO;
    for month in 1..=MAX_MONTHS {
        if left.iter().all(|b| b.get() == 0) {
            break;
        }
        let mut pool = budget;
        for (i, d) in debts.iter().enumerate() {
            if left[i].get() > 0 && d.accrues {
                let add = percent_bp(left[i], d.rate_bp);
                interest += add;
                left[i] += add;
            }
            let pay = d.payment.min(left[i]);
            left[i] = left[i] - pay;
            pool = pool - pay;
        }
        if order != Order::AsIs {
            for &i in &queue {
                let pay = pool.min(left[i]);
                left[i] = left[i] - pay;
                pool = pool - pay;
            }
        }
        for (i, b) in left.iter().enumerate() {
            if b.get() == 0 && cleared[i].is_none() {
                cleared[i] = Some(month);
            }
        }
    }
    let months = cleared.iter().copied().try_fold(0, |m, c| c.map(|c| m.max(c)));
    Plan { cleared, months, interest }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn debt(name: &str, balance: i64, payment: i64, rate_bp: i64, accrues: bool) -> Debt {
        Debt { name: name.into(), balance: Centavos::from_pesos(balance), payment: Centavos::from_pesos(payment), rate_bp, accrues }
    }

    #[test]
    fn as_is_ends_each_loan_on_its_own_schedule() {
        let p = plan(&[debt("a", 9_000, 3_000, 0, false), debt("b", 4_200, 2_100, 0, false)], Centavos::ZERO, Order::AsIs);
        assert_eq!(p.cleared, [Some(3), Some(2)]);
        assert_eq!(p.months, Some(3));
        assert_eq!(p.interest, Centavos::ZERO);
    }

    #[test]
    fn freed_payments_roll_over() {
        // b clears in month 2 and its 2,100 joins a's payment in month 3.
        let ds = [debt("a", 15_000, 3_000, 100, false), debt("b", 4_200, 2_100, 0, false)];
        assert_eq!(plan(&ds, Centavos::ZERO, Order::AsIs).months, Some(5));
        assert_eq!(plan(&ds, Centavos::ZERO, Order::Avalanche).months, Some(4));
    }

    #[test]
    fn avalanche_never_costs_more_than_snowball() {
        let ds = [debt("card", 20_000, 1_000, 300, true), debt("small card", 3_000, 500, 100, true), debt("loan", 10_000, 2_000, 200, false)];
        let extra = Centavos::from_pesos(2_000);
        let (a, s) = (plan(&ds, extra, Order::Avalanche), plan(&ds, extra, Order::Snowball));
        assert!(a.interest < s.interest, "{a:?} {s:?}");
        // Snowball clears the smallest first.
        assert!(s.cleared[1] < s.cleared[0] && s.cleared[1] <= a.cleared[1]);
        // Every centavo is accounted for: principal + interest fits in months × budget.
        let paid = Centavos::from_pesos(33_000) + a.interest;
        assert!(paid.get() <= Centavos::from_pesos(5_500).get() * i64::from(a.months.unwrap()));
    }

    #[test]
    fn a_payment_below_the_interest_never_ends() {
        let p = plan(&[debt("card", 50_000, 1_000, 300, true)], Centavos::ZERO, Order::Avalanche);
        assert_eq!((p.months, p.cleared), (None, vec![None]));
        assert_eq!(plan(&[], Centavos::ZERO, Order::Snowball).months, Some(0));
    }
}
