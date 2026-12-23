//! Receipt reading (PLAN §9A.3): OCR boxes → rows → Philippine receipt rules → validation →
//! discounts spread across items to the centavo. The model only labels rows later (row
//! pointers and categories); every amount here comes from the OCR text, and every check is
//! arithmetic in Rust. A failed check names the field to highlight on the confirm screen.

use chrono::NaiveDate;

use crate::Centavos;
use crate::money::parse_amount;

/// One recognised text box, in image pixels (ML Kit Text Recognition line boxes).
#[derive(Debug, Clone, PartialEq)]
pub struct OcrBox {
    pub text: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Turns the boxes of a tilted photo level again. `degrees` is the text's angle (clockwise, as
/// ML Kit reports it). The boxes are upright rectangles around tilted lines, so on a wide
/// receipt a lean of 2° is enough to put a price on its neighbour's row.
pub fn level(boxes: &[OcrBox], degrees: f64) -> Vec<OcrBox> {
    if !(0.2..=20.0).contains(&degrees.abs()) {
        return boxes.to_vec();
    }
    let (sin, cos) = degrees.to_radians().sin_cos();
    boxes
        .iter()
        .map(|b| {
            let (w, h) = (b.w as f64, b.h as f64);
            let (cx, cy) = (b.x as f64 + w / 2.0, b.y as f64 + h / 2.0);
            // The line's own length and height inside its upright rectangle.
            let c2 = cos * cos - sin * sin;
            let len = ((w * cos - h * sin.abs()) / c2).max(1.0);
            let tall = ((h * cos - w * sin.abs()) / c2).max(h * 0.2).max(1.0);
            let (x, y) = (cx * cos + cy * sin, cy * cos - cx * sin);
            OcrBox {
                text: b.text.clone(),
                x: (x - len / 2.0).round() as i32,
                y: (y - tall / 2.0).round() as i32,
                w: len.round() as i32,
                h: tall.round() as i32,
            }
        })
        .collect()
}

/// Boxes on one printed line, left to right.
pub fn rows(boxes: &[OcrBox]) -> Vec<String> {
    let mut b: Vec<&OcrBox> = boxes.iter().filter(|b| !b.text.trim().is_empty()).collect();
    b.sort_by_key(|b| (b.y + b.h / 2, b.x));
    let mut lines: Vec<Vec<&OcrBox>> = Vec::new();
    for bx in b {
        let mid = bx.y + bx.h / 2;
        // Same line when the centre falls inside the line's first box's vertical span.
        match lines.last_mut() {
            Some(l) if (l[0].y..=l[0].y + l[0].h).contains(&mid) => l.push(bx),
            _ => lines.push(vec![bx]),
        }
    }
    lines
        .into_iter()
        .map(|mut l| {
            l.sort_by_key(|b| b.x);
            l.iter().map(|b| b.text.trim()).collect::<Vec<_>>().join(" ")
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Row index in `rows`, for the model's labels and the confirm screen.
    pub row: usize,
    pub name: String,
    pub qty: u32,
    pub amount: Centavos,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Total,
    Items,
    Vat,
    Change,
    Date,
    /// Liters × price per liter doesn't come to the fuel amount.
    Fuel,
}

/// A fuel line's liters and pump price ("XTRA ADVANCE 3.254L @ 61.45   200.00").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fuel {
    pub row: usize,
    pub milliliters: i64,
    pub price_per_liter: Centavos,
    pub amount: Centavos,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub merchant: Option<String>,
    pub date: Option<NaiveDate>,
    pub receipt_no: Option<String>,
    pub items: Vec<Item>,
    pub total: Option<Centavos>,
    pub vatable: Option<Centavos>,
    pub vat: Option<Centavos>,
    pub vat_exempt: Option<Centavos>,
    /// Senior citizen / PWD and other discounts, as positive amounts.
    pub discount: Centavos,
    pub cash: Option<Centavos>,
    pub change: Option<Centavos>,
    pub fuel: Option<Fuel>,
    /// How it was paid when the receipt says ("gcash", "maya", "card"; "cash" when it shows
    /// cash tendered), to pick the account.
    pub payment: Option<&'static str>,
    /// Fields that failed a check, to highlight.
    pub bad: Vec<Field>,
}

/// The last amount on a line ("1,250.00", "P45.50", "45.00 V").
fn trailing_amount(line: &str) -> Option<Centavos> {
    let toks: Vec<&str> = line.split_whitespace().collect();
    for t in toks.iter().rev().take(3) {
        let t = t.trim_start_matches(['₱', 'P', 'p']).trim_end_matches(['V', 'v', 'X', 'x', 'Z', 'z', 'E', 'e', '*']);
        let t = t.trim_start_matches('-').trim_start_matches('(').trim_end_matches(')');
        if t.contains('.') && t.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') {
            if let Some(a) = parse_amount(t) {
                return Some(a);
            }
        }
    }
    None
}

/// "3.254L", "3.254LTR", "3.254 L" (the unit as its own token is handled by the caller).
fn liters(tok: &str) -> Option<i64> {
    let t = tok.to_ascii_uppercase();
    let num = ["LTRS", "LTR", "LI", "L"].iter().find_map(|u| t.strip_suffix(u))?;
    let (w, f) = num.split_once('.')?;
    if w.is_empty() || f.is_empty() || f.len() > 3 || !w.chars().chain(f.chars()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let f = format!("{f:0<3}");
    Some(w.parse::<i64>().ok()? * 1000 + f.parse::<i64>().ok()?)
}

/// Liters and the price after "@" on a fuel line.
fn fuel_in(line: &str) -> Option<(i64, Centavos)> {
    let toks: Vec<&str> = line.split_whitespace().collect();
    let ml = toks.iter().enumerate().find_map(|(i, t)| {
        liters(t).or_else(|| (toks.get(i + 1).is_some_and(|u| u.eq_ignore_ascii_case("l")) && t.contains('.')).then(|| liters(&format!("{t}L"))).flatten())
    })?;
    let at = toks.iter().position(|t| *t == "@")?;
    let raw = toks.get(at + 1)?.trim_start_matches(['₱', 'P']);
    // Pumps print liters to three decimals or the price per liter as "/L"; a "COKE 1.5L
    // 2 @ 85.00" line is a bottle, not fuel.
    let per_liter = raw.to_ascii_uppercase().ends_with("/L");
    let three = toks.iter().any(|t| liters(t).is_some() && t.split_once('.').is_some_and(|(_, f)| f.trim_end_matches(|c: char| c.is_alphabetic()).len() == 3));
    if !per_liter && !three {
        return None;
    }
    let p = raw.trim_end_matches("/L").trim_end_matches("/l");
    let price = parse_amount(p).filter(|p| p.get() > 0)?;
    Some((ml, price))
}

fn wallet(l: &str) -> Option<&'static str> {
    let w = l.split_whitespace().next()?;
    match w.trim_end_matches(':') {
        "gcash" => Some("gcash"),
        "maya" | "paymaya" => Some("maya"),
        "shopeepay" => Some("shopeepay"),
        "card" | "visa" | "mastercard" | "credit" | "debit" => Some("card"),
        _ => None,
    }
}

fn has(line: &str, words: &[&str]) -> bool {
    // Padded so " tin " matches the word only (not "tinapay").
    let l = format!(" {} ", line.to_ascii_lowercase());
    words.iter().any(|w| l.contains(w))
}

const NOT_ITEMS: &[&str] = &[
    "total", "vat", "cash", "change", "tender", "discount", "sc/pwd", "senior", "pwd", "amount due", "balance",
    "gcash", "maya", "card", "zero rated", "zero-rated", "exempt", "subtotal", "sub-total", "items", "qty", " tin ", "tin:",
    "or no", "si no", "invoice", "points", "rounding", "service charge",
];

/// A totals, tax, payment or change line rather than a purchased item (for a model's item
/// list, which sometimes copies those lines in).
pub fn is_summary_label(label: &str) -> bool {
    let l = label.to_ascii_lowercase();
    l.trim().is_empty() || has(&l, NOT_ITEMS) || wallet(&l).is_some() || l.trim_start().starts_with("less")
}

/// The first date on a line, in the forms PH receipts print.
pub fn date_in(line: &str) -> Option<NaiveDate> {
    // ML Kit sometimes splits a date at a slash ("12/18/ 2026" on the owner's phone).
    dated_word(line).or_else(|| dated_word(&line.replace("/ ", "/").replace(" /", "/")))
}

fn dated_word(line: &str) -> Option<NaiveDate> {
    for tok in line.split_whitespace() {
        let t = tok.trim_matches(|c: char| !c.is_ascii_digit() && c != '/' && c != '-');
        for f in ["%m/%d/%Y", "%m-%d-%Y", "%Y-%m-%d", "%m/%d/%y", "%Y/%m/%d"] {
            if let Ok(d) = NaiveDate::parse_from_str(t, f) {
                return Some(d);
            }
        }
    }
    None
}

/// Reads the rows with the PH rules, then checks the arithmetic against `today`.
pub fn read(rows: &[String], today: NaiveDate) -> Receipt {
    let mut r = Receipt {
        merchant: rows.iter().find(|l| l.chars().any(|c| c.is_alphabetic())).map(|l| l.trim().to_string()),
        date: None,
        receipt_no: None,
        items: Vec::new(),
        total: None,
        vatable: None,
        vat: None,
        vat_exempt: None,
        discount: Centavos::ZERO,
        cash: None,
        change: None,
        fuel: None,
        payment: None,
        bad: Vec::new(),
    };
    let mut subtotal: Option<Centavos> = None;
    for (i, raw) in rows.iter().enumerate() {
        // ML Kit glues "@" to its neighbours ("3.254L@ 61.45" on the emulator).
        let spaced;
        let line: &String = if raw.contains('@') {
            spaced = raw.replace('@', " @ ");
            &spaced
        } else {
            raw
        };
        let l = line.to_ascii_lowercase();
        if r.date.is_none() {
            r.date = date_in(line);
        }
        if r.receipt_no.is_none() && (l.contains("or no") || l.contains("si no") || l.contains("invoice no") || l.contains("or#") || l.contains("si#")) {
            r.receipt_no = line.split_whitespace().last().map(|s| s.trim_start_matches('#').to_string());
            continue;
        }
        let amt = trailing_amount(line);
        let Some(a) = amt else { continue };
        if l.trim_start().starts_with("less") {
            // "LESS: VAT 12%" (removed for SC/PWD) and "LESS: SC DISC 20%" both come off.
            r.discount += a;
        } else if has(&l, &["vatable"]) {
            r.vatable = Some(a);
        } else if has(&l, &["vat-exempt", "vat exempt", "exempt"]) {
            r.vat_exempt = Some(a);
        } else if has(&l, &["vat amount", "12% vat", "vat 12", "vat (12", "vat:", "vat "]) && !has(&l, &["zero"]) {
            r.vat = Some(a);
        } else if has(&l, &["sc/pwd", "senior", "pwd", "discount", "less:"]) {
            r.discount += a;
        } else if let Some(p) = wallet(&l) {
            // "GCASH 343.00" is the payment, not cash tendered (and not an item).
            r.payment.get_or_insert(p);
        } else if has(&l, &["change"]) {
            r.change = Some(a);
        } else if has(&l, &["cash", "tender", "amount paid"]) {
            r.cash = Some(a);
            r.payment.get_or_insert("cash");
        } else if has(&l, &["subtotal", "sub-total", "sub total"]) {
            subtotal = Some(a);
        } else if has(&l, &["total", "amount due"]) && !has(&l, &["items", "qty"]) {
            // The last "total" wins (some receipts print "Total" then "Total Amount Due").
            r.total = Some(a);
        } else if !has(&l, NOT_ITEMS) && r.total.is_none() {
            // An item line: "Chickenjoy 1pc 2 @ 99.00 198.00" or "Coke 45.00".
            let name: Vec<&str> = line.split_whitespace().filter(|t| trailing_amount(t).is_none() && *t != "@").collect();
            let qty = line
                .split_whitespace()
                .collect::<Vec<_>>()
                .windows(2)
                .find(|w| w[1] == "@" || w[1].eq_ignore_ascii_case("x"))
                .and_then(|w| w[0].parse::<u32>().ok())
                .unwrap_or(1);
            let fuel = fuel_in(line);
            let name = name
                .into_iter()
                .filter(|t| t.parse::<u32>().map(|n| n != qty).unwrap_or(true) && (fuel.is_none() || liters(t).is_none()))
                .collect::<Vec<_>>()
                .join(" ");
            if let (Some((ml, price)), None) = (fuel, r.fuel) {
                r.fuel = Some(Fuel { row: i, milliliters: ml, price_per_liter: price, amount: a });
            }
            r.items.push(Item { row: i, name, qty, amount: a });
        }
    }
    if r.total.is_none() {
        r.total = subtotal.map(|s| s - r.discount);
    }
    validate(&mut r, today);
    r
}

/// Runs the checks again on a reading built elsewhere (a vision model's), replacing `bad`.
pub fn check(r: &mut Receipt, today: NaiveDate) {
    r.bad.clear();
    validate(r, today);
}

fn validate(r: &mut Receipt, today: NaiveDate) {
    let items: Centavos = r.items.iter().map(|i| i.amount).sum();
    match r.total {
        None => r.bad.push(Field::Total),
        Some(t) => {
            // Items less discounts must equal the total, to the centavo.
            if !r.items.is_empty() && items - r.discount != t {
                r.bad.push(Field::Items);
            }
            if let (Some(c), Some(ch)) = (r.cash, r.change) {
                if c - t != ch {
                    r.bad.push(Field::Change);
                }
            }
        }
    }
    // Liters × pump price comes to the amount, give or take the pump's rounding of the liters
    // (a milliliter's worth, pumps cut or round the liters) and one centavo.
    if let Some(f) = r.fuel {
        let want = (f.milliliters as i128 * f.price_per_liter.get() as i128 + 500) / 1000;
        let slack = f.price_per_liter.get() as i128 / 1000 + 1;
        if (want - f.amount.get() as i128).abs() > slack {
            r.bad.push(Field::Fuel);
        }
    }
    // A VAT amount without its VATable sales (or the other way round) means one was misread.
    if r.vatable.is_some() != r.vat.is_some() {
        r.bad.push(Field::Vat);
    }
    // VAT is 12% of VATable sales (VAT-inclusive prices: VAT = vatable × 12 / 100), ±1 centavo.
    if let (Some(base), Some(v)) = (r.vatable, r.vat) {
        let want = (base.get() * 12 + 50) / 100;
        if (want - v.get()).abs() > 1 {
            r.bad.push(Field::Vat);
        }
    }
    match r.date {
        Some(d) if d > today || (today - d).num_days() > 90 => r.bad.push(Field::Date),
        None => r.bad.push(Field::Date),
        _ => {}
    }
}

/// Spreads a discount across item amounts in proportion, to the centavo (largest remainder),
/// so bucket totals add up to what was paid.
pub fn spread_discount(amounts: &[Centavos], discount: Centavos) -> Vec<Centavos> {
    let total: i128 = amounts.iter().map(|a| a.get() as i128).sum();
    if total <= 0 || discount.get() <= 0 {
        return amounts.to_vec();
    }
    let d = discount.get().min(total as i64) as i128;
    let mut shares: Vec<(usize, i64, i128)> = amounts
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let exact = a.get() as i128 * d;
            (i, (exact / total) as i64, exact % total)
        })
        .collect();
    let given: i64 = shares.iter().map(|s| s.1).sum();
    let mut left = d as i64 - given;
    shares.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
    for s in shares.iter_mut() {
        if left == 0 {
            break;
        }
        s.1 += 1;
        left -= 1;
    }
    shares.sort_by_key(|s| s.0);
    amounts.iter().zip(shares).map(|(a, s)| Centavos(a.get() - s.1)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(text: &str, x: i32, y: i32) -> OcrBox {
        OcrBox { text: text.into(), x, y, w: 10 * text.len() as i32, h: 20 }
    }

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    #[test]
    fn rows_from_boxes() {
        // Two columns of one line, slightly offset, plus a line below.
        let r = rows(&[b("45.00", 300, 102), b("Coke", 10, 100), b("TOTAL", 10, 140), b("45.00", 300, 141)]);
        assert_eq!(r, vec!["Coke 45.00", "TOTAL 45.00"]);
    }

    /// The upright rectangle around `bx` after the photo leans by `deg` (clockwise).
    fn lean(bx: &OcrBox, deg: f64) -> OcrBox {
        let (sin, cos) = deg.to_radians().sin_cos();
        let (w, h) = (bx.w as f64, bx.h as f64);
        let (cx, cy) = (bx.x as f64 + w / 2.0, bx.y as f64 + h / 2.0);
        let (x, y) = (cx * cos - cy * sin, cx * sin + cy * cos);
        let (w2, h2) = (w * cos + h * sin.abs(), w * sin.abs() + h * cos);
        OcrBox { text: bx.text.clone(), x: (x - w2 / 2.0).round() as i32, y: (y - h2 / 2.0).round() as i32, w: w2.round() as i32, h: h2.round() as i32 }
    }

    #[test]
    fn a_leaning_receipt_keeps_its_rows() {
        let straight = [
            b("RICE DINORADO 5KG", 95, 280), b("325.00", 510, 280),
            b("EGGS LARGE 12S", 95, 310), b("96.00", 520, 310),
            b("COFFEE 3IN1 10S", 95, 340), b("138.00", 510, 340),
            b("TOTAL", 95, 370), b("559.00", 510, 370),
        ];
        let want = rows(&straight);
        assert_eq!(want[3], "TOTAL 559.00");
        for deg in [-12.0, -4.0, -2.0, 0.0, 2.0, 4.0, 12.0] {
            let photo: Vec<OcrBox> = straight.iter().map(|x| lean(x, deg)).collect();
            assert_eq!(rows(&level(&photo, deg)), want, "{deg} degrees");
        }
        // Without levelling, 4° already puts prices on other rows (the owner's phone, 22 Dec).
        let photo: Vec<OcrBox> = straight.iter().map(|x| lean(x, -4.0)).collect();
        assert_ne!(rows(&photo), want);
    }

    #[test]
    fn a_date_split_at_a_slash_is_still_read() {
        for l in ["12/18/ 2026 18:42 POS 03", "12/18 /2026 18:42", "12 / 18 / 2026", "12/18/2026 / POS 03"] {
            assert_eq!(date_in(l), Some(day(12, 18)), "{l}");
        }
        assert_eq!(date_in("VAT REG TIN 000-111-222 -00001"), None);
        assert_eq!(date_in("TABLE 4 / 2 PAX"), None);
    }

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
    }

    #[test]
    fn fast_food_receipt() {
        let r = read(
            &lines(
                "JOLLIBEE SM NORTH EDSA
                 TIN 000-123-456-000
                 SI No. 00012345
                 12/18/2026 12:10
                 Chickenjoy 1pc 2 @ 99.00 198.00
                 Jolly Spaghetti 70.00
                 Tinapay 0.00
                 Coke Mismo 30.00
                 TOTAL 298.00
                 CASH 500.00
                 CHANGE 202.00
                 VATable Sales 266.07
                 VAT Amount 31.93",
            ),
            day(12, 19),
        );
        assert_eq!(r.merchant.as_deref(), Some("JOLLIBEE SM NORTH EDSA"));
        assert_eq!(r.date, Some(day(12, 18)));
        assert_eq!(r.receipt_no.as_deref(), Some("00012345"));
        assert_eq!(r.items.len(), 4);
        assert_eq!(r.items[2].name, "Tinapay");
        assert_eq!((r.items[0].qty, r.items[0].amount, r.items[0].name.as_str()), (2, Centavos(19_800), "Chickenjoy 1pc"));
        assert_eq!(r.total, Some(Centavos(29_800)));
        assert_eq!(r.bad, vec![]);
    }

    #[test]
    fn senior_discount_and_bad_fields() {
        let rows = lines(
            "MERCURY DRUG
             12/17/2026
             Biogesic 500mg 10s 45.00
             Ascof Forte 120.00
             SC/PWD Discount 33.00
             TOTAL 132.00
             VAT-Exempt Sales 147.32",
        );
        let r = read(&rows, day(12, 19));
        assert_eq!(r.discount, Centavos(3_300));
        assert_eq!(r.vat_exempt, Some(Centavos(14_732)));
        assert!(r.bad.is_empty(), "{:?}", r.bad);
        // A misread total and change, and a date in the future, are each flagged.
        let mut bad = rows.clone();
        bad[5] = "TOTAL 182.00".into();
        bad.push("CASH 200.00".into());
        bad.push("CHANGE 20.00".into());
        bad[1] = "12/25/2026".into();
        let r = read(&bad, day(12, 19));
        assert_eq!(r.bad, vec![Field::Items, Field::Change, Field::Date]);
    }

    #[test]
    fn vat_without_vatable_is_flagged() {
        let r = read(&lines("STORE\n12/18/2026\nRice 280.00\nTOTAL 280.00\nVATab1e Sa1es 25O.00\nVAT Amount 30.00"), day(12, 19));
        assert_eq!(r.bad, vec![Field::Vat]);
    }

    #[test]
    fn vat_check() {
        let r = read(&lines("STORE\n12/18/2026\nRice 5kg 280.00\nTOTAL 280.00\nVATable Sales 250.00\nVAT Amount 35.00"), day(12, 19));
        assert_eq!(r.bad, vec![Field::Vat]);
    }

    #[test]
    fn bottles_are_not_fuel() {
        let r = read(&lines("STORE\n12/18/2026\nCOKE 1.5L 2 @ 85.00 170.00\nTOTAL 170.00"), day(12, 19));
        assert_eq!((r.fuel, r.bad.clone()), (None, vec![]));
        let r = read(&lines("SHELL\n12/18/2026\nV-POWER 2.5 L @ 70.00/L 175.00\nTOTAL 175.00\nGCASH 175.00"), day(12, 19));
        assert_eq!(r.fuel.map(|f| (f.milliliters, f.price_per_liter)), Some((2_500, Centavos(7_000))));
        assert_eq!((r.payment, r.cash), (Some("gcash"), None));
        // As ML Kit read the fuel fixture on the emulator: "@" glued on, a zero dropped.
        let r = read(&lines("PETRON\n12/16/2026\nXTRA ADVANCE 3.254L@ 61.45 200.0\nTOTAL 200.00"), day(12, 19));
        assert_eq!(r.fuel.map(|f| f.milliliters), Some(3_254));
        assert_eq!(r.items[0].name, "XTRA ADVANCE");
        assert!(r.bad.is_empty(), "{:?}", r.bad);
    }

    #[test]
    fn discount_spread_adds_up() {
        let items = [Centavos(4_500), Centavos(12_000), Centavos(1)];
        let out = spread_discount(&items, Centavos(3_300));
        assert_eq!(out.iter().map(|c| c.get()).sum::<i64>(), 4_500 + 12_000 + 1 - 3_300);
        assert_eq!(out, vec![Centavos(3_600), Centavos(9_600), Centavos(1)]);
        assert_eq!(spread_discount(&items, Centavos::ZERO), items.to_vec());
    }
}
