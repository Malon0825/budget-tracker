//! Money as integer centavos (`i64`), never floats (PLAN §8).

use std::fmt;
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

/// An amount of Philippine pesos stored as whole centavos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Centavos(pub i64);

impl Centavos {
    pub const ZERO: Centavos = Centavos(0);

    /// Whole pesos to centavos. Panics on overflow (amounts that large are a bug).
    pub const fn from_pesos(pesos: i64) -> Self {
        match pesos.checked_mul(100) {
            Some(c) => Centavos(c),
            None => panic!("peso amount overflows i64 centavos"),
        }
    }

    pub const fn get(self) -> i64 {
        self.0
    }

    pub const fn is_negative(self) -> bool {
        self.0 < 0
    }

    pub fn checked_add(self, other: Centavos) -> Option<Centavos> {
        self.0.checked_add(other.0).map(Centavos)
    }

    pub fn checked_sub(self, other: Centavos) -> Option<Centavos> {
        self.0.checked_sub(other.0).map(Centavos)
    }

    /// Format as `₱1,234` when there are no centavos, else `₱1,234.50`.
    /// Negative amounts get a leading minus: `-₱45`.
    pub fn format_peso(self) -> String {
        let neg = self.0 < 0;
        let abs = self.0.unsigned_abs();
        let pesos = abs / 100;
        let cents = abs % 100;
        let mut out = String::with_capacity(16);
        if neg {
            out.push('-');
        }
        out.push('₱');
        out.push_str(&group_thousands(pesos));
        if cents != 0 {
            out.push('.');
            out.push_str(&format!("{cents:02}"));
        }
        out
    }
}

fn group_thousands(n: u64) -> String {
    let digits = n.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

impl fmt::Display for Centavos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format_peso())
    }
}

impl Add for Centavos {
    type Output = Centavos;
    fn add(self, rhs: Centavos) -> Centavos {
        Centavos(self.0.checked_add(rhs.0).expect("centavo overflow"))
    }
}

impl Sub for Centavos {
    type Output = Centavos;
    fn sub(self, rhs: Centavos) -> Centavos {
        Centavos(self.0.checked_sub(rhs.0).expect("centavo overflow"))
    }
}

impl AddAssign for Centavos {
    fn add_assign(&mut self, rhs: Centavos) {
        *self = *self + rhs;
    }
}

impl SubAssign for Centavos {
    fn sub_assign(&mut self, rhs: Centavos) {
        *self = *self - rhs;
    }
}

impl Neg for Centavos {
    type Output = Centavos;
    fn neg(self) -> Centavos {
        Centavos(self.0.checked_neg().expect("centavo overflow"))
    }
}

impl std::iter::Sum for Centavos {
    fn sum<I: Iterator<Item = Centavos>>(iter: I) -> Centavos {
        iter.fold(Centavos::ZERO, |a, b| a + b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_whole_pesos_with_grouping() {
        assert_eq!(Centavos::from_pesos(0).format_peso(), "₱0");
        assert_eq!(Centavos::from_pesos(45).format_peso(), "₱45");
        assert_eq!(Centavos::from_pesos(1_250).format_peso(), "₱1,250");
        assert_eq!(Centavos::from_pesos(10_335).format_peso(), "₱10,335");
        assert_eq!(Centavos::from_pesos(1_000_000).format_peso(), "₱1,000,000");
    }

    #[test]
    fn formats_centavos_and_negatives() {
        assert_eq!(Centavos(125_050).format_peso(), "₱1,250.50");
        assert_eq!(Centavos(5).format_peso(), "₱0.05");
        assert_eq!(Centavos(-4_500).format_peso(), "-₱45");
        assert_eq!(Centavos(i64::MIN + 1).format_peso().starts_with("-₱92,233,720,368,547,758"), true);
    }

    #[test]
    fn arithmetic_is_exact() {
        let a = Centavos(10);
        let b = Centavos(20);
        assert_eq!(a + b, Centavos(30));
        assert_eq!(b - a, Centavos(10));
        assert_eq!([a, b, Centavos(70)].into_iter().sum::<Centavos>(), Centavos(100));
        assert_eq!(Centavos(i64::MAX).checked_add(Centavos(1)), None);
    }
}

/// Parses what the user typed: "250", "1,250", "₱1,250.5", "0.75". At most two decimals;
/// no sign, no exponent. Returns `None` for anything else, or above ₱100,000,000.
pub fn parse_amount(input: &str) -> Option<Centavos> {
    let t: String = input.trim().trim_start_matches('₱').chars().filter(|c| *c != ',' && *c != ' ').collect();
    if t.is_empty() {
        return None;
    }
    let (whole, frac) = match t.split_once('.') {
        Some((w, f)) => (w, f),
        None => (t.as_str(), ""),
    };
    if frac.len() > 2 || !whole.chars().all(|c| c.is_ascii_digit()) || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if whole.is_empty() && frac.is_empty() {
        return None;
    }
    let w: i64 = if whole.is_empty() { 0 } else { whole.parse().ok()? };
    if w > 100_000_000 {
        return None;
    }
    let f: i64 = match frac.len() {
        0 => 0,
        1 => frac.parse::<i64>().ok()? * 10,
        _ => frac.parse().ok()?,
    };
    Some(Centavos(w * 100 + f))
}

/// Splits `total` into parts proportional to `weights`, so the parts add up to `total`
/// to the centavo (largest-remainder method). Zero or empty weights give all zeros,
/// except that a non-zero total with all-zero weights returns `None`.
///
/// Used for allocations, side-income splits and spreading discounts across items.
pub fn split_by_weights(total: Centavos, weights: &[u64]) -> Option<Vec<Centavos>> {
    if weights.is_empty() {
        return if total.0 == 0 { Some(Vec::new()) } else { None };
    }
    let sum: u128 = weights.iter().map(|&w| w as u128).sum();
    if sum == 0 {
        return if total.0 == 0 { Some(vec![Centavos::ZERO; weights.len()]) } else { None };
    }
    let neg = total.0 < 0;
    let t = total.0.unsigned_abs() as u128;
    let mut parts: Vec<u128> = Vec::with_capacity(weights.len());
    let mut rems: Vec<(u128, usize)> = Vec::with_capacity(weights.len());
    for (i, &w) in weights.iter().enumerate() {
        let num = t * w as u128;
        parts.push(num / sum);
        rems.push((num % sum, i));
    }
    let given: u128 = parts.iter().sum();
    let mut left = t - given;
    // Largest remainder first; ties go to the earlier item, so results are deterministic.
    rems.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for &(_, i) in &rems {
        if left == 0 {
            break;
        }
        parts[i] += 1;
        left -= 1;
    }
    Some(
        parts
            .into_iter()
            .map(|p| {
                let v = p as i64;
                Centavos(if neg { -v } else { v })
            })
            .collect(),
    )
}

/// `amount × bp / 10 000`, rounded half away from zero. `bp` is basis points (1% = 100).
pub fn percent_bp(amount: Centavos, bp: i64) -> Centavos {
    let num = amount.0 as i128 * bp as i128;
    let q = num / 10_000;
    let r = num % 10_000;
    let adj = if r.abs() * 2 >= 10_000 { num.signum() } else { 0 };
    Centavos((q + adj) as i64)
}

/// A typed percent ("2.5", "2.5%", "0.25") → basis points (250, 250, 25). At most two
/// decimals, at most 100%.
pub fn parse_percent_bp(input: &str) -> Option<i64> {
    let t = input.trim().trim_end_matches('%').trim();
    let (w, f) = t.split_once('.').unwrap_or((t, ""));
    if t.is_empty() || f.len() > 2 || !w.chars().all(|c| c.is_ascii_digit()) || !f.chars().all(|c| c.is_ascii_digit()) || (w.is_empty() && f.is_empty()) {
        return None;
    }
    let whole: i64 = if w.is_empty() { 0 } else { w.parse().ok()? };
    let frac: i64 = match f.len() { 0 => 0, 1 => f.parse::<i64>().ok()? * 10, _ => f.parse().ok()? };
    let bp = whole.checked_mul(100)? + frac;
    (bp <= 10_000).then_some(bp)
}

/// Whole percents of each part in the total, adding up to exactly 100 (largest remainder).
/// All zero when nothing was spent. Negative parts count as zero.
pub fn whole_percents(parts: &[Centavos]) -> Vec<i64> {
    let w: Vec<u64> = parts.iter().map(|p| p.get().max(0) as u64).collect();
    if w.iter().all(|x| *x == 0) {
        return vec![0; parts.len()];
    }
    split_by_weights(Centavos(100), &w).map(|v| v.into_iter().map(|c| c.get()).collect()).unwrap_or_else(|| vec![0; parts.len()])
}

#[cfg(test)]
mod percent_tests {
    use super::*;

    #[test]
    fn percents_parse() {
        assert_eq!(parse_percent_bp("2.5"), Some(250));
        assert_eq!(parse_percent_bp("2.5%"), Some(250));
        assert_eq!(parse_percent_bp(".25"), Some(25));
        assert_eq!(parse_percent_bp("101"), None);
        assert_eq!(parse_percent_bp("1.234"), None);
        assert_eq!(parse_percent_bp(""), None);
    }

    #[test]
    fn percents_add_to_100() {
        let p = whole_percents(&[Centavos(333), Centavos(333), Centavos(334)]);
        assert_eq!(p.iter().sum::<i64>(), 100);
        assert_eq!(whole_percents(&[Centavos(0), Centavos(0)]), vec![0, 0]);
        assert_eq!(whole_percents(&[Centavos(750), Centavos(250)]), vec![75, 25]);
    }
}

#[cfg(test)]
mod split_tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn splits_evenly_and_hands_out_leftover_centavos() {
        let parts = split_by_weights(Centavos(100), &[1, 1, 1]).unwrap();
        assert_eq!(parts, vec![Centavos(34), Centavos(33), Centavos(33)]);
        let parts = split_by_weights(Centavos(1_000_000), &[10, 35, 30, 25]).unwrap();
        assert_eq!(parts, vec![Centavos(100_000), Centavos(350_000), Centavos(300_000), Centavos(250_000)]);
    }

    #[test]
    fn split_edge_cases() {
        assert_eq!(split_by_weights(Centavos(0), &[]), Some(vec![]));
        assert_eq!(split_by_weights(Centavos(5), &[]), None);
        assert_eq!(split_by_weights(Centavos(5), &[0, 0]), None);
        assert_eq!(split_by_weights(Centavos(-101), &[1, 1]).unwrap(), vec![Centavos(-51), Centavos(-50)]);
    }

    #[test]
    fn parses_typed_amounts() {
        assert_eq!(parse_amount("250"), Some(Centavos(25_000)));
        assert_eq!(parse_amount("₱1,250.5"), Some(Centavos(125_050)));
        assert_eq!(parse_amount(" 0.75 "), Some(Centavos(75)));
        assert_eq!(parse_amount(".5"), Some(Centavos(50)));
        assert_eq!(parse_amount("12."), Some(Centavos(1_200)));
        for bad in ["", ".", "-5", "1.234", "1e3", "abc", "100000001"] {
            assert_eq!(parse_amount(bad), None, "{bad}");
        }
    }

    #[test]
    fn percent_rounds_half_away_from_zero() {
        assert_eq!(percent_bp(Centavos(1_000), 1_250), Centavos(125));
        assert_eq!(percent_bp(Centavos(1), 5_000), Centavos(1));
        assert_eq!(percent_bp(Centavos(-1), 5_000), Centavos(-1));
        assert_eq!(percent_bp(Centavos(3), 3_333), Centavos(1));
    }

    proptest! {
        // PLAN §12.4 M1: allocation sums equal the total to the centavo.
        #[test]
        fn split_always_sums_to_total(total in -10_000_000_000i64..10_000_000_000i64,
                                      weights in proptest::collection::vec(0u64..100_000, 1..12)) {
            prop_assume!(weights.iter().any(|&w| w > 0));
            let parts = split_by_weights(Centavos(total), &weights).unwrap();
            prop_assert_eq!(parts.len(), weights.len());
            prop_assert_eq!(parts.iter().copied().sum::<Centavos>(), Centavos(total));
            // No part is more than one centavo away from its exact share.
            let sum: f64 = weights.iter().map(|&w| w as f64).sum();
            for (p, &w) in parts.iter().zip(&weights) {
                let exact = total as f64 * w as f64 / sum;
                prop_assert!((p.0 as f64 - exact).abs() <= 1.0 + 1e-6 * exact.abs());
            }
        }
    }
}
