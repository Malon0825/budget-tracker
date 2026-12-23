//! The model's tool call (PLAN §9A.5 step 1): grammar-constrained JSON naming one of the six
//! data tools with enum arguments only, so the model can't pass an amount or a date. Rules
//! (`intent::route`) answer first; the model is asked only for what they miss.

use crate::intent::{Ask, route};
use crate::runtime::{Request, TextModel};

pub const PERIODS: &[&str] =
    &["today", "yesterday", "this_week", "last_weekend", "this_pay_period", "last_pay_period", "this_month", "last_month"];
pub const GROUPS: &[&str] = &["needs", "wants", "motorcycle", "subscriptions"];
pub const TOOLS: &[&str] = &["spend_total", "list_transactions", "compare_periods", "budget_status", "loan_status", "safe_to_spend", "why_safe", "what_if", "none"];
pub const HOW: &[&str] = &["once", "each"];

/// JSON schema for the grammar (llama.cpp turns it into a GBNF grammar).
pub fn schema() -> String {
    let list = |v: &[&str]| v.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>().join(",");
    format!(
        // Every key is required (null when the question doesn't say): with optional keys small
        // models skipped "period" and filled "category" at random (bake-off, PLAN §9A.2).
        r#"{{"type":"object","properties":{{"tool":{{"enum":[{}]}},"period":{{"enum":[{},null]}},"other_period":{{"enum":[{},null]}},"group":{{"enum":[{},null]}},"category":{{"enum":[{},null]}},"how":{{"enum":[{},null]}}}},"required":["tool","period","other_period","group","category","how"]}}"#,
        list(TOOLS),
        list(PERIODS),
        list(PERIODS),
        list(GROUPS),
        list(crate::quickadd::MODEL_CATEGORIES),
        list(HOW)
    )
}

// The tools are described and shown in three examples (none of them in the eval set): with
// names alone both candidate models guessed (bake-off, PLAN §9A.2).
const SYSTEM: &str = "You route a question asked in a personal budget app (English, Tagalog or Taglish) to one tool.
Tools:
- spend_total: how much was spent in a period: overall, for a group (needs, wants, motorcycle, subscriptions) or for one category.
- list_transactions: what was bought in a period.
- compare_periods: one period's spending against another (period vs other_period).
- budget_status: whether the budgets are on track.
- loan_status: loans, installments left, money still owed, when debt-free.
- safe_to_spend: how much can still be spent now or until payday.
- why_safe: why safe-to-spend is low.
- what_if: paying extra on a loan, once or on each installment (how).
- none: no tool fits.
Periods: today, yesterday, this_week, last_weekend, this_pay_period (since payday, this cutoff), last_pay_period (last cutoff), this_month, last_month.
Use null for anything the question doesn't say. Never write a date or an amount. Reply with JSON only.
Examples:
\"magkano gastos ko sa wants nung isang buwan\" -> {\"tool\":\"spend_total\",\"period\":\"last_month\",\"other_period\":null,\"group\":\"wants\",\"category\":null,\"how\":null}
\"may natitira pa ba ako for this week\" -> {\"tool\":\"safe_to_spend\",\"period\":null,\"other_period\":null,\"group\":null,\"category\":null,\"how\":null}
\"what if I pay 300 extra once on the motor loan\" -> {\"tool\":\"what_if\",\"period\":null,\"other_period\":null,\"group\":null,\"category\":null,\"how\":\"once\"}";

fn pick(list: &[&'static str], v: Option<&serde_json::Value>) -> Option<&'static str> {
    let s = v?.as_str()?;
    list.iter().copied().find(|p| *p == s)
}

/// Parses the model's JSON into a tool call. Anything outside the enums is rejected. A
/// what-if's amount comes from the user's own `question`, never from the model.
pub fn parse(json: &str, question: &str) -> Option<Ask> {
    let v: serde_json::Value = serde_json::from_str(json.trim()).ok()?;
    let period = pick(PERIODS, v.get("period"));
    Some(match v.get("tool")?.as_str()? {
        "spend_total" => {
            let category = pick(crate::quickadd::MODEL_CATEGORIES, v.get("category"));
            Ask::SpendTotal { period: period.unwrap_or("this_month"), group: if category.is_some() { None } else { pick(GROUPS, v.get("group")) }, category }
        }
        "list_transactions" => Ask::List { period: period.unwrap_or("today") },
        "compare_periods" => Ask::Compare { a: period?, b: pick(PERIODS, v.get("other_period"))? },
        "budget_status" => Ask::BudgetStatus,
        "loan_status" => Ask::LoanStatus,
        "safe_to_spend" => Ask::SafeToSpend,
        "why_safe" => Ask::WhySafe,
        "what_if" => Ask::WhatIf { extra: crate::intent::amount_in(question)?, each: pick(HOW, v.get("how")) == Some("each") },
        _ => return None,
    })
}

/// Rules first; the model only when they find nothing. `None` = no tool fits.
pub fn choose(model: &mut dyn TextModel, question: &str) -> Option<Ask> {
    if let Some(a) = route(question) {
        return Some(a);
    }
    // A plain spend ("gas 300 tapos lunch 180") isn't a question: no model time for it.
    if crate::quickadd::plain_spend(question) {
        return None;
    }
    by_model(model, question)
}

/// The model's pick alone, rules skipped: the app uses it only through [`choose`]; the
/// bake-off scores it on its own (PLAN §9A.2).
pub fn by_model(model: &mut dyn TextModel, question: &str) -> Option<Ask> {
    if !model.available() {
        return None;
    }
    let schema = schema();
    let req = Request { system: SYSTEM, prompt: question, json_schema: Some(&schema), max_tokens: 96, max_ms: 20_000 };
    model.complete(&req, &mut |_| {}).ok().and_then(|out| parse(&out, question))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{NoModel, Scripted};

    #[test]
    fn parses_enum_arguments_only() {
        assert_eq!(parse(r#"{"tool":"spend_total","period":"last_month","group":"wants"}"#, ""), Some(Ask::SpendTotal { period: "last_month", group: Some("wants"), category: None }));
        assert_eq!(parse(r#"{"tool":"compare_periods","period":"this_month","other_period":"last_month"}"#, ""), Some(Ask::Compare { a: "this_month", b: "last_month" }));
        assert_eq!(parse(r#"{"tool":"safe_to_spend"}"#, ""), Some(Ask::SafeToSpend));
        // A date or an unknown tool is refused; a bad group is dropped.
        assert_eq!(parse(r#"{"tool":"compare_periods","period":"2026-11-01","other_period":"last_month"}"#, ""), None);
        assert_eq!(parse(r#"{"tool":"transfer_money"}"#, ""), None);
        assert_eq!(parse(r#"{"tool":"none"}"#, ""), None);
        assert_eq!(parse(r#"{"tool":"why_safe"}"#, ""), Some(Ask::WhySafe));
        // The what-if amount is the user's, read from the question; none there → no call.
        assert_eq!(parse(r#"{"tool":"what_if","how":"each"}"#, "dagdag 500 sa hulog"), Some(Ask::WhatIf { extra: budget_core::Centavos(50_000), each: true }));
        assert_eq!(parse(r#"{"tool":"what_if","how":"once","amount":9000}"#, "what if"), None);
        assert_eq!(parse(r#"{"tool":"spend_total","period":"today","group":"₱500"}"#, ""), Some(Ask::SpendTotal { period: "today", group: None, category: None }));
        assert_eq!(parse("not json", ""), None);
        assert!(schema().contains("\"loan_status\""));
    }

    #[test]
    fn a_plain_spend_never_waits_for_the_model() {
        let mut m = Scripted::new([r#"{"tool":"loan_status"}"#, r#"{"tool":"loan_status"}"#]);
        assert_eq!(choose(&mut m, "Gas 300 tapos lunch 180"), None);
        assert!(m.seen.is_empty());
        // A question with an amount in it still goes to the model.
        choose(&mut m, "kaya ko ba gas 300 bukas");
        choose(&mut m, "300 for gas ok lang?");
        assert_eq!(m.seen.len(), 2);
    }

    #[test]
    fn rules_answer_before_the_model() {
        let mut m = Scripted::new([r#"{"tool":"loan_status"}"#]);
        assert_eq!(choose(&mut m, "how much did I spend today?"), Some(Ask::SpendTotal { period: "today", group: None, category: None }));
        assert!(m.seen.is_empty());
        assert_eq!(choose(&mut m, "ilang hulog pa ba ako"), Some(Ask::LoanStatus));
        assert_eq!(m.seen.len(), 1);
        assert_eq!(choose(&mut NoModel, "ilang hulog pa ba ako"), None);
    }
}
