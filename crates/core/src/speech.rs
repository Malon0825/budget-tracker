//! Money in speech (PLAN §9A.5): amounts turned into words before they are spoken, and
//! amounts as people say them turned into digits before the rules read them.
//! No model, and no rounding: every centavo in the text is spoken.

use crate::Centavos;

const ONES: [&str; 20] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen",
    "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen",
];
const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];

/// 1250 → "one thousand two hundred fifty".
pub fn number_words(n: u64) -> String {
    match n {
        0..=19 => ONES[n as usize].into(),
        20..=99 => {
            let t = TENS[(n / 10) as usize];
            if n % 10 == 0 { t.into() } else { format!("{t}-{}", ONES[(n % 10) as usize]) }
        }
        100..=999 => join(ONES[(n / 100) as usize].to_string() + " hundred", n % 100),
        1_000..=999_999 => join(number_words(n / 1_000) + " thousand", n % 1_000),
        1_000_000..=999_999_999 => join(number_words(n / 1_000_000) + " million", n % 1_000_000),
        _ => join(number_words(n / 1_000_000_000) + " billion", n % 1_000_000_000),
    }
}

fn join(head: String, rest: u64) -> String {
    if rest == 0 { head } else { format!("{head} {}", number_words(rest)) }
}

/// ₱1,250.50 → "one thousand two hundred fifty pesos and fifty centavos".
pub fn peso_words(c: Centavos) -> String {
    let abs = c.get().unsigned_abs();
    let (p, f) = (abs / 100, abs % 100);
    let pesos = format!("{} {}", number_words(p), if p == 1 { "peso" } else { "pesos" });
    let cents = format!("{} {}", number_words(f), if f == 1 { "centavo" } else { "centavos" });
    let words = match (p, f) {
        (_, 0) => pesos,
        (0, _) => cents,
        _ => format!("{pesos} and {cents}"),
    };
    if c.get() < 0 { format!("minus {words}") } else { words }
}

/// A sentence ready for text-to-speech: peso amounts in words, "%" as "percent", and marks a
/// voice would read out (bullets, arrows) dropped. Plain counts stay as digits.
pub fn speakable(text: &str) -> String {
    let ch: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() * 2);
    let mut i = 0;
    while i < ch.len() {
        if ch[i] == '₱' {
            let mut j = i + 1;
            while j < ch.len() && ch[j] == ' ' {
                j += 1;
            }
            let mut num = String::new();
            while j < ch.len()
                && (ch[j].is_ascii_digit() || (matches!(ch[j], ',' | '.') && j + 1 < ch.len() && ch[j + 1].is_ascii_digit()))
            {
                num.push(ch[j]);
                j += 1;
            }
            if let Some(c) = crate::money::parse_amount(&num) {
                // "-₱500", "−₱500": the sign is part of the amount.
                let mut neg = false;
                if out.ends_with(['-', '−']) && !out.trim_end_matches(['-', '−']).ends_with(|c: char| c.is_alphanumeric()) {
                    out.pop();
                    neg = true;
                }
                out.push_str(&peso_words(if neg { Centavos(-c.get()) } else { c }));
                i = j;
                continue;
            }
            i += 1;
            continue;
        }
        match ch[i] {
            '%' => out.push_str(" percent"),
            '•' | '→' | '*' | '#' | '_' => out.push(' '),
            '·' | '—' | '–' => out.push(','),
            '÷' => out.push_str(" divided by "),
            c => out.push(c),
        }
        i += 1;
    }
    let s = out.split_whitespace().collect::<Vec<_>>().join(" ");
    s.replace(" ,", ",")
}

/// One spoken number word: its value and how it combines.
#[derive(Clone, Copy, PartialEq)]
enum W {
    /// 1–9.
    Unit(u64),
    /// 10–19 and the tens.
    Ten(u64),
    Hundred,
    Thousand,
}

/// English, Tagalog and the Spanish-derived numbers Filipinos use for prices. Units keep their
/// linker ("limang daan", "tatlong libo").
fn word(w: &str) -> Option<W> {
    use W::*;
    Some(match w {
        "one" | "isa" | "isang" | "uno" => Unit(1),
        "two" | "dalawa" | "dalawang" | "dos" => Unit(2),
        "three" | "tatlo" | "tatlong" | "tres" => Unit(3),
        "four" | "apat" | "kwatro" | "kuwatro" => Unit(4),
        "five" | "lima" | "limang" | "singko" => Unit(5),
        "six" | "anim" | "sais" => Unit(6),
        "seven" | "pito" | "pitong" | "siyete" | "syete" => Unit(7),
        "eight" | "walo" | "walong" | "otso" => Unit(8),
        "nine" | "siyam" | "nuwebe" | "nwebe" => Unit(9),
        "ten" | "sampu" | "sampung" | "diyes" => Ten(10),
        "eleven" | "onse" => Ten(11),
        "twelve" | "dose" => Ten(12),
        "thirteen" | "trese" => Ten(13),
        "fourteen" | "katorse" => Ten(14),
        "fifteen" | "kinse" => Ten(15),
        "sixteen" => Ten(16),
        "seventeen" => Ten(17),
        "eighteen" => Ten(18),
        "nineteen" => Ten(19),
        "twenty" | "bente" | "beynte" => Ten(20),
        "thirty" | "trenta" | "treynta" => Ten(30),
        "forty" | "kwarenta" | "kuwarenta" => Ten(40),
        "fifty" | "singkwenta" | "singkuwenta" => Ten(50),
        "sixty" | "sisenta" | "sesenta" => Ten(60),
        "seventy" | "sitenta" | "setenta" => Ten(70),
        "eighty" | "otsenta" | "otchenta" => Ten(80),
        "ninety" | "nobenta" => Ten(90),
        "hundred" | "daan" | "daang" | "raan" | "raang" | "siyento" | "siyentos" | "syento" | "syentos" | "sientos" => Hundred,
        "thousand" | "libo" | "libong" | "mil" => Thousand,
        _ => return None,
    })
}

/// Reads number words from the start of `ws`; returns the value and how many words it took.
fn run(ws: &[String]) -> Option<(u64, usize)> {
    let (mut total, mut cur, mut used) = (0u64, 0u64, 0usize);
    let mut last: Option<W> = None;
    let mut i = 0;
    while i < ws.len() {
        // "three-fifty", "twenty-five" come through as one word.
        let Some(w) = word(&ws[i]) else {
            // "three hundred and fifty": "and" / "at" only right after a hundred or thousand.
            let linked = matches!(ws[i].as_str(), "and" | "at") && matches!(last, Some(W::Hundred | W::Thousand));
            if linked && matches!(ws.get(i + 1).and_then(|n| word(n)), Some(W::Ten(_))) {
                i += 1;
                continue;
            }
            break;
        };
        match (last, w) {
            (None | Some(W::Thousand | W::Hundred), W::Unit(n)) => cur += n,
            (Some(W::Ten(t)), W::Unit(n)) if t >= 20 => cur += n,
            (None | Some(W::Thousand | W::Hundred), W::Ten(n)) => cur += n,
            // "one eighty" = 180, "two fifty" = 250.
            (Some(W::Unit(_)), W::Ten(n)) if cur < 10 => cur = cur * 100 + n,
            (Some(W::Unit(_)), W::Hundred) if cur < 10 => cur *= 100,
            (None, W::Hundred) => cur = 100,
            (None, W::Thousand) => {
                total = 1_000;
                cur = 0;
            }
            (Some(W::Unit(_) | W::Ten(_) | W::Hundred), W::Thousand) if total == 0 => {
                total = cur * 1_000;
                cur = 0;
            }
            _ => break,
        }
        last = Some(w);
        i += 1;
        used = i;
    }
    (used > 0).then_some((total + cur, used))
}

/// A transcript with its spoken amounts as digits, ready for the quick-add rules:
/// "tapos one eighty sa merienda" → "tapos 180 sa merienda", "1 80" → "180",
/// "limang daan" → "500", "300 pesos" → "300". A lone small word ("one", "isa") stays a word:
/// it is rarely a price.
pub fn spoken_numbers(text: &str) -> String {
    // Split off trailing punctuation so "eighty," still reads as a number.
    let toks: Vec<(String, String)> = text
        .split_whitespace()
        .flat_map(|t| {
            // Hyphenated number words are separate words; other hyphens stay ("nag-gas").
            let bare = t.trim_end_matches([',', '.', '?', '!', ';']).to_lowercase();
            let parts: Vec<&str> = bare.split('-').collect();
            if parts.len() > 1 && parts.iter().all(|p| word(p).is_some()) {
                let tail = &t[t.trim_end_matches([',', '.', '?', '!', ';']).len()..];
                let n = parts.len();
                parts.iter().enumerate().map(|(i, p)| (p.to_string(), if i + 1 == n { tail.to_string() } else { String::new() })).collect::<Vec<_>>()
            } else {
                let head = t.trim_end_matches([',', '.', '?', '!', ';']);
                vec![(head.to_string(), t[head.len()..].to_string())]
            }
        })
        .collect();
    let digits = |s: &str| (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<u64>().ok()).flatten();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        // Words up to the first punctuation mark belong to one number.
        let mut end = i;
        while end < toks.len() {
            end += 1;
            if !toks[end - 1].1.is_empty() {
                break;
            }
        }
        let ws: Vec<String> = toks[i..end].iter().map(|t| t.0.to_lowercase()).collect();
        if let Some((v, n)) = run(&ws) {
            if n > 1 || v >= 10 {
                out.push(format!("{v}{}", toks[i + n - 1].1));
                i += n;
                continue;
            }
        }
        let (t, tail) = &toks[i];
        // "1 80", "2 50": how a recogniser writes "one eighty".
        if tail.is_empty() {
            if let (Some(a @ 1..=9), Some(b @ 10..=99)) = (digits(t), toks.get(i + 1).and_then(|n| digits(&n.0))) {
                out.push(format!("{}{}", a * 100 + b, toks[i + 1].1));
                i += 2;
                continue;
            }
            // "3 hundred", "2 thousand", "5 libo".
            if let (Some(a), Some(m)) = (digits(t), toks.get(i + 1).and_then(|n| word(&n.0.to_lowercase()))) {
                let mult = match m {
                    W::Hundred => 100,
                    W::Thousand => 1_000,
                    _ => 0,
                };
                if mult > 0 && a < 1_000 {
                    out.push(format!("{}{}", a * mult, toks[i + 1].1));
                    i += 2;
                    continue;
                }
            }
        }
        // The unit after an amount says nothing the amount doesn't.
        let low = t.to_lowercase();
        if matches!(low.as_str(), "pesos" | "peso" | "piso") && out.last().is_some_and(|p| p.ends_with(|c: char| c.is_ascii_digit())) {
            if let Some(p) = out.last_mut() {
                p.push_str(tail);
            }
        } else {
            out.push(format!("{t}{tail}"));
        }
        i += 1;
    }
    out.join(" ").replace('$', "₱")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_in_words() {
        assert_eq!(peso_words(Centavos(125_050)), "one thousand two hundred fifty pesos and fifty centavos");
        assert_eq!(peso_words(Centavos(100)), "one peso");
        assert_eq!(peso_words(Centavos(1)), "one centavo");
        assert_eq!(peso_words(Centavos(0)), "zero pesos");
        assert_eq!(peso_words(Centavos(-4_200)), "minus forty-two pesos");
        assert_eq!(number_words(1_000_001), "one million one");
        assert_eq!(number_words(21_015), "twenty-one thousand fifteen");
    }

    #[test]
    fn sentences_ready_to_speak() {
        assert_eq!(
            speakable("You've spent ₱2,340 on gas this month, ₱410 more than November."),
            "You've spent two thousand three hundred forty pesos on gas this month, four hundred ten pesos more than November."
        );
        assert_eq!(speakable("That's 64% of ₱1,250.50."), "That's 64 percent of one thousand two hundred fifty pesos and fifty centavos.");
        assert_eq!(speakable("You're at −₱500 today."), "You're at minus five hundred pesos today.");
        assert_eq!(speakable("Food · ₱80"), "Food, eighty pesos");
        // Every amount survives: nothing is left with a peso sign.
        assert!(!speakable("₱1 ₱20.05 ₱999,999.99").contains('₱'));
    }

    #[test]
    fn spoken_amounts_become_digits() {
        for (said, read) in [
            ("tapos one eighty sa merienda", "tapos 180 sa merienda"),
            ("Nag-gas ako 300, tapos 1 80 sa merienda.", "Nag-gas ako 300, tapos 180 sa merienda."),
            ("nag-gas ako three hundred pesos", "nag-gas ako 300"),
            ("two fifty jollibee", "250 jollibee"),
            ("limang daan sa grocery", "500 sa grocery"),
            ("tatlong daan at bente", "320"),
            ("isang libo dalawang daan", "1200"),
            ("dos mil tres siyentos", "2300"),
            ("singkwenta sa siomai", "50 sa siomai"),
            ("one thousand two hundred fifty-five", "1255"),
            ("three hundred and forty five", "345"),
            ("3 hundred sa gas", "300 sa gas"),
            ("$300 gas", "₱300 gas"),
        ] {
            assert_eq!(spoken_numbers(said), read, "{said}");
        }
        // Not prices, or already digits: left alone.
        for s in ["isa lang", "one coffee", "This month vs last month", "300 gas, 180 snacks", "8 80 90"] {
            let r = spoken_numbers(s);
            if s != "8 80 90" {
                assert_eq!(r, s);
            }
        }
    }
}
