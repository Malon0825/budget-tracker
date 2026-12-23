//! Payday plan (PLAN §5.2, §9B.1): when pay arrives, give every peso a job, saving first.
//! Order: bills and dues matched to this pay → the goal transfer → needs until the next
//! pay → wants → unassigned (zero-based: the goal is ₱0 unassigned).

use crate::money::{Centavos, split_by_weights};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub bills: Centavos,
    pub goal: Centavos,
    pub needs: Centavos,
    pub wants: Centavos,
    pub unassigned: Centavos,
    /// The pay doesn't cover the bills matched to it (the `act` case).
    pub short: Centavos,
}

/// `needs_budget` and `wants_budget` are the learned budgets until the next pay; what the
/// pay can't fund is cut from wants first, then needs, never from bills. The goal comes
/// before needs and wants (pay yourself first) but is cut back if bills alone use the pay.
pub fn plan(pay: Centavos, bills: Centavos, goal: Centavos, needs_budget: Centavos, wants_budget: Centavos) -> Plan {
    let pay = pay.max(Centavos::ZERO);
    let bills_paid = bills.min(pay);
    let short = bills - bills_paid;
    let mut left = pay - bills_paid;
    let goal = goal.max(Centavos::ZERO).min(left);
    left -= goal;
    let needs = needs_budget.max(Centavos::ZERO).min(left);
    left -= needs;
    let wants = wants_budget.max(Centavos::ZERO).min(left);
    left -= wants;
    Plan { bills: bills_paid, goal, needs, wants, unassigned: left, short: short.max(Centavos::ZERO) }
}

/// Spreads the unassigned rest over goal / needs / wants by weights, to the centavo.
pub fn assign_rest(mut p: Plan, weights: [u64; 3]) -> Plan {
    if p.unassigned.get() <= 0 {
        return p;
    }
    if let Some(parts) = split_by_weights(p.unassigned, &weights) {
        p.goal += parts[0];
        p.needs += parts[1];
        p.wants += parts[2];
        p.unassigned = Centavos::ZERO;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn p(x: i64) -> Centavos {
        Centavos::from_pesos(x)
    }

    #[test]
    fn saving_first_then_budgets() {
        let r = plan(p(17_500), p(6_450), p(1_200), p(6_000), p(2_500));
        assert_eq!((r.bills, r.goal, r.needs, r.wants), (p(6_450), p(1_200), p(6_000), p(2_500)));
        assert_eq!(r.unassigned, p(1_350));
        let r = assign_rest(r, [1, 0, 0]);
        assert_eq!((r.goal, r.unassigned), (p(2_550), Centavos::ZERO));
    }

    #[test]
    fn short_pay_cuts_wants_then_needs_never_bills() {
        let r = plan(p(10_000), p(6_450), p(1_200), p(3_000), p(2_500));
        assert_eq!((r.goal, r.needs, r.wants, r.unassigned), (p(1_200), p(2_350), Centavos::ZERO, Centavos::ZERO));
        let r = plan(p(5_000), p(6_450), p(1_200), p(3_000), p(2_500));
        assert_eq!((r.bills, r.short, r.goal), (p(5_000), p(1_450), Centavos::ZERO));
    }

    proptest! {
        #[test]
        fn every_centavo_has_a_job(pay in 0i64..10_000_000, bills in 0i64..10_000_000, goal in 0i64..1_000_000,
                                   needs in 0i64..5_000_000, wants in 0i64..5_000_000, w in prop::array::uniform3(0u64..10)) {
            let r = plan(Centavos(pay), Centavos(bills), Centavos(goal), Centavos(needs), Centavos(wants));
            prop_assert_eq!(r.bills + r.goal + r.needs + r.wants + r.unassigned, Centavos(pay));
            let r2 = assign_rest(r.clone(), w);
            prop_assert_eq!(r2.bills + r2.goal + r2.needs + r2.wants + r2.unassigned, Centavos(pay));
        }
    }
}
