//! Learned pace (PLAN §6A.2, §9B.1): how much of a pay period's spending is normally done
//! by a given day, learned from past periods, with a p25–p75 "safe corridor".
//! Shares are basis points of the period total (10 000 = all of it), integers only.

use crate::money::Centavos;
use crate::status::{Status, pace_status};

/// Profile resolution: pay periods are stretched or squeezed onto this many slots.
pub const SLOTS: usize = 16;
/// Periods needed before the profile is trusted (until then: Learning).
pub const MIN_PERIODS: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaceProfile {
    /// Median cumulative share by the end of each slot, non-decreasing, ends at 10 000.
    pub cum_bp: [i64; SLOTS],
    pub p25_bp: [i64; SLOTS],
    pub p75_bp: [i64; SLOTS],
    pub periods: usize,
}

/// Cumulative share at the end of each slot for one period's daily spending.
fn period_curve(daily: &[Centavos]) -> Option<[i64; SLOTS]> {
    let n = daily.len();
    let total: i64 = daily.iter().map(|d| d.get().max(0)).sum();
    if n == 0 || total <= 0 {
        return None;
    }
    let mut cum = Vec::with_capacity(n);
    let mut run = 0i64;
    for d in daily {
        run += d.get().max(0);
        cum.push(run);
    }
    let mut out = [0i64; SLOTS];
    for (s, slot) in out.iter_mut().enumerate() {
        // Slot s ends at fraction (s+1)/SLOTS of the period: interpolate between days, in permille.
        let pos = (s as i64 + 1) * n as i64 * 1000 / SLOTS as i64; // day-units × 1000
        let whole = (pos / 1000) as usize;
        let frac = pos % 1000;
        let before = if whole == 0 { 0 } else { cum[(whole - 1).min(n - 1)] };
        let next = cum[whole.min(n - 1)];
        let value = before as i128 * 1000 + (next - before) as i128 * frac as i128;
        *slot = (value * 10_000 / (total as i128 * 1000)) as i64;
    }
    out[SLOTS - 1] = 10_000;
    Some(out)
}

fn quantile(sorted: &[i64], q_permille: usize) -> i64 {
    let i = (sorted.len() - 1) * q_permille / 1000;
    sorted[i]
}

/// Learns the profile from past periods (each a list of daily spending). `None` until
/// there are at least `MIN_PERIODS` periods with spending.
pub fn learn(periods: &[Vec<Centavos>]) -> Option<PaceProfile> {
    let curves: Vec<[i64; SLOTS]> = periods.iter().filter_map(|p| period_curve(p)).collect();
    if curves.len() < MIN_PERIODS {
        return None;
    }
    let mut cum = [0i64; SLOTS];
    let mut p25 = [0i64; SLOTS];
    let mut p75 = [0i64; SLOTS];
    for s in 0..SLOTS {
        let mut v: Vec<i64> = curves.iter().map(|c| c[s]).collect();
        v.sort_unstable();
        cum[s] = quantile(&v, 500);
        p25[s] = quantile(&v, 250);
        p75[s] = quantile(&v, 750);
    }
    // Medians per slot can dip; keep the curve non-decreasing.
    for s in 1..SLOTS {
        cum[s] = cum[s].max(cum[s - 1]);
        p25[s] = p25[s].max(p25[s - 1]);
        p75[s] = p75[s].max(p75[s - 1]);
    }
    Some(PaceProfile { cum_bp: cum, p25_bp: p25, p75_bp: p75, periods: curves.len() })
}

/// Share of the period expected to be spent at `elapsed_permille` of the period (0–1000).
pub fn expected_share_bp(curve: &[i64; SLOTS], elapsed_permille: i64) -> i64 {
    let e = elapsed_permille.clamp(0, 1000);
    let pos = e * SLOTS as i64; // slot-units × 1000
    let whole = (pos / 1000) as usize;
    let frac = pos % 1000;
    let before = if whole == 0 { 0 } else { curve[(whole - 1).min(SLOTS - 1)] };
    if whole >= SLOTS {
        return curve[SLOTS - 1];
    }
    before + (curve[whole] - before) * frac / 1000
}

/// Expected spending by now for a period budget, from the learned curve.
pub fn expected_by_now(profile: &PaceProfile, budget: Centavos, elapsed_permille: i64) -> Centavos {
    let bp = expected_share_bp(&profile.cum_bp, elapsed_permille);
    crate::money::percent_bp(budget, bp)
}

/// The safe corridor (p25–p75) by now, for drawing.
pub fn corridor_by_now(profile: &PaceProfile, budget: Centavos, elapsed_permille: i64) -> (Centavos, Centavos) {
    (
        crate::money::percent_bp(budget, expected_share_bp(&profile.p25_bp, elapsed_permille)),
        crate::money::percent_bp(budget, expected_share_bp(&profile.p75_bp, elapsed_permille)),
    )
}

/// Where the period will end at this pace: spent ÷ expected share so far.
pub fn forecast_total(profile: &PaceProfile, spent: Centavos, elapsed_permille: i64) -> Option<Centavos> {
    let share = expected_share_bp(&profile.cum_bp, elapsed_permille);
    if share <= 0 {
        return None;
    }
    Some(Centavos((spent.get() as i128 * 10_000 / share as i128) as i64))
}

/// The full status of a budget (§6A.2): pace by the learned curve (with expected-by-now
/// taken as the budget's learned share, the pace bands are also the forecast bands: Watch
/// finishes up to 15% over, Over beyond), `act` when safe-to-spend would go below zero before
/// the next pay or a due date isn't covered. Without a profile it is `learn`.
pub fn budget_status(
    profile: Option<&PaceProfile>,
    spent: Centavos,
    budget: Centavos,
    elapsed_permille: i64,
    safe_after_dues: Centavos,
    due_uncovered: bool,
) -> Status {
    if safe_after_dues.is_negative() || due_uncovered {
        return Status::Act;
    }
    let Some(p) = profile else { return Status::Learn };
    pace_status(spent, expected_by_now(p, budget, elapsed_permille))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i64) -> Centavos {
        Centavos::from_pesos(x)
    }

    /// A front-loaded period: half the spending in the first 3 of 15 days.
    fn front_loaded() -> Vec<Centavos> {
        let mut v = vec![p(1_000); 3];
        v.extend(vec![p(250); 12]);
        v
    }

    #[test]
    fn needs_two_periods() {
        assert!(learn(&[front_loaded()]).is_none());
        assert!(learn(&[front_loaded(), vec![p(0); 15]]).is_none());
        assert!(learn(&[front_loaded(), front_loaded()]).is_some());
    }

    #[test]
    fn learns_the_payday_bulge() {
        let prof = learn(&[front_loaded(), front_loaded(), front_loaded()]).unwrap();
        assert_eq!(prof.cum_bp[SLOTS - 1], 10_000);
        assert!(prof.cum_bp.windows(2).all(|w| w[0] <= w[1]));
        // After 3 of 15 days (200‰) about half is normally gone.
        let share = expected_share_bp(&prof.cum_bp, 200);
        assert!((4_800..=5_200).contains(&share), "share {share}");
        // So ₱2,700 spent of a ₱6,000 budget by day 3 is on track, not over.
        assert_eq!(budget_status(Some(&prof), p(2_700), p(6_000), 200, p(5_000), false), Status::Ok);
        // An even spread would have called it Over (₱3,000 vs ₱1,200 expected).
        assert_eq!(pace_status(p(3_000), p(1_200)), Status::Over);
    }

    #[test]
    fn act_rule_and_learning() {
        let prof = learn(&[front_loaded(), front_loaded()]).unwrap();
        assert_eq!(budget_status(Some(&prof), p(100), p(6_000), 500, p(-1), false), Status::Act);
        assert_eq!(budget_status(Some(&prof), p(100), p(6_000), 500, p(10), true), Status::Act);
        assert_eq!(budget_status(None, p(100), p(6_000), 500, p(10), false), Status::Learn);
        // Well under pace = Ahead.
        assert_eq!(budget_status(Some(&prof), p(1_000), p(6_000), 500, p(4_000), false), Status::Win);
    }

    #[test]
    fn forecast_matches_the_bands() {
        let even = vec![p(400); 15];
        let prof = learn(&[even.clone(), even]).unwrap();
        // Halfway, ₱3,300 of ₱6,000: pace 110% → Watch, finishing about ₱6,600.
        assert_eq!(budget_status(Some(&prof), p(3_300), p(6_000), 500, p(2_000), false), Status::Watch);
        assert_eq!(forecast_total(&prof, p(3_300), 500), Some(p(6_600)));
        assert_eq!(budget_status(Some(&prof), p(3_600), p(6_000), 500, p(2_000), false), Status::Over);
        let (lo, hi) = corridor_by_now(&prof, p(6_000), 500);
        assert!(lo <= hi);
    }
}
