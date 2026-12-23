//! Questions → data tools without a model (PLAN §9A.5 fallback, §12.1 rule 3). The model,
//! once downloaded, handles what these rules miss; the answers come from the same tools.

use budget_core::Centavos;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// `category`: one category key ("sine" → cinema), more specific than a group.
    SpendTotal { period: &'static str, group: Option<&'static str>, category: Option<&'static str> },
    Compare { a: &'static str, b: &'static str },
    List { period: &'static str },
    SafeToSpend,
    BudgetStatus,
    LoanStatus,
    /// "Why is safe-to-spend low?"
    WhySafe,
    /// "What if I add ₱2,000 to the laptop loan?": the user's own amount, once or each time.
    WhatIf { extra: Centavos, each: bool },
}

/// The first amount the user typed ("2000", "₱2,000", "2k", "1.5k").
pub fn amount_in(q: &str) -> Option<Centavos> {
    q.split(|c: char| c.is_whitespace() || c == '?')
        .map(|w| w.trim_start_matches('₱').trim_end_matches([',', '.']))
        .find_map(|w| {
            let lower = w.to_lowercase();
            if let Some(k) = lower.strip_suffix('k') {
                budget_core::money::parse_amount(k).map(|c| Centavos(c.get() * 1000))
            } else {
                budget_core::money::parse_amount(w)
            }
        })
        .filter(|c| c.get() > 0)
}

fn period(q: &str) -> Option<&'static str> {
    const P: &[(&[&str], &str)] = &[
        (&["yesterday", "kahapon"], "yesterday"),
        (&["last weekend"], "last_weekend"),
        (&["this week", "ngayong linggo"], "this_week"),
        (&["last pay", "last cutoff", "previous cutoff"], "last_pay_period"),
        (&["this pay", "this cutoff", "since payday", "since sahod"], "this_pay_period"),
        (&["last month", "noong isang buwan"], "last_month"),
        (&["this month", "ngayong buwan"], "this_month"),
        (&["today", "ngayon", "kanina"], "today"),
    ];
    // The period mentioned first in the question.
    P.iter()
        .filter_map(|(ws, p)| ws.iter().filter_map(|w| q.find(w)).min().map(|i| (i, *p)))
        .min_by_key(|(i, _)| *i)
        .map(|(_, p)| p)
}

fn group(q: &str) -> Option<&'static str> {
    const G: &[(&[&str], &str)] = &[
        (&["want", "luho"], "wants"),
        (&["need", "grocer", "food", "pagkain"], "needs"),
        (&["motor", "fuel", " gas ", "gasolina"], "motorcycle"),
        (&["subscription", "netflix", "spotify"], "subscriptions"),
    ];
    G.iter().find(|(ws, _)| ws.iter().any(|w| q.contains(w))).map(|(_, g)| *g)
}

pub fn route(text: &str) -> Option<Ask> {
    let q = format!(" {} ", text.to_lowercase());
    let what_if = q.contains("what if") || q.contains("paano kung") || q.contains("pano kung") || q.contains("if i add") || q.contains("if i pay");
    if what_if && (q.contains("loan") || q.contains("utang") || q.contains("hulog") || q.contains("installment") || q.contains("pay")) {
        if let Some(extra) = amount_in(text) {
            let each = ["each", "every", "bawat", "monthly", "a month", "per month", "buwan-buwan", "kada"].iter().any(|w| q.contains(w));
            return Some(Ask::WhatIf { extra, each });
        }
    }
    if (q.contains("why") || q.contains("bakit")) && (q.contains("safe") || q.contains("low") || q.contains("konti") || q.contains("kaunti") || q.contains("liit")) {
        return Some(Ask::WhySafe);
    }
    if q.contains("loan") || q.contains("utang") || q.contains("debt") || q.contains("debt-free") {
        return Some(Ask::LoanStatus);
    }
    if q.contains("safe") || q.contains("pwede ko pang gastusin") || q.contains("can i spend") || q.contains("can i still spend") {
        return Some(Ask::SafeToSpend);
    }
    if q.contains(" vs ") || q.contains("compare") || q.contains("compared") || q.contains("than ") {
        let a = period(&q).unwrap_or("today");
        let b = if a == "today" { "yesterday" } else if a == "this_month" { "last_month" } else if a == "this_pay_period" { "last_pay_period" } else { "today" };
        return Some(Ask::Compare { a, b });
    }
    if q.contains("what did i") || q.contains("ano binili") || q.contains("list") || q.contains("binili ko") {
        return Some(Ask::List { period: period(&q).unwrap_or("today") });
    }
    if q.contains("how much") || q.contains("magkano") || q.contains("spent") || q.contains("gastos") || q.contains("nagastos") {
        // A category word ("sine", "grab", "milk tea") is more specific than a group.
        let category = crate::quickadd::category_in(&q);
        return Some(Ask::SpendTotal { period: period(&q).unwrap_or("today"), group: if category.is_some() { None } else { group(&q) }, category });
    }
    if q.contains("budget") || q.contains("on track") || q.contains("okay ba") || q.contains("am i ok") {
        return Some(Ask::BudgetStatus);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_and_taglish() {
        assert_eq!(route("How much did I spend today?"), Some(Ask::SpendTotal { period: "today", group: None, category: None }));
        assert_eq!(route("magkano nagastos ko sa gasolina this month"), Some(Ask::SpendTotal { period: "this_month", group: None, category: Some("fuel") }));
        assert_eq!(route("magkano nagastos namin sa sine last month?"), Some(Ask::SpendTotal { period: "last_month", group: None, category: Some("cinema") }));
        assert_eq!(route("Can I still spend tonight?"), Some(Ask::SafeToSpend));
        assert_eq!(route("this month vs last month"), Some(Ask::Compare { a: "this_month", b: "last_month" }));
        assert_eq!(route("ano binili ko kahapon"), Some(Ask::List { period: "yesterday" }));
        assert_eq!(route("When am I debt-free?"), Some(Ask::LoanStatus));
        assert_eq!(route("Am I on track?"), Some(Ask::BudgetStatus));
        assert_eq!(route("Tell me a joke"), None);
        assert_eq!(route("Why is safe-to-spend low?"), Some(Ask::WhySafe));
        assert_eq!(route("bakit ang konti ng safe to spend ko"), Some(Ask::WhySafe));
        assert_eq!(route("What if I add ₱2,000 to the laptop loan?"), Some(Ask::WhatIf { extra: Centavos(200_000), each: false }));
        assert_eq!(route("paano kung 1k pa bawat hulog sa utang"), Some(Ask::WhatIf { extra: Centavos(100_000), each: true }));
    }
}
