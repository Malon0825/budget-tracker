//! Goal ladder rules (PLAN §5.4), scored by calendar month: unlocks, misses that never
//! demote, one skip token per quarter, a smaller step and a fresh start after two misses
//! in a row, a pause after a missed debt due date, rollover and partly-filled levels.

use serde::{Deserialize, Serialize};

use crate::money::{Centavos, percent_bp};

/// How a level is passed, from the §5.4 table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnlockRule {
    /// N months in a row on target (Level 1: 2).
    InARow(u8),
    /// At least `need` of the last `of` months (Level 3: 2 of 3).
    OfLast { need: u8, of: u8 },
    /// The target is reached and held for N months (Levels 2, 5).
    HoldFor(u8),
    /// The condition itself is the unlock (Levels 4, 6); the month's result says so.
    Condition,
    /// Level 7 is the top.
    Top,
}

pub fn unlock_rule(level: u8) -> UnlockRule {
    match level {
        0 => UnlockRule::Condition,
        1 => UnlockRule::InARow(2),
        2 | 5 => UnlockRule::HoldFor(1),
        3 => UnlockRule::OfLast { need: 2, of: 3 },
        4 | 6 => UnlockRule::Condition,
        _ => UnlockRule::Top,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Month {
    /// The month's target was met (for hold levels: the balance stayed at the target).
    Met,
    Missed,
    /// A debt due date was missed: costs real money and hits the credit record.
    DueMissed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ladder {
    pub level: u8,
    /// Month results on the current level, oldest first (kept for "11 of the last 12").
    pub history: Vec<Month>,
    pub misses_in_a_row: u8,
    pub skip_tokens: u8,
    /// After a missed due date: no unlock until one clean month.
    pub paused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    LevelUp(u8),
    /// Two misses in a row: offer a smaller next step and a fresh start at the next payroll.
    OfferSmallerStep,
    SkipUsed,
    /// Missed due date: urgent alert, unlocks paused.
    DuePaused,
    PauseLifted,
}

impl Ladder {
    pub fn new(level: u8) -> Self {
        Ladder { level, history: Vec::new(), misses_in_a_row: 0, skip_tokens: 1, paused: false }
    }

    /// One skip token per quarter (call on the first month of a quarter).
    pub fn new_quarter(&mut self) {
        self.skip_tokens = 1;
    }

    /// "N of the last M months" for the progress line; never "streak broken".
    pub fn met_of_last(&self, m: usize) -> (usize, usize) {
        let tail = &self.history[self.history.len().saturating_sub(m)..];
        (tail.iter().filter(|x| **x == Month::Met).count(), tail.len())
    }

    fn unlocked(&self) -> bool {
        let h = &self.history;
        match unlock_rule(self.level) {
            UnlockRule::InARow(n) | UnlockRule::HoldFor(n) => h.len() >= n as usize && h[h.len() - n as usize..].iter().all(|x| *x == Month::Met),
            UnlockRule::OfLast { need, of } => {
                let tail = &h[h.len().saturating_sub(of as usize)..];
                tail.iter().filter(|x| **x == Month::Met).count() >= need as usize
            }
            UnlockRule::Condition => h.last() == Some(&Month::Met),
            UnlockRule::Top => false,
        }
    }

    /// Records a month. `use_skip`: the user spends a skip token on a missed month, which
    /// then neither counts as a miss nor breaks a run. Misses never lower the level.
    pub fn record(&mut self, month: Month, use_skip: bool) -> Vec<Event> {
        let mut ev = Vec::new();
        match month {
            Month::DueMissed => {
                self.paused = true;
                self.misses_in_a_row = self.misses_in_a_row.saturating_add(1);
                self.history.push(Month::DueMissed);
                ev.push(Event::DuePaused);
            }
            Month::Missed if use_skip && self.skip_tokens > 0 => {
                self.skip_tokens -= 1;
                ev.push(Event::SkipUsed);
                return ev;
            }
            Month::Missed => {
                self.misses_in_a_row = self.misses_in_a_row.saturating_add(1);
                self.history.push(Month::Missed);
            }
            Month::Met => {
                self.misses_in_a_row = 0;
                self.history.push(Month::Met);
                if self.paused {
                    // One clean month lifts the pause; it also counts toward the unlock.
                    self.paused = false;
                    ev.push(Event::PauseLifted);
                }
            }
        }
        if self.misses_in_a_row >= 2 && month != Month::Met {
            ev.push(Event::OfferSmallerStep);
        }
        if !self.paused && self.unlocked() {
            self.level = (self.level + 1).min(7);
            self.history.clear();
            self.misses_in_a_row = 0;
            ev.push(Event::LevelUp(self.level));
        }
        ev
    }
}

/// The smaller step offered after two misses: 15% lower, never below `floor`, never zero.
pub fn smaller_target(target: Centavos, floor: Centavos) -> Centavos {
    let lower = target - percent_bp(target, 1_500);
    lower.max(floor).max(Centavos(1)).min(target)
}

/// First savings-rate target: baseline + 1 point, with a floor of 1% (§5.4); later steps
/// add 1–2 points and never jump past `end_bp` (20%).
pub fn next_savings_target_bp(current_bp: i64, first: bool, end_bp: i64) -> i64 {
    let step = if first { 100 } else { 150 };
    (current_bp.max(0) + step).max(100).min(end_bp)
}

/// When a debt closes, its old payment rolls into the goal, so spending money doesn't shrink.
pub fn rollover(goal_per_pay: Centavos, closed_installment_per_pay: Centavos) -> Centavos {
    goal_per_pay + closed_installment_per_pay.max(Centavos::ZERO)
}

/// New levels open partly filled: what's above the last target counts toward the next.
pub fn head_start(saved: Centavos, last_target: Centavos) -> Centavos {
    (saved - last_target).max(Centavos::ZERO)
}

/// Emergency fund used for a real emergency: paydays to refill at the level's rate.
pub fn refill_paydays(gap: Centavos, per_payday: Centavos) -> Option<u32> {
    if gap.get() <= 0 {
        return Some(0);
    }
    if per_payday.get() <= 0 {
        return None;
    }
    u32::try_from((gap.get() + per_payday.get() - 1) / per_payday.get()).ok()
}

/// Windfalls go up the ladder: at least half (default 50%, editable) to the current goal.
/// Returns (to the goal, free to use). The goal's part is rounded up to the centavo.
pub fn split_windfall(amount: Centavos, to_goal_bp: i64) -> (Centavos, Centavos) {
    let bp = to_goal_bp.clamp(5_000, 10_000) as i128;
    let a = amount.get().max(0) as i128;
    let goal = Centavos(((a * bp + 9_999) / 10_000) as i64);
    (goal, Centavos(a as i64) - goal)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i64) -> Centavos {
        Centavos::from_pesos(x)
    }

    #[test]
    fn level1_needs_two_clean_months_in_a_row() {
        let mut l = Ladder::new(1);
        assert!(l.record(Month::Met, false).is_empty());
        assert_eq!(l.record(Month::Met, false), vec![Event::LevelUp(2)]);
        assert_eq!(l.level, 2);
        assert!(l.history.is_empty());
    }

    #[test]
    fn misses_never_demote_and_two_offer_a_smaller_step() {
        let mut l = Ladder::new(3);
        assert!(l.record(Month::Missed, false).is_empty());
        assert_eq!(l.record(Month::Missed, false), vec![Event::OfferSmallerStep]);
        assert_eq!(l.level, 3);
        assert_eq!(l.met_of_last(12), (0, 2));
        // Level 3 is 2 of the last 3: two Mets after a miss unlock it.
        l.record(Month::Met, false);
        assert_eq!(l.record(Month::Met, false), vec![Event::LevelUp(4)]);
    }

    #[test]
    fn skip_token_once_per_quarter() {
        let mut l = Ladder::new(1);
        l.record(Month::Met, false);
        assert_eq!(l.record(Month::Missed, true), vec![Event::SkipUsed]);
        // The skipped month doesn't break the run: the next Met completes 2 in a row.
        assert_eq!(l.record(Month::Met, false), vec![Event::LevelUp(2)]);
        let mut l = Ladder::new(1);
        l.skip_tokens = 0;
        assert!(l.record(Month::Missed, true).is_empty());
        assert_eq!(l.misses_in_a_row, 1);
        l.new_quarter();
        assert_eq!(l.skip_tokens, 1);
    }

    #[test]
    fn missed_due_pauses_until_a_clean_month() {
        let mut l = Ladder::new(2);
        assert_eq!(l.record(Month::DueMissed, false), vec![Event::DuePaused]);
        assert!(l.paused);
        // Hold-for-1: the clean month lifts the pause and, being Met, unlocks.
        assert_eq!(l.record(Month::Met, false), vec![Event::PauseLifted, Event::LevelUp(3)]);
        let mut l = Ladder::new(1);
        l.record(Month::Met, false);
        l.record(Month::DueMissed, false);
        assert_eq!(l.record(Month::Met, false), vec![Event::PauseLifted]);
        assert_eq!(l.level, 1);
    }

    #[test]
    fn top_level_stays() {
        let mut l = Ladder::new(7);
        l.record(Month::Met, false);
        assert_eq!(l.level, 7);
    }

    #[test]
    fn amounts() {
        assert_eq!(smaller_target(p(9_000), p(1_000)), p(7_650));
        assert_eq!(smaller_target(p(1_000), p(1_000)), p(1_000));
        assert_eq!(smaller_target(Centavos(1), Centavos::ZERO), Centavos(1));
        assert_eq!(next_savings_target_bp(500, true, 2_000), 600);
        assert_eq!(next_savings_target_bp(0, true, 2_000), 100);
        assert_eq!(next_savings_target_bp(1_950, false, 2_000), 2_000);
        assert_eq!(rollover(p(1_200), p(2_100)), p(3_300));
        assert_eq!(head_start(p(9_500), p(9_000)), p(500));
        assert_eq!(head_start(p(8_000), p(9_000)), Centavos::ZERO);
        assert_eq!(refill_paydays(p(3_000), p(1_200)), Some(3));
        assert_eq!(refill_paydays(p(3_000), Centavos::ZERO), None);
        assert_eq!(split_windfall(Centavos(3_35001), 5_000), (Centavos(1_67501), Centavos(1_67500)));
        assert_eq!(split_windfall(p(1_000), 1_000), (p(500), p(500)));
    }
}
