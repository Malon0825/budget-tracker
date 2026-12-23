//! Typed quick add without a model (PLAN §9A.4 fallback): "milk tea 120 gcash split",
//! "fuel 300 maya 2.9L", "lunch 160". Rust reads the amount, a category keyword, the
//! account and the share; the model (M6) only helps with phrases these rules miss.

use budget_core::Centavos;
use budget_core::money::parse_amount;

use crate::runtime::{Request, TextModel};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub amount: Option<Centavos>,
    /// A category key from the seed (`groceries`, `fuel`, …).
    pub category: Option<&'static str>,
    /// An account word as typed ("gcash", "maya", "cash"); matched to an account by the caller.
    pub account: Option<String>,
    /// mine / split / partner
    pub share: &'static str,
    /// Fuel liters as typed ("2.9").
    pub liters: Option<String>,
    /// What's left, as the note / merchant.
    pub note: String,
}

const CATEGORY_WORDS: &[(&[&str], &str)] = &[
    (&["lunch", "dinner", "breakfast", "ulam", "kain", "meal", "rice"], "meal"),
    (&["milk tea", "milktea", "coffee", "kape", "frappe"], "coffee"),
    (&["snack", "merienda", "siomai", "fishball", "chips", "ice cream"], "snacks"),
    (&["grocery", "groceries", "palengke", "market", "puregold", "supermarket"], "groceries"),
    (&["fuel", "gas", "gasolina", "petron", "shell", "caltex"], "fuel"),
    (&["parking"], "parking"),
    (&["jeep", "tricycle", "fare", "pamasahe", "grab", "angkas", "mrt", "lrt", "bus"], "commute"),
    (&["load", "data promo"], "mobile_load"),
    (&["meralco", "kuryente", "electric"], "electricity"),
    (&["water", "tubig", "maynilad"], "water"),
    (&["medicine", "gamot", "pharmacy", "mercury"], "medicine"),
    (&["movie", "cinema", "sine"], "cinema"),
    (&["restaurant", "resto", "jollibee", "mcdo", "samgyup", "inasal"], "restaurant"),
    (&["shopee", "lazada", "tiktok shop"], "online_shop"),
    (&["foodpanda", "grabfood", "delivery"], "food_delivery"),
    (&["oil change", "change oil", "tune up", "maintenance"], "moto_maintenance"),
];

const ACCOUNT_WORDS: &[&str] = &["gcash", "maya", "cash", "bpi", "rcbc", "card", "shopeepay"];

/// The category a phrase names, by the same keywords as [`parse`] (also used for questions:
/// "magkano sa sine?").
pub fn category_in(text: &str) -> Option<&'static str> {
    let words_only = format!(" {} ", text.to_lowercase().replace(['-', '?', ',', '.', '!'], " "));
    CATEGORY_WORDS
        .iter()
        .find(|(words, _)| words.iter().any(|w| words_only.contains(&format!(" {w} ")) || words_only.contains(&format!(" {w}s "))))
        .map(|(_, k)| *k)
}

pub fn parse(text: &str) -> Draft {
    let mut rest = format!(" {} ", text.to_lowercase());
    let mut category = None;
    // "nag-gas", "pa-load": Tagalog verb prefixes join the word with a hyphen.
    let words_only = rest.replace('-', " ");
    for (words, key) in CATEGORY_WORDS {
        if words.iter().any(|w| words_only.contains(&format!(" {w} ")) || words_only.contains(&format!(" {w}s "))) {
            category = Some(*key);
            break;
        }
    }
    let mut account = None;
    for w in ACCOUNT_WORDS {
        let pat = format!(" {w} ");
        if rest.contains(&pat) {
            account = Some((*w).to_string());
            rest = rest.replacen(&pat, " ", 1);
            break;
        }
    }
    let mut share = "mine";
    for (pat, s) in [
        (" split ", "split"),
        (" hati ", "split"),
        (" 50/50 ", "split"),
        (" libre ko siya ", "partner"),
        (" libre ko sya ", "partner"),
        (" libre ko ", "partner"),
        (" para sa kanya ", "partner"),
        (" sa kanya ", "partner"),
        (" hers ", "partner"),
        (" for her ", "partner"),
        (" for him ", "partner"),
    ] {
        if rest.contains(pat) {
            share = s;
            rest = rest.replacen(pat, " ", 1);
            break;
        }
    }
    let mut liters = None;
    let mut amount = None;
    let mut kept = Vec::new();
    for tok in rest.split_whitespace() {
        let t = tok.trim_matches(|c: char| c == ',' || c == ';');
        if liters.is_none() {
            if let Some(l) = t.strip_suffix('l').or_else(|| t.strip_suffix("liters")).or_else(|| t.strip_suffix("ltr")) {
                if !l.is_empty() && l.chars().all(|c| c.is_ascii_digit() || c == '.') {
                    liters = Some(l.to_string());
                    continue;
                }
            }
        }
        if amount.is_none() {
            let a = t.trim_start_matches('₱').trim_start_matches("php").trim_start_matches('p');
            if !a.is_empty() && a.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') {
                if let Some(v) = parse_amount(a).filter(|v| v.get() > 0) {
                    amount = Some(v);
                    continue;
                }
            }
        }
        kept.push(t.to_string());
    }
    Draft { amount, category, account, share, liters, note: kept.join(" ").trim().to_string() }
}

/// Splits a message that logs several spends ("nag-gas ako 300, tapos 180 sa merienda")
/// into one phrase per spend: at "tapos", "and", "at", "saka", commas and semicolons, but
/// only where each side has its own amount.
pub fn split_items(text: &str) -> Vec<String> {
    let lower = format!(" {} ", text.to_lowercase().replace([',', ';'], " , "));
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    for tok in lower.split_whitespace() {
        if matches!(tok, "," | "tapos" | "and" | "at" | "saka" | "then") {
            if parse(&cur).amount.is_some() {
                parts.push(cur.trim().to_string());
                cur.clear();
                continue;
            }
        }
        if tok != "," {
            cur.push(' ');
            cur.push_str(tok);
        }
    }
    if !cur.trim().is_empty() {
        if parse(&cur).amount.is_some() || parts.is_empty() {
            parts.push(cur.trim().to_string());
        } else if let Some(last) = parts.last_mut() {
            last.push(' ');
            last.push_str(cur.trim());
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyday_phrases() {
        let d = parse("milk tea 120 gcash split");
        assert_eq!((d.amount, d.category, d.account.as_deref(), d.share), (Some(Centavos::from_pesos(120)), Some("coffee"), Some("gcash"), "split"));
        assert_eq!(d.note, "milk tea");

        let f = parse("Petron 300 maya 2.9L");
        assert_eq!((f.amount, f.category, f.account.as_deref(), f.liters.as_deref()), (Some(Centavos::from_pesos(300)), Some("fuel"), Some("maya"), Some("2.9")));

        let l = parse("lunch ₱160");
        assert_eq!((l.amount, l.category, l.account, l.share), (Some(Centavos::from_pesos(160)), Some("meal"), None, "mine"));

        let t = parse("siomai 45.50 cash sa kanya");
        assert_eq!((t.amount, t.category, t.share), (Some(Centavos(4_550)), Some("snacks"), "partner"));

        // Several spends in one message.
        let items = split_items("Nag-gas ako 300 kanina, tapos 180 sa merienda");
        assert_eq!(items.len(), 2);
        assert_eq!((parse(&items[0]).category, parse(&items[1]).category), (Some("fuel"), Some("snacks")));
        assert_eq!(parse(&items[1]).amount, Some(Centavos::from_pesos(180)));
        assert_eq!(split_items("milk tea 120 gcash split"), vec!["milk tea 120 gcash split"]);
        assert_eq!(split_items("bread and butter 85").len(), 1);

        // No amount: the caller asks for it; unknown words stay as the note.
        let n = parse("pasalubong for tita");
        assert_eq!((n.amount, n.category), (None, None));
        assert_eq!(n.note, "pasalubong for tita");
    }
}

/// Whether every part of the text is a spend the rules can read (an amount and a category)
/// and nothing in it asks something.
pub fn plain_spend(text: &str) -> bool {
    const ASKING: &[&str] = &[
        "how", "what", "when", "why", "can", "could", "should", "if", "magkano", "ilan", "ilang", "kaya", "pwede", "puwede", "kailan", "bakit", "kung", "ba",
    ];
    let words = text.to_lowercase();
    if text.contains('?') || words.split(|c: char| !c.is_alphanumeric()).any(|w| ASKING.contains(&w)) {
        return false;
    }
    let items = split_items(text);
    !items.is_empty() && items.iter().all(|i| { let d = parse(i); d.amount.is_some() && d.category.is_some() })
}

// ---- The model's help for phrases the rules miss (PLAN §9A.4: "LLM for the rest") ------

/// Everyday spending categories the model may pick (seed keys).
pub const MODEL_CATEGORIES: &[&str] = &[
    "meal", "coffee", "snacks", "groceries", "restaurant", "food_delivery", "fuel", "parking", "commute", "mobile_load",
    "electricity", "water", "internet", "medicine", "cinema", "activities", "entertainment", "mall_shopping", "online_shop",
    "gadgets", "household", "family_support", "gym", "hobbies", "moto_maintenance", "moto_repair", "moto_gear", "streaming",
    "travel",
];
pub const SHARES: &[&str] = &["mine", "split", "partner"];

// Share words and three examples (none of them in the eval set): without them the candidate
// models picked "split" or a random category for plain notes (bake-off, PLAN §9A.2).
const SYSTEM: &str = "You read a short note about one spend, typed in English, Tagalog or Taglish. \
Pick the category of what was bought from the list. \
Pick who it was for: \"split\" only when the note says it was shared (split, hati, hatian, kami), \
\"partner\" only when it was paid for the partner (sa kanya, para sa kanya, libre ko siya, for her, for him), otherwise \"mine\". \
The note's numbers are listed as [0], [1] and so on: give amount_index for the price paid, or -1 if none of them is a price. \
Never write a number of your own. Reply with JSON only.
Examples:
Note: tapsilog 95 cash -> {\"category\":\"meal\",\"share\":\"mine\",\"amount_index\":0}
Note: starbucks 230 hati -> {\"category\":\"coffee\",\"share\":\"split\",\"amount_index\":0}
Note: 2 pcs 75 lumpia para sa kanya -> {\"category\":\"snacks\",\"share\":\"partner\",\"amount_index\":1}";

/// Every number in the text that could be a price, in order (liters excluded).
pub fn numbers(text: &str) -> Vec<Centavos> {
    let lower = text.to_lowercase();
    let mut out = Vec::new();
    for tok in lower.split_whitespace() {
        let t = tok.trim_matches(|c: char| c == ',' || c == ';');
        if t.ends_with('l') || t.ends_with("liters") || t.ends_with("ltr") {
            continue;
        }
        let a = t.trim_start_matches('₱').trim_start_matches("php").trim_start_matches('p');
        if !a.is_empty() && a.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') {
            if let Some(v) = parse_amount(a).filter(|v| v.get() > 0) {
                out.push(v);
            }
        }
    }
    out
}

pub fn schema(n_numbers: usize) -> String {
    let list = |v: &[&str]| v.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>().join(",");
    format!(
        r#"{{"type":"object","properties":{{"category":{{"enum":[{},null]}},"share":{{"enum":[{}]}},"amount_index":{{"type":"integer","minimum":-1,"maximum":{}}}}},"required":["category","share","amount_index"]}}"#,
        list(MODEL_CATEGORIES),
        list(SHARES),
        n_numbers as i64 - 1
    )
}

/// What the model filled in, for the diagnostics log and the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fill {
    pub model: String,
    pub category: bool,
    pub amount: bool,
    pub share: bool,
    /// The model's raw output.
    pub raw: String,
    /// Why the model's answer wasn't used, when it wasn't.
    pub rejected: Option<String>,
}

/// Rules first; the model only fills what they left open (§9A.1 rule 1). The model returns a
/// category from the list, a share word and an index into the text's own numbers: Rust takes
/// the amount from the text, so the model can never invent one (§9A.1 rule 2).
pub fn parse_with(model: &mut dyn TextModel, text: &str) -> (Draft, Option<Fill>) {
    let d = parse(text);
    let nums = numbers(text);
    // The rules are sure when they found the category and the only number in it.
    let amount_open = d.amount.is_none() || nums.len() > 1;
    if (d.category.is_some() && !amount_open) || !model.available() || text.trim().is_empty() {
        return (d, None);
    }
    let (d, fill) = ask_model(model, text, d, amount_open);
    (d, Some(fill))
}

/// The model alone fills amount, category and share (the account word still by rule): for
/// the bake-off (PLAN §9A.2), which scores what a model does when the rules find nothing.
pub fn model_only(model: &mut dyn TextModel, text: &str) -> (Draft, Fill) {
    let d = Draft { amount: None, category: None, share: "mine", ..parse(text) };
    ask_model(model, text, d, true)
}

fn ask_model(model: &mut dyn TextModel, text: &str, mut d: Draft, amount_open: bool) -> (Draft, Fill) {
    let nums = numbers(text);
    let listed: Vec<String> = nums
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let (w, f) = (n.get() / 100, n.get() % 100);
            if f == 0 { format!("[{i}] {w}") } else { format!("[{i}] {w}.{f:02}") }
        })
        .collect();
    let prompt = format!(
        "Note: {}\nNumbers: {}\nCategories: {}",
        text.trim(),
        if listed.is_empty() { "none".to_string() } else { listed.join(", ") },
        MODEL_CATEGORIES.join(", ")
    );
    let schema = schema(nums.len());
    let req = Request { system: SYSTEM, prompt: &prompt, json_schema: Some(&schema), max_tokens: 48, max_ms: 15_000 };
    let mut fill = Fill { model: model.name().to_string(), ..Default::default() };
    let out = match model.complete(&req, &mut |_| {}) {
        Ok(o) => o,
        Err(e) => {
            fill.rejected = Some(e.to_string());
            return (d, fill);
        }
    };
    fill.raw = out.clone();
    let Ok(v) = serde_json::from_str::<serde_json::Value>(out.trim()) else {
        fill.rejected = Some("not JSON".into());
        return (d, fill);
    };
    if d.category.is_none() {
        if let Some(k) = v.get("category").and_then(|c| c.as_str()).and_then(|c| MODEL_CATEGORIES.iter().copied().find(|k| *k == c)) {
            d.category = Some(k);
            fill.category = true;
        }
    }
    if amount_open {
        if let Some(i) = v.get("amount_index").and_then(|i| i.as_i64()).filter(|i| *i >= 0) {
            match nums.get(i as usize) {
                Some(n) if d.amount != Some(*n) => {
                    d.amount = Some(*n);
                    fill.amount = true;
                }
                Some(_) => {}
                None => fill.rejected = Some(format!("amount_index {i} out of range")),
            }
        }
    }
    if d.share == "mine" {
        if let Some(s) = v.get("share").and_then(|s| s.as_str()).and_then(|s| SHARES.iter().copied().find(|k| *k == s)) {
            if s != "mine" {
                d.share = s;
                fill.share = true;
            }
        }
    }
    (d, fill)
}

#[cfg(test)]
mod model_tests {
    use super::*;
    use crate::runtime::{NoModel, Scripted};

    #[test]
    fn rules_first_model_untouched() {
        let mut m = Scripted::new(["{}"]);
        let (d, fill) = parse_with(&mut m, "milk tea 120 gcash split");
        assert_eq!(d.category, Some("coffee"));
        assert!(fill.is_none());
        assert!(m.seen.is_empty(), "the model isn't asked when the rules are sure");
    }

    #[test]
    fn model_fills_the_category_only_from_the_list() {
        let mut m = Scripted::new([r#"{"category":"gadgets","share":"mine","amount_index":0}"#]);
        let (d, fill) = parse_with(&mut m, "powerbank 899");
        assert_eq!(d.category, Some("gadgets"));
        assert_eq!(d.amount, Some(Centavos::from_pesos(899)));
        let f = fill.unwrap();
        assert!(f.category && !f.amount);
        assert!(m.seen[0].contains("[0] 899"));
        // A category outside the list is ignored.
        let mut bad = Scripted::new([r#"{"category":"casino","share":"mine","amount_index":0}"#]);
        assert_eq!(parse_with(&mut bad, "powerbank 899").0.category, None);
    }

    #[test]
    fn amount_only_from_the_texts_own_numbers() {
        // "2 burgers 150": the rules take the first number; the model points at the price.
        let mut m = Scripted::new([r#"{"category":"restaurant","share":"split","amount_index":1}"#]);
        let (d, fill) = parse_with(&mut m, "2 burgers 150 kami ni misis");
        assert_eq!(d.amount, Some(Centavos::from_pesos(150)));
        assert_eq!(d.share, "split");
        let f = fill.unwrap();
        assert!(f.amount && f.share && f.category);
        // An index past the list is refused: the amount stays the rules' reading.
        let mut bad = Scripted::new([r#"{"category":"restaurant","share":"mine","amount_index":7}"#]);
        let (d, fill) = parse_with(&mut bad, "2 burgers 150");
        assert_eq!(d.amount, Some(Centavos::from_pesos(2)));
        assert!(fill.unwrap().rejected.unwrap().contains("out of range"));
    }

    #[test]
    fn no_model_or_bad_output_keeps_the_rules() {
        let (d, fill) = parse_with(&mut NoModel, "powerbank 899");
        assert_eq!((d.category, fill), (None, None));
        let mut m = Scripted::new(["not json"]);
        let (d, fill) = parse_with(&mut m, "powerbank 899");
        assert_eq!(d.category, None);
        assert_eq!(fill.unwrap().rejected.as_deref(), Some("not JSON"));
    }

    #[test]
    fn schema_bounds_the_index() {
        let s = schema(2);
        assert!(s.contains(r#""maximum":1"#) && s.contains("\"gadgets\"") && !s.contains("\"bank_loan\""));
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["required"].as_array().unwrap().len(), 3);
    }
}
