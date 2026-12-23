//! The status language (PLAN §6A): one token, icon and word per state, used everywhere.

use serde::Serialize;

use crate::money::Centavos;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Win,
    Ok,
    Watch,
    Over,
    Act,
    Set,
    Learn,
}

impl Status {
    pub fn icon(self) -> &'static str {
        match self {
            Status::Win => "★",
            Status::Ok => "✓",
            Status::Watch => "!",
            Status::Over => "▲",
            Status::Act => "✕",
            Status::Set => "🔒",
            Status::Learn => "…",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Status::Win => "Ahead",
            Status::Ok => "On track",
            Status::Watch => "Watch",
            Status::Over => "Over",
            Status::Act => "Act now",
            Status::Set => "Set aside",
            Status::Learn => "Learning",
        }
    }
}

/// Spending judged by pace (§6A.2): spent ÷ expected-by-now.
/// ≤ 0.85 win, ≤ 1.00 ok, ≤ 1.15 watch, above that over. Nothing expected yet = learn.
pub fn pace_status(spent: Centavos, expected: Centavos) -> Status {
    if expected.get() <= 0 {
        return if spent.get() <= 0 { Status::Learn } else { Status::Over };
    }
    // Integer comparison: spent / expected ≤ k/100  ⇔  100·spent ≤ k·expected.
    let s = spent.get() as i128 * 100;
    let e = expected.get() as i128;
    if s <= 85 * e {
        Status::Win
    } else if s <= 100 * e {
        Status::Ok
    } else if s <= 115 * e {
        Status::Watch
    } else {
        Status::Over
    }
}

/// Loan burden (all loan payments ÷ take-home), in basis points (§5.3).
pub fn loan_burden_status(burden_bp: i64) -> Status {
    if burden_bp <= 2_000 {
        Status::Ok
    } else if burden_bp <= 3_600 {
        Status::Watch
    } else {
        Status::Over
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i64) -> Centavos {
        Centavos::from_pesos(x)
    }

    #[test]
    fn pace_thresholds() {
        assert_eq!(pace_status(p(85), p(100)), Status::Win);
        assert_eq!(pace_status(Centavos(8_501), p(100)), Status::Ok);
        assert_eq!(pace_status(p(100), p(100)), Status::Ok);
        assert_eq!(pace_status(p(115), p(100)), Status::Watch);
        assert_eq!(pace_status(Centavos(11_501), p(100)), Status::Over);
        assert_eq!(pace_status(p(0), p(0)), Status::Learn);
        assert_eq!(pace_status(p(5), p(0)), Status::Over);
    }

    #[test]
    fn loan_burden_bands() {
        assert_eq!(loan_burden_status(2_000), Status::Ok);
        assert_eq!(loan_burden_status(2_001), Status::Watch);
        assert_eq!(loan_burden_status(3_600), Status::Watch);
        assert_eq!(loan_burden_status(3_601), Status::Over);
    }

    #[test]
    fn every_status_has_icon_and_word() {
        for s in [Status::Win, Status::Ok, Status::Watch, Status::Over, Status::Act, Status::Set, Status::Learn] {
            assert!(!s.icon().is_empty() && !s.word().is_empty());
        }
    }
}
