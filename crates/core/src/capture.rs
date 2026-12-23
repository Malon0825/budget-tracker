//! Payment notifications and SMS → transactions (PLAN §9B.1, §12.4 M5). Known senders are
//! parsed by rules (no model); unknown formats are left for the model fallback (M6).
//!
//! The message shapes below are representative fixtures written from the senders' usual
//! wording; real samples from the owner's phone replace them when available (§12.5,
//! "waiting for samples").

use chrono::NaiveDate;

use crate::money::{Centavos, parse_amount};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sender {
    GCash,
    Maya,
    Rcbc,
    Bpi,
    ShopeePay,
}

impl Sender {
    /// From a notification's package or an SMS sender id.
    pub fn detect(source: &str) -> Option<Sender> {
        let s = source.to_ascii_lowercase();
        if s.contains("gcash") || s.contains("globe.gcash") || s.contains("mynt") {
            Some(Sender::GCash)
        } else if s.contains("maya") || s.contains("paymaya") {
            Some(Sender::Maya)
        } else if s.contains("rcbc") || s.contains("bankard") {
            Some(Sender::Rcbc)
        } else if s.contains("bpi") {
            Some(Sender::Bpi)
        } else if s.contains("shopee") {
            Some(Sender::ShopeePay)
        } else {
            None
        }
    }

    /// For shared or pasted text, which carries no package or sender id: the sender from the
    /// message's own wording. GCash's texts ("You have paid P160.00 to … Ref No. …") don't
    /// name GCash, but their phrasing and 13-digit reference are its own.
    pub fn infer(text: &str) -> Option<Sender> {
        if let Some(s) = Sender::detect(text) {
            return Some(s);
        }
        let l = text.to_ascii_lowercase();
        let gcash_phrase = l.contains("you have paid") || l.contains("you have sent") || l.contains("you have received");
        let has_ref13 = l
            .split(|c: char| !c.is_ascii_digit())
            .any(|d| d.len() == 13)
            && (l.contains("ref no") || l.contains("ref. no"));
        (gcash_phrase && has_ref13).then_some(Sender::GCash)
    }

    /// The account name it maps to by default.
    pub fn account_hint(self) -> &'static str {
        match self {
            Sender::GCash => "GCash",
            Sender::Maya => "Maya",
            Sender::Rcbc => "RCBC",
            Sender::Bpi => "BPI",
            Sender::ShopeePay => "ShopeePay",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    /// Money out: a payment or a card purchase.
    Spent,
    /// Money sent to a person (a transfer out unless it's to my own account).
    Sent,
    /// Money in.
    Received,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub sender: Sender,
    pub flow: Flow,
    pub amount: Centavos,
    pub counterparty: Option<String>,
    pub reference: Option<String>,
    /// Last digits of the card, for card purchase SMS.
    pub card_digits: Option<String>,
    pub date: Option<NaiveDate>,
    /// 0–10 000: rules with amount + counterparty + reference score highest.
    pub confidence_bp: i64,
}

/// Auto-log straight into the inbox (with undo) at or above this confidence (§9B.1).
pub const AUTO_LOG_BP: i64 = 8_500;

fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    hay.to_ascii_lowercase().find(&needle.to_ascii_lowercase())
}

/// The first peso amount after any of the markers ("PHP", "P", "₱").
fn amount_after(text: &str, from: usize) -> Option<(Centavos, usize)> {
    let t = &text[from..];
    let mut best: Option<(usize, usize)> = None; // (start of number, marker end)
    for m in ["PHP", "Php", "php", "₱", "P"] {
        let mut search = 0;
        while let Some(i) = t[search..].find(m) {
            let start = search + i;
            let after = start + m.len();
            let rest = t[after..].trim_start();
            let skipped = t[after..].len() - rest.len();
            if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                // A lone "P" must not be the end of a word ("STOP 12" is not an amount).
                let ok = m != "P" || start == 0 || !t[..start].chars().last().is_some_and(|c| c.is_ascii_alphabetic());
                if ok {
                    let pos = after + skipped;
                    if best.is_none_or(|(b, _)| pos < b) {
                        best = Some((pos, after));
                    }
                    break;
                }
            }
            search = after;
        }
    }
    let (pos, _) = best?;
    let num: String = t[pos..].chars().take_while(|c| c.is_ascii_digit() || *c == ',' || *c == '.').collect();
    let num = num.trim_end_matches(['.', ',']);
    parse_amount(num).map(|a| (a, from + pos + num.len()))
}

/// Text after `marker` up to the first of the stop words (trimmed), within `text[from..]`.
fn between(text: &str, from: usize, marker: &str, stops: &[&str]) -> Option<String> {
    let i = find_ci(&text[from..], marker)? + from + marker.len();
    let rest = &text[i..];
    let lower = rest.to_ascii_lowercase();
    let end = stops.iter().filter_map(|s| lower.find(&s.to_ascii_lowercase())).min().unwrap_or(rest.len());
    let v = rest[..end].trim().trim_end_matches(['.', ',']).trim();
    (!v.is_empty()).then(|| v.to_string())
}

/// Drops a trailing mobile number from a name ("JUAN DELA CRUZ 09171234567").
fn clean_party(p: String) -> String {
    let words: Vec<&str> = p.split_whitespace().filter(|w| !(w.len() >= 10 && w.chars().all(|c| c.is_ascii_digit() || c == '+'))).collect();
    words.join(" ")
}

fn reference(text: &str) -> Option<String> {
    for m in ["Ref. No.", "Ref No.", "Ref no.", "Ref. no.", "Reference No.", "Transaction ID:", "Ref:"] {
        if let Some(i) = text.find(m) {
            let r: String = text[i + m.len()..].trim_start().chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            if !r.is_empty() {
                return Some(r);
            }
        }
    }
    None
}

fn card_digits(text: &str) -> Option<String> {
    let i = find_ci(text, "ending")? + "ending".len();
    let d: String = text[i..].trim_start().trim_start_matches("in").trim_start().chars().take_while(|c| c.is_ascii_digit()).collect();
    (!d.is_empty()).then_some(d)
}

/// Dates as these senders print them: 12-18-2026, 12/18/2026 or 18 Dec 2026.
fn date(text: &str) -> Option<NaiveDate> {
    for w in text.split(|c: char| c.is_whitespace() || c == ',') {
        let w = w.trim_end_matches('.');
        for f in ["%m-%d-%Y", "%m/%d/%Y"] {
            if let Ok(d) = NaiveDate::parse_from_str(w, f) {
                return Some(d);
            }
        }
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    for win in words.windows(3) {
        let s = format!("{} {} {}", win[0], win[1], win[2].trim_end_matches(['.', ',']));
        if let Ok(d) = NaiveDate::parse_from_str(&s, "%d %b %Y") {
            return Some(d);
        }
    }
    None
}

/// Parses one message from a known sender. `None` when it isn't a money movement this
/// rule set knows (balance alerts, promos, OTPs), or the sender is unknown.
pub fn parse(source: &str, text: &str) -> Option<Parsed> {
    let sender = Sender::detect(source).or_else(|| Sender::infer(text))?;
    let lower = text.to_ascii_lowercase();
    if lower.contains("otp") || lower.contains("one-time") || lower.contains("verification code") {
        return None;
    }
    let stops = [" on ", " via ", " using ", " with ", ". ", " ref", " at "];
    let (flow, party, card) = if let Some(i) = find_ci(text, "you have sent").or_else(|| find_ci(text, "you sent")) {
        (Flow::Sent, between(text, i, " to ", &stops), None)
    } else if let Some(i) = find_ci(text, "you have received").or_else(|| find_ci(text, "you received")) {
        (Flow::Received, between(text, i, " from ", &stops), None)
    } else if let Some(i) = find_ci(text, "you have paid").or_else(|| find_ci(text, "you paid")).or_else(|| find_ci(text, "payment of")) {
        (Flow::Spent, between(text, i, " to ", &stops), None)
    } else if find_ci(text, "was used for").is_some() || find_ci(text, "you've spent").is_some() || find_ci(text, "you have spent").is_some() {
        let p = between(text, 0, " at ", &[" on ", " using ", ". ", " ref"]);
        (Flow::Spent, p, card_digits(text))
    } else {
        return None;
    };
    let (amount, _) = amount_after(text, 0)?;
    if amount.get() <= 0 {
        return None;
    }
    let reference = reference(text);
    let counterparty = party.map(clean_party).filter(|p| !p.is_empty());
    let mut confidence = 6_000;
    if counterparty.is_some() {
        confidence += 1_500;
    }
    if reference.is_some() || card.is_some() {
        confidence += 2_000;
    }
    Some(Parsed { sender, flow, amount, counterparty, reference, card_digits: card, date: date(text), confidence_bp: confidence.min(10_000) })
}

/// A payment message from a known sender in wording the rules don't know. The amount and the
/// reference are read here, by rules; only the direction and the other party are open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unknown {
    pub sender: Sender,
    pub amount: Centavos,
    pub reference: Option<String>,
}

/// Never confident enough to log by itself: these always wait for the user.
pub const UNKNOWN_BP: i64 = 4_000;

pub fn unknown(source: &str, text: &str) -> Option<Unknown> {
    if parse(source, text).is_some() {
        return None;
    }
    let sender = Sender::detect(source).or_else(|| Sender::infer(text))?;
    let l = text.to_ascii_lowercase();
    // Codes, balance alerts, bills to come and offers aren't payments.
    const NOT_PAYMENTS: &[&str] = &[
        "otp", "one-time", "verification code", "voucher", "promo", "cashback up to", "win ", "discount", " off ", "is due", "due on",
        "due date", "statement", "minimum amount", "failed", "declined", "unsuccessful", "borrow", "loan offer", "invite",
    ];
    if NOT_PAYMENTS.iter().any(|w| l.contains(w)) {
        return None;
    }
    // The amount after its own label (screenshots), else the first with a peso sign.
    let labelled = ["total amount", "amount paid", "amount sent", "you paid", "amount"].iter().find_map(|m| {
        let i = find_ci(text, m)? + m.len();
        let rest = &text[i..];
        let skip = rest.find(|c: char| c.is_ascii_digit()).filter(|n| *n <= 24)?;
        let num: String = rest[skip..].chars().take_while(|c| c.is_ascii_digit() || matches!(c, ',' | '.')).collect();
        num.contains('.').then(|| parse_amount(num.trim_end_matches(['.', ',']))).flatten()
    });
    let amount = labelled.or_else(|| amount_after(text, 0).map(|(a, _)| a)).filter(|a| a.get() > 0)?;
    Some(Unknown { sender, amount, reference: long_reference(text) })
}

/// A reference number that screenshots may print in groups ("Ref No. 1234 567 890123").
fn long_reference(text: &str) -> Option<String> {
    let i = ["ref no", "ref. no", "reference"].iter().find_map(|m| find_ci(text, m).map(|i| i + m.len()))?;
    let digits: String = text[i..]
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit() || *c == ' ')
        .filter(|c| c.is_ascii_digit())
        .take(16)
        .collect();
    (digits.len() >= 8).then_some(digits)
}

/// The direction from plain payment words, for when no model is there. `None`: not clearly
/// a payment.
pub fn flow_by_words(text: &str) -> Option<Flow> {
    let l = format!(" {} ", text.to_ascii_lowercase().replace(|c: char| !c.is_ascii_alphanumeric(), " "));
    let has = |ws: &[&str]| ws.iter().any(|w| l.contains(&format!(" {w} ")));
    if has(&["received", "credited", "cash in", "refund", "refunded", "natanggap"]) {
        Some(Flow::Received)
    } else if has(&["sent", "send money", "express send", "transferred", "fund transfer", "ipinadala"]) {
        Some(Flow::Sent)
    } else if has(&["paid", "payment", "purchase", "purchased", "debited", "charged", "spent", "bought", "nagbayad", "bayad", "transaction"]) {
        Some(Flow::Spent)
    } else {
        None
    }
}

/// The other party when the message plainly names one: a capitalised name after "for", "to",
/// "at" or "from" ("debited from your account for MERALCO. Ref No. …").
pub fn party_by_words(text: &str) -> Option<String> {
    for w in [" for ", " to ", " at ", " from "] {
        for (i, _) in text.match_indices(w) {
            let rest = &text[i + w.len()..];
            if !rest.starts_with(|c: char| c.is_uppercase()) {
                continue;
            }
            let end = [". ", ", ", "\n", " on ", " using ", " via ", " Ref", " with "].iter().filter_map(|e| rest.find(e)).min().unwrap_or(rest.len());
            let name = rest[..end].trim().trim_end_matches('.');
            // Amounts and account labels aren't names.
            let l = name.to_ascii_lowercase();
            if name.chars().count() >= 3 && !l.starts_with("php") && !l.contains("account") && !l.contains("card") {
                return Some(name.chars().take(60).collect());
            }
        }
    }
    None
}

impl Unknown {
    /// Completes the message once the direction is known. The other party counts only when
    /// those exact words are in the message.
    pub fn with(self, text: &str, flow: Flow, party: Option<&str>) -> Parsed {
        let counterparty = party
            .map(str::trim)
            .filter(|p| p.len() >= 2 && p.len() <= 60 && p.chars().any(|c| c.is_alphabetic()) && find_ci(text, p).is_some())
            .map(|p| clean_party(p.to_string()))
            .filter(|p| !p.is_empty());
        Parsed { sender: self.sender, flow, amount: self.amount, counterparty, reference: self.reference, card_digits: card_digits(text), date: date(text), confidence_bp: UNKNOWN_BP }
    }
}

/// Normalised merchant text for matching ("JOLLIBEE - SM NORTH" ≈ "Jollibee").
pub fn merchant_key(s: &str) -> String {
    s.to_ascii_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).take(2).collect::<Vec<_>>().join(" ")
}

/// Two records of the same payment (§9B.1 duplicate merge): the same reference, or the
/// same amount within 10 minutes with matching merchant words (or one side has none).
pub fn same_payment(a_amount: Centavos, a_secs: i64, a_ref: Option<&str>, a_merchant: Option<&str>,
                    b_amount: Centavos, b_secs: i64, b_ref: Option<&str>, b_merchant: Option<&str>) -> bool {
    if let (Some(x), Some(y)) = (a_ref, b_ref) {
        return x == y;
    }
    if a_amount != b_amount || (a_secs - b_secs).abs() > 600 {
        return false;
    }
    match (a_merchant.map(merchant_key), b_merchant.map(merchant_key)) {
        (Some(x), Some(y)) if !x.is_empty() && !y.is_empty() => {
            let xf = x.split(' ').next().unwrap_or("");
            let yf = y.split(' ').next().unwrap_or("");
            xf == yf || x.contains(yf) || y.contains(xf)
        }
        _ => true,
    }
}

/// A first guess at the category from the merchant's name (before any learned alias).
pub fn guess_category(merchant: &str) -> Option<&'static str> {
    // OCR writes the apostrophe of "MAX'S" as a curly quote, a backtick or nothing.
    let m = merchant.to_lowercase().replace(['\u{2019}', '\u{2018}', '`', '\u{b4}'], "'");
    const RULES: &[(&[&str], &str)] = &[
        (&["petron", "shell", "caltex", "seaoil", "phoenix", "cleanfuel"], "fuel"),
        (&["jollibee", "mcdo", "mcdonald", "chowking", "mang inasal", "kfc", "greenwich", "max's", "maxs ", "max s ", "bonchon"], "restaurant"),
        (&["7-eleven", "7 eleven", "ministop", "familymart", "lawson"], "snacks"),
        (&["sm supermarket", "puregold", "robinsons supermarket", "savemore", "waltermart", "landers", "s&r", "alfamart"], "groceries"),
        (&["starbucks", "coffee", "kape", "tim hortons", "chatime", "macao imperial", "gong cha", "coco"], "coffee"),
        (&["meralco", "veco", "davao light"], "electricity"),
        (&["maynilad", "manila water", "water district"], "water"),
        (&["pldt", "converge", "globe at home", "sky fiber"], "internet"),
        (&["globe", "smart", "tnt", "dito", "load"], "mobile_load"),
        (&["mercury drug", "watsons", "southstar", "generika", "the generics"], "medicine"),
        (&["shopee", "lazada", "tiktok"], "online_shop"),
        (&["grabfood", "foodpanda"], "food_delivery"),
        (&["grab", "angkas", "joyride", "move it", "jeep", "lrt", "mrt", "beep"], "commute"),
        (&["netflix", "spotify", "youtube", "disney", "viu", "hbo"], "streaming"),
        (&["sm cinema", "ayala cinema", "cinema"], "cinema"),
        // Generic words last, so a chain or a delivery app above wins.
        (&["restaurant", "restaurante", "grill", "eatery", "bistro", "diner", "samgyup", "inasal", "pizza"], "restaurant"),
    ];
    RULES.iter().find(|(keys, _)| keys.iter().any(|k| m.contains(k))).map(|(_, c)| *c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i64) -> Centavos {
        Centavos::from_pesos(x)
    }

    #[test]
    fn restaurants_by_name_however_ocr_writes_them() {
        for m in ["MAX'S RESTAURANT", "MAX\u{2019}S", "MAXS RESTAURANT", "Max`s Trinoma", "ALING NENA'S GRILL"] {
            assert_eq!(guess_category(m), Some("restaurant"), "{m}");
        }
        assert_eq!(guess_category("Maxicare Clinic"), None);
        assert_eq!(guess_category("GrabFood Pizza Hut"), Some("food_delivery"));
    }

    #[test]
    fn gcash_send_pay_receive() {
        let s = parse("com.globe.gcash.android", "You have sent PHP 500.00 to JUAN DELA CRUZ 09171234567 on 12-18-2026 03:15 PM with MSG: lunch. Your new balance is PHP 1,234.56. Ref. No. 1012345678901.").unwrap();
        assert_eq!((s.sender, s.flow, s.amount), (Sender::GCash, Flow::Sent, p(500)));
        assert_eq!(s.counterparty.as_deref(), Some("JUAN DELA CRUZ"));
        assert_eq!(s.reference.as_deref(), Some("1012345678901"));
        assert_eq!(s.date, NaiveDate::from_ymd_opt(2026, 12, 18));
        assert!(s.confidence_bp >= AUTO_LOG_BP);

        let pay = parse("GCash", "You have paid P160.00 to Jollibee - SM North on 12-18-2026 12:10 PM. Ref No. 9012345678901.").unwrap();
        assert_eq!((pay.flow, pay.amount, pay.counterparty.as_deref()), (Flow::Spent, p(160), Some("Jollibee - SM North")));

        let r = parse("GCash", "You have received PHP 1,000.00 of GCash from MARIA SANTOS 09181234567. Ref. No. 5012345678901.").unwrap();
        assert_eq!((r.flow, r.amount, r.counterparty.as_deref()), (Flow::Received, p(1_000), Some("MARIA SANTOS")));
    }

    #[test]
    fn maya_shopeepay_and_cards() {
        let m = parse("com.paymaya", "You paid ₱300.00 to Petron Station via Maya. Ref no. 7A2B3C4D.").unwrap();
        assert_eq!((m.sender, m.flow, m.amount, m.reference.as_deref()), (Sender::Maya, Flow::Spent, p(300), Some("7A2B3C4D")));
        assert_eq!(m.counterparty.as_deref(), Some("Petron Station"));

        let sp = parse("com.shopee.ph", "Payment of ₱450.00 to Shopee successful. Transaction ID: 2412180001.").unwrap();
        assert_eq!((sp.sender, sp.amount, sp.reference.as_deref()), (Sender::ShopeePay, p(450), Some("2412180001")));

        let rc = parse("RCBC", "RCBC Bankard: Your card ending 0042 was used for PHP 1,250.00 at SM SUPERMARKET on 12/18/2026.").unwrap();
        assert_eq!((rc.sender, rc.flow, rc.amount, rc.card_digits.as_deref()), (Sender::Rcbc, Flow::Spent, p(1_250), Some("0042")));
        assert_eq!(rc.counterparty.as_deref(), Some("SM SUPERMARKET"));

        let b = parse("BPI", "BPI: You've spent PHP 899.00 at LAZADA using your card ending 0017 on 18 Dec 2026.").unwrap();
        assert_eq!((b.sender, b.amount, b.counterparty.as_deref(), b.card_digits.as_deref()), (Sender::Bpi, p(899), Some("LAZADA"), Some("0017")));
        assert_eq!(b.date, NaiveDate::from_ymd_opt(2026, 12, 18));
    }

    #[test]
    fn ignores_non_payments_and_unknown_senders() {
        assert!(parse("GCash", "Your OTP is 123456. Do not share it.").is_none());
        assert!(parse("GCash", "Get 10% off with GCash this 12.12!").is_none());
        assert!(parse("com.unknown.app", "You paid ₱100.00 to Someone.").is_none());
        // Shared text with no sender named: GCash's own wording and 13-digit reference.
        let sh = parse("share", "You have paid P89.00 to 7-Eleven Katipunan on 12-18-2026 05:30 PM. Ref No. 9012345670003.").unwrap();
        assert_eq!((sh.sender, sh.amount), (Sender::GCash, Centavos(8_900)));
        assert!(parse("share", "You have paid P89.00 to 7-Eleven.").is_none());
        // Without a reference the match waits for one tap instead of auto-logging.
        let x = parse("Maya", "You paid ₱95.00 to Puregold").unwrap();
        assert!(x.confidence_bp < AUTO_LOG_BP);
    }

    #[test]
    fn duplicates() {
        // GCash notification and the manual entry two minutes later.
        assert!(same_payment(p(160), 1_000, Some("901"), Some("Jollibee - SM North"), p(160), 1_120, None, Some("Jollibee")));
        // Same reference always merges; different references never do.
        assert!(same_payment(p(1), 0, Some("A1"), None, p(2), 99_999, Some("A1"), None));
        assert!(!same_payment(p(160), 0, Some("A1"), None, p(160), 10, Some("B2"), None));
        // Same amount, different shops, or too far apart: not the same.
        assert!(!same_payment(p(160), 0, None, Some("Jollibee"), p(160), 60, None, Some("Chowking")));
        assert!(!same_payment(p(160), 0, None, Some("Jollibee"), p(160), 3_600, None, Some("Jollibee")));
    }

    #[test]
    fn categories_from_names() {
        assert_eq!(guess_category("PETRON MACAPAGAL"), Some("fuel"));
        assert_eq!(guess_category("Jollibee - SM North"), Some("restaurant"));
        assert_eq!(guess_category("SM SUPERMARKET"), Some("groceries"));
        assert_eq!(guess_category("JUAN DELA CRUZ"), None);
    }
}

/// A monthly payment spotted in history (§9B.1 recurring-bill detection).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecurringGuess {
    pub merchant: String,
    pub amount: Centavos,
    pub due_day: u32,
    pub months: usize,
}

/// Same merchant in at least 3 different months (out of the list), on days within ±4 of
/// each other and amounts within 15% of the median → a likely monthly bill.
/// `items`: (date, merchant as written, amount).
pub fn recurring_bills(items: &[(NaiveDate, String, Centavos)]) -> Vec<RecurringGuess> {
    use chrono::Datelike;
    use std::collections::BTreeMap;
    let mut by: BTreeMap<String, Vec<&(NaiveDate, String, Centavos)>> = BTreeMap::new();
    for it in items {
        let k = merchant_key(&it.1);
        if !k.is_empty() {
            by.entry(k).or_default().push(it);
        }
    }
    let mut out = Vec::new();
    for (_, list) in by {
        // One per month: the first payment of each month.
        let mut months: BTreeMap<(i32, u32), &(NaiveDate, String, Centavos)> = BTreeMap::new();
        for it in list {
            months.entry((it.0.year(), it.0.month())).or_insert(it);
        }
        if months.len() < 3 {
            continue;
        }
        let mut days: Vec<u32> = months.values().map(|i| i.0.day()).collect();
        let mut amts: Vec<i64> = months.values().map(|i| i.2.get()).collect();
        days.sort_unstable();
        amts.sort_unstable();
        let day = days[days.len() / 2];
        let amt = amts[amts.len() / 2];
        let steady_days = days.iter().all(|d| (*d as i64 - day as i64).abs() <= 4);
        let steady_amts = amts.iter().all(|a| (a - amt).abs() * 100 <= amt * 15);
        if steady_days && steady_amts {
            let name = months.values().next_back().map(|i| i.1.clone()).unwrap_or_default();
            out.push(RecurringGuess { merchant: name, amount: Centavos(amt), due_day: day, months: months.len() });
        }
    }
    out
}

#[cfg(test)]
mod recurring_tests {
    use super::*;

    #[test]
    fn spots_monthly_bills() {
        let d = |m: u32, day: u32| NaiveDate::from_ymd_opt(2026, m, day).unwrap();
        let p = Centavos::from_pesos;
        let items = vec![
            (d(9, 21), "PLDT HOME".to_string(), p(1_499)),
            (d(10, 22), "PLDT Home".to_string(), p(1_499)),
            (d(11, 20), "PLDT HOME FIBR".to_string(), p(1_499)),
            (d(12, 21), "PLDT HOME".to_string(), p(1_499)),
            // Jollibee often, but on scattered days and amounts: not a bill.
            (d(9, 3), "Jollibee".to_string(), p(189)),
            (d(10, 17), "Jollibee".to_string(), p(420)),
            (d(11, 28), "Jollibee".to_string(), p(160)),
            // Only twice: not enough.
            (d(11, 5), "Netflix".to_string(), p(549)),
            (d(12, 5), "Netflix".to_string(), p(549)),
        ];
        let g = recurring_bills(&items);
        assert_eq!(g.len(), 1);
        assert_eq!((g[0].merchant.as_str(), g[0].amount, g[0].due_day, g[0].months), ("PLDT HOME", p(1_499), 21, 4));
    }

    #[test]
    fn unknown_wording_keeps_the_amount_by_rule() {
        let t = "BPI: PHP 1,250.00 was debited from your account for MERALCO. Ref No. 99887766";
        let u = unknown("BPI", t).unwrap();
        assert_eq!((u.amount, u.reference.as_deref()), (Centavos::from_pesos(1_250), Some("99887766")));
        assert_eq!(flow_by_words(t), Some(Flow::Spent));
        assert_eq!(party_by_words(t).as_deref(), Some("MERALCO"));
        assert_eq!(party_by_words("RCBC: PHP 500.00 was debited from your account."), None);
        assert_eq!(party_by_words("BPI: Transfer to PHP Account 1234 at Robinsons Galleria on Dec 1"), Some("Robinsons Galleria".into()));
        let p = u.clone().with(t, Flow::Spent, Some("MERALCO"));
        assert_eq!(p.counterparty.as_deref(), Some("MERALCO"));
        assert!(p.confidence_bp < AUTO_LOG_BP);
        // A party that isn't in the message is dropped.
        assert_eq!(u.with(t, Flow::Spent, Some("Jollibee")).counterparty, None);
        // A GCash screenshot, as text recognition reads it.
        let shot = "GCash\nExpress Send\nJU** D.\nAmount 500.00\nTotal Amount Sent P500.00\nRef No. 1234 567 890123\nDec 18, 2026 3:12 PM";
        let u = unknown("share", shot).unwrap();
        assert_eq!((u.amount, u.reference.as_deref()), (Centavos::from_pesos(500), Some("1234567890123")));
        assert_eq!(flow_by_words(shot), Some(Flow::Sent));
        // Offers, codes, bills to come and known wordings are not for this path.
        assert!(unknown("GCash", "Get a P50.00 voucher when you pay bills today!").is_none());
        assert!(unknown("BPI", "Your statement of P3,000.00 is due on Dec 20.").is_none());
        assert!(unknown("GCash", "You have paid P160.00 to JOLLIBEE on 12-18-2026. Ref No. 1234567890123").is_none());
        assert_eq!(flow_by_words("Good morning"), None);
    }
}
