//! Shared costs: mine / hers / split (PLAN §4A.2, §8). Budgets use `my_share_amount`;
//! account balances use the full amount.

use serde::{Deserialize, Serialize};

use crate::money::{Centavos, percent_bp};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ShareMode {
    /// All of it is mine (the default, PLAN §11 #9).
    Mine,
    /// All of it is my partner's; nothing counts in my budget.
    Partner,
    /// I carry `my_bp` basis points of it (5000 = 50/50).
    Split { my_bp: u16 },
}

impl ShareMode {
    pub const HALF: ShareMode = ShareMode::Split { my_bp: 5_000 };

    pub fn db_tag(self) -> &'static str {
        match self {
            ShareMode::Mine => "mine",
            ShareMode::Partner => "partner",
            ShareMode::Split { .. } => "split",
        }
    }
}

/// My part of an expense. An odd centavo in a split goes to me, so I never under-count
/// what I spent. Out-of-range percentages are clamped to 0–100%.
pub fn my_share(amount: Centavos, mode: ShareMode) -> Centavos {
    match mode {
        ShareMode::Mine => amount,
        ShareMode::Partner => Centavos::ZERO,
        ShareMode::Split { my_bp } => percent_bp(amount, i64::from(my_bp.min(10_000))),
    }
}

/// What the partner carries: always `amount - my_share`, so the two add up exactly.
pub fn partner_share(amount: Centavos, mode: ShareMode) -> Centavos {
    amount - my_share(amount, mode)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn modes() {
        let a = Centavos::from_pesos(140);
        assert_eq!(my_share(a, ShareMode::Mine), a);
        assert_eq!(my_share(a, ShareMode::Partner), Centavos::ZERO);
        assert_eq!(my_share(a, ShareMode::HALF), Centavos::from_pesos(70));
        assert_eq!(my_share(a, ShareMode::Split { my_bp: 7_000 }), Centavos::from_pesos(98));
    }

    #[test]
    fn odd_centavo_goes_to_me() {
        assert_eq!(my_share(Centavos(101), ShareMode::HALF), Centavos(51));
        assert_eq!(partner_share(Centavos(101), ShareMode::HALF), Centavos(50));
    }

    #[test]
    fn clamps_bad_percentages() {
        assert_eq!(my_share(Centavos(500), ShareMode::Split { my_bp: 20_000 }), Centavos(500));
    }

    proptest! {
        #[test]
        fn shares_add_up(amount in 0i64..1_000_000_000, bp in 0u16..=10_000) {
            let a = Centavos(amount);
            let m = ShareMode::Split { my_bp: bp };
            prop_assert_eq!(my_share(a, m) + partner_share(a, m), a);
            prop_assert!(my_share(a, m) >= Centavos::ZERO && my_share(a, m) <= a);
        }
    }
}
