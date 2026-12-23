//! The number guard (PLAN §9A.5, §12.1 rule 3): every number in a model's reply must be one
//! Rust supplied. A reply with any other number is replaced by the template.

use budget_core::Centavos;

/// The numbers a reply may use.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// Money, exact. A reply may write it to the centavo or rounded to the peso.
    pub amounts: Vec<Centavos>,
    /// Plain counts, days, percents (as written, e.g. 64 for "64%").
    pub numbers: Vec<i64>,
}

impl Facts {
    pub fn amount(mut self, c: Centavos) -> Self {
        self.amounts.push(c);
        self
    }
    pub fn number(mut self, n: i64) -> Self {
        self.numbers.push(n);
        self
    }

    /// Every number in a sentence Rust wrote: a template's own numbers are facts by definition.
    pub fn from_text(text: &str) -> Self {
        let mut f = Facts::default();
        for n in numbers_in(text) {
            if n.money {
                f.amounts.push(Centavos(n.hundredths));
            } else if n.hundredths % 100 == 0 {
                f.numbers.push(n.hundredths / 100);
            } else {
                f.amounts.push(Centavos(n.hundredths));
            }
        }
        f
    }

    /// Both sets of facts.
    pub fn with(mut self, other: &Facts) -> Self {
        self.amounts.extend_from_slice(&other.amounts);
        self.numbers.extend_from_slice(&other.numbers);
        self
    }
}

/// One number as written in text: its value in hundredths and whether it had a peso sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    pub hundredths: i64,
    pub money: bool,
}

/// All numbers in `text`: "₱1,234.50", "PHP 300", "64%", "3", "2.5". Digits inside words
/// (e.g. "Q4", "3rd") count too: a model shouldn't invent those either.
pub fn numbers_in(text: &str) -> Vec<Found> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        // Peso sign or PHP just before (allowing one space)?
        let before: String = chars[i.saturating_sub(5)..i].iter().collect();
        let money = before.trim_end().ends_with('₱') || before.to_ascii_uppercase().trim_end().ends_with("PHP") || before.trim_end().ends_with("P") && before.trim_end().len() == 1;
        let mut j = i;
        let mut s = String::new();
        while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == ',' || chars[j] == '.') {
            // A trailing "." or "," is punctuation.
            if (chars[j] == ',' || chars[j] == '.') && !(j + 1 < chars.len() && chars[j + 1].is_ascii_digit()) {
                break;
            }
            s.push(chars[j]);
            j += 1;
        }
        let clean: String = s.chars().filter(|c| *c != ',').collect();
        let (whole, frac) = clean.split_once('.').unwrap_or((&clean, ""));
        let w: i64 = whole.parse().unwrap_or(0);
        let f: i64 = match frac.len() {
            0 => 0,
            1 => frac.parse::<i64>().unwrap_or(0) * 10,
            _ => frac[..2].parse::<i64>().unwrap_or(0),
        };
        out.push(Found { hundredths: w.saturating_mul(100).saturating_add(f), money });
        i = j;
    }
    out
}

fn allowed(f: &Found, facts: &Facts) -> bool {
    let money_ok = facts.amounts.iter().any(|a| {
        let c = a.get();
        // Exact to the centavo, or rounded to the whole peso as screens show it.
        f.hundredths == c || f.hundredths == ((c + 50).div_euclid(100)) * 100
    });
    let number_ok = facts.numbers.iter().any(|n| f.hundredths == n * 100);
    if f.money { money_ok } else { money_ok || number_ok }
}

/// `Ok(reply)` when every number in it is a fact; otherwise `Err(template)`, the safe text.
pub fn check<'a>(reply: &'a str, facts: &Facts, template: &'a str) -> Result<&'a str, &'a str> {
    if numbers_in(reply).iter().all(|f| allowed(f, facts)) { Ok(reply) } else { Err(template) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i64) -> Centavos {
        Centavos::from_pesos(x)
    }

    #[test]
    fn finds_numbers() {
        let f = numbers_in("You spent ₱1,234.50 today, 64% of the budget, over 3 days.");
        assert_eq!(f, vec![
            Found { hundredths: 123_450, money: true },
            Found { hundredths: 6_400, money: false },
            Found { hundredths: 300, money: false },
        ]);
        assert_eq!(numbers_in("PHP 300 left.")[0], Found { hundredths: 30_000, money: true });
    }

    #[test]
    fn passes_facts_and_rejects_inventions() {
        let facts = Facts::default().amount(p(9_622)).amount(Centavos(73_550)).number(15).number(64);
        let tpl = "₱9,622 safe to spend.";
        // Exact, rounded to the peso, plain counts and percents from the facts: fine.
        assert!(check("You have ₱9,622 for 15 days; today ₱735.50, or ₱736 rounded. 64% done.", &facts, tpl).is_ok());
        // An invented amount, a changed one, or an unknown count → the template.
        assert_eq!(check("You can spend ₱10,000 safely.", &facts, tpl), Err(tpl));
        assert_eq!(check("You have ₱9,623.", &facts, tpl), Err(tpl));
        assert_eq!(check("That's 3 weeks.", &facts, tpl), Err(tpl));
        // A plain number can't pass as money unless it is a money fact.
        assert_eq!(check("You have ₱15.", &facts, tpl), Err(tpl));
        // A template's own numbers are facts.
        let t = Facts::from_text("Safe: ₱9,622 for 15 days, until Dec 30.");
        assert!(check("₱9,622 left, 15 days to Dec 30.", &t, tpl).is_ok());
        assert!(check("₱9,622 left, 16 days.", &t, tpl).is_err());
        // No numbers at all is fine.
        assert!(check("Nice, a no-spend day!", &facts, tpl).is_ok());
    }
}
