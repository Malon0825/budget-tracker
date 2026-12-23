//! Fuel economy from fill-ups (PLAN §4A.4): kilometres between two full tanks, over the fuel
//! that went in after the first one.

use crate::money::Centavos;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fill {
    pub odometer_km: Option<i64>,
    pub milliliters: Option<i64>,
    pub cost: Centavos,
    pub full: bool,
}

/// Full tank to full tank.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leg {
    pub km: i64,
    pub milliliters: i64,
    pub cost: Centavos,
}

impl Leg {
    /// Kilometres per litre, in tenths.
    pub fn km_per_liter_x10(&self) -> i64 {
        if self.milliliters <= 0 { 0 } else { (self.km * 10_000 + self.milliliters / 2) / self.milliliters }
    }

    pub fn cost_per_km(&self) -> Centavos {
        if self.km <= 0 { Centavos::ZERO } else { Centavos((self.cost.get() + self.km / 2) / self.km) }
    }
}

/// Legs in time order. A fill-up without litres breaks its leg (the fuel isn't known), and so
/// does an odometer that doesn't go up.
pub fn legs(fills: &[Fill]) -> Vec<Leg> {
    let mut out = Vec::new();
    let mut start: Option<i64> = None;
    let (mut ml, mut cost, mut known) = (0, Centavos::ZERO, true);
    for f in fills {
        match f.milliliters {
            Some(v) if v > 0 => ml += v,
            _ => known = false,
        }
        cost += f.cost;
        if let (true, Some(odo)) = (f.full, f.odometer_km) {
            if let (Some(s), true) = (start, known) {
                if odo > s && ml > 0 {
                    out.push(Leg { km: odo - s, milliliters: ml, cost });
                }
            }
            start = Some(odo);
            (ml, cost, known) = (0, Centavos::ZERO, true);
        }
    }
    out
}

/// All legs together.
pub fn total(legs: &[Leg]) -> Option<Leg> {
    (!legs.is_empty()).then(|| Leg {
        km: legs.iter().map(|l| l.km).sum(),
        milliliters: legs.iter().map(|l| l.milliliters).sum(),
        cost: legs.iter().map(|l| l.cost).sum(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(odo: i64, ml: Option<i64>, pesos: i64, full: bool) -> Fill {
        Fill { odometer_km: Some(odo), milliliters: ml, cost: Centavos::from_pesos(pesos), full }
    }

    #[test]
    fn partial_fills_count_toward_the_next_full_tank() {
        let l = legs(&[fill(1_000, Some(4_000), 400, true), fill(1_090, Some(1_000), 100, false), fill(1_200, Some(4_000), 420, true)]);
        assert_eq!(l, [Leg { km: 200, milliliters: 5_000, cost: Centavos::from_pesos(520) }]);
        assert_eq!(l[0].km_per_liter_x10(), 400);
        assert_eq!(l[0].cost_per_km(), Centavos(260));
    }

    #[test]
    fn unknown_litres_or_a_wrong_odometer_break_a_leg() {
        assert!(legs(&[fill(1_000, Some(4_000), 400, true), fill(1_100, None, 100, false), fill(1_200, Some(4_000), 420, true)]).is_empty());
        assert!(legs(&[fill(1_000, Some(4_000), 400, true), fill(900, Some(4_000), 420, true)]).is_empty());
        assert_eq!(total(&[]), None);
    }
}
