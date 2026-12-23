//! Safe-to-spend and the daily allowance (PLAN §4A.1, §6 Dashboard).

use crate::money::Centavos;

/// Cash you can spend before the next pay: spendable balances minus dues already
/// promised to bills and loans before then. Can go negative (that is the `act` case).
pub fn safe_to_spend(spendable_balance: Centavos, set_aside: Centavos) -> Centavos {
    spendable_balance - set_aside
}

/// "You can spend about ₱X a day": what's safe ÷ days left (incl. today), rounded down
/// to the centavo so the days never add up to more than what's there. Zero when nothing is left.
pub fn daily_allowance(safe: Centavos, days_left: i64) -> Centavos {
    if days_left <= 0 || safe.get() <= 0 {
        return Centavos::ZERO;
    }
    Centavos(safe.get() / days_left)
}

/// Expected spending by now when there is no learned pace yet: the period budget spread
/// evenly over its days, counting today's elapsed share (`elapsed_permille` of today).
pub fn linear_expected(budget: Centavos, period_days: i64, full_days_elapsed: i64, elapsed_permille_today: i64) -> Centavos {
    if period_days <= 0 || budget.get() <= 0 {
        return Centavos::ZERO;
    }
    let num = budget.get() as i128 * (full_days_elapsed as i128 * 1000 + elapsed_permille_today.clamp(0, 1000) as i128);
    let den = period_days as i128 * 1000;
    Centavos((num / den) as i64)
}

/// Share of a whole in basis points (for drawing bars), clamped to 0–10 000.
pub fn share_bp(part: Centavos, whole: Centavos) -> i64 {
    if whole.get() <= 0 {
        return 0;
    }
    ((part.get().max(0) as i128 * 10_000 / whole.get() as i128).min(10_000)) as i64
}

/// Shares of take-home in basis points (§5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Shares {
    pub needs: i64,
    pub loans: i64,
    pub wants: i64,
    pub saved: i64,
}

/// The current level's targets (§5.3, §5.4): they start from the Level 0 baseline and move
/// one point per level toward the end state (needs ≤ 50%, wants ≤ 20%, savings ≥ 20%),
/// never jumping straight there. Loans use the fixed burden bands.
pub fn level_targets(baseline: Shares, level: u8) -> Shares {
    let step = i64::from(level) * 100;
    Shares {
        needs: (baseline.needs - step).max(5_000),
        loans: 2_000,
        wants: (baseline.wants - step).max(2_000),
        saved: (baseline.saved.max(0) + step).max(100).min(2_000),
    }
}

/// Status of each share against its target: spending lines are ok up to the target, watch
/// to 115%, over beyond (§6A.2); savings are win at the target, ok from 80%, else watch
/// (never red); loans use the burden bands.
pub fn shares_status(actual: Shares, target: Shares) -> [crate::status::Status; 4] {
    use crate::status::{Status, loan_burden_status};
    let spend = |a: i64, t: i64| if a <= t { Status::Ok } else if a * 100 <= t * 115 { Status::Watch } else { Status::Over };
    let save = if actual.saved >= target.saved { Status::Win } else if actual.saved * 100 >= target.saved * 80 { Status::Ok } else { Status::Watch };
    [spend(actual.needs, target.needs), loan_burden_status(actual.loans), spend(actual.wants, target.wants), save]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_move_a_point_per_level() {
        use crate::status::Status;
        let base = Shares { needs: 6_400, loans: 2_900, wants: 500, saved: 200 };
        let t = level_targets(base, 2);
        assert_eq!(t, Shares { needs: 6_200, loans: 2_000, wants: 2_000, saved: 400 });
        assert_eq!(level_targets(base, 7).saved, 900);
        assert_eq!(level_targets(Shares { needs: 5_050, loans: 0, wants: 2_100, saved: 1_950 }, 3), Shares { needs: 5_000, loans: 2_000, wants: 2_000, saved: 2_000 });
        let st = shares_status(Shares { needs: 6_400, loans: 2_900, wants: 1_900, saved: 350 }, t);
        assert_eq!(st, [Status::Watch, Status::Watch, Status::Ok, Status::Ok]);
        let st = shares_status(Shares { needs: 7_200, loans: 4_000, wants: 1_000, saved: 100 }, t);
        assert_eq!(st, [Status::Over, Status::Over, Status::Ok, Status::Watch]);
    }
    use proptest::prelude::*;

    fn p(x: i64) -> Centavos {
        Centavos::from_pesos(x)
    }

    #[test]
    fn safe_and_allowance() {
        assert_eq!(safe_to_spend(p(14_121), p(4_499)), p(9_622));
        assert_eq!(daily_allowance(p(9_622), 15), Centavos(64_146));
        assert_eq!(daily_allowance(p(-50), 3), Centavos::ZERO);
        assert_eq!(daily_allowance(p(100), 0), Centavos::ZERO);
    }

    #[test]
    fn linear_expected_spreads_the_budget() {
        assert_eq!(linear_expected(p(1_600), 16, 1, 500), p(150));
        assert_eq!(linear_expected(p(1_600), 16, 16, 0), p(1_600));
        assert_eq!(share_bp(p(25), p(100)), 2_500);
        assert_eq!(share_bp(p(250), p(100)), 10_000);
    }

    proptest! {
        #[test]
        fn allowance_never_overspends(safe in 0i64..10_000_000_00, days in 1i64..40) {
            let a = daily_allowance(Centavos(safe), days);
            prop_assert!(a.get() * days <= safe);
            prop_assert!(safe - a.get() * days < days);
        }
    }
}
