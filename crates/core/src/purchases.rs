//! Fuel fill-ups (§4A.4) and online orders (§4A.5): the small sums behind them.

use crate::money::Centavos;

/// Liters as typed ("2.9", "3", "2.345") → milliliters, no floats. At most 3 decimals.
pub fn parse_liters(input: &str) -> Option<i64> {
    let t = input.trim();
    if t.is_empty() {
        return None;
    }
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    if frac.len() > 3 || !whole.chars().all(|c| c.is_ascii_digit()) || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if whole.is_empty() && frac.is_empty() {
        return None;
    }
    let w: i64 = if whole.is_empty() { 0 } else { whole.parse().ok()? };
    if w > 1_000 {
        return None;
    }
    let mut f = frac.to_string();
    while f.len() < 3 {
        f.push('0');
    }
    let ml = w * 1_000 + f.parse::<i64>().ok()?;
    (ml > 0).then_some(ml)
}

/// Price per liter in centavos, rounded half up: `amount × 1000 / ml`.
pub fn price_per_liter(amount: Centavos, ml: i64) -> Option<Centavos> {
    if ml <= 0 || amount.is_negative() {
        return None;
    }
    let num = amount.get() as i128 * 1_000;
    let ml = ml as i128;
    Some(Centavos(((num * 2 + ml) / (ml * 2)) as i64))
}

/// Item price of an order from what was paid: `paid − shipping + discount`.
/// `None` when the parts don't add up (shipping larger than paid plus discount).
pub fn items_total(paid: Centavos, shipping: Centavos, discount: Centavos) -> Option<Centavos> {
    if paid.is_negative() || shipping.is_negative() || discount.is_negative() {
        return None;
    }
    let items = paid.checked_sub(shipping)?.checked_add(discount)?;
    (!items.is_negative()).then_some(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liters() {
        assert_eq!(parse_liters("2.9"), Some(2_900));
        assert_eq!(parse_liters("3"), Some(3_000));
        assert_eq!(parse_liters(".5"), Some(500));
        assert_eq!(parse_liters("2.3456"), None);
        assert_eq!(parse_liters("0"), None);
        assert_eq!(parse_liters("abc"), None);
    }

    #[test]
    fn price() {
        // Design: ₱300 for 2.9 L → ₱103.45/L.
        assert_eq!(price_per_liter(Centavos::from_pesos(300), 2_900), Some(Centavos(10_345)));
        assert_eq!(price_per_liter(Centavos::from_pesos(300), 0), None);
    }

    #[test]
    fn order_items() {
        let p = Centavos::from_pesos;
        assert_eq!(items_total(p(450), p(50), p(30)), Some(p(430)));
        assert_eq!(items_total(p(40), p(50), p(0)), None);
    }
}
