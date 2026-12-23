//! Eval harness (PLAN §10 Phase 2A, §12.4 M6): runs the eval set through the parsers and
//! reports what passed. The set grows with real receipts, screenshots and phrases; the
//! model bake-off reuses the same files and scoring.

use crate::intent::{Ask, route};
use crate::quickadd::parse;
use budget_core::money::parse_amount;

#[derive(Debug, Default)]
pub struct Report {
    pub total: usize,
    pub passed: usize,
    pub failures: Vec<String>,
    /// Quick add only: items right per field (amount, category, account, share).
    pub fields: [usize; 4],
}

fn rows(tsv: &str) -> impl Iterator<Item = Vec<&str>> {
    tsv.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).map(|l| l.split('\t').collect())
}

/// Quick-add phrases: phrase, amount, category key, account word (- none), share.
pub fn quickadd(tsv: &str) -> Report {
    quickadd_by(tsv, &mut |t| parse(t))
}

/// The same scoring with any parser (the bake-off passes a model-only one).
pub fn quickadd_by(tsv: &str, parse: &mut dyn FnMut(&str) -> crate::quickadd::Draft) -> Report {
    let mut r = Report::default();
    for c in rows(tsv) {
        if c.len() < 5 {
            continue;
        }
        r.total += 1;
        let d = parse(c[0]);
        let want_acct = (c[3] != "-").then_some(c[3]);
        let hits = [d.amount == parse_amount(c[1]), d.category == Some(c[2]), d.account.as_deref() == want_acct, d.share == c[4]];
        for (n, h) in r.fields.iter_mut().zip(hits) {
            *n += h as usize;
        }
        if hits.iter().all(|h| *h) {
            r.passed += 1;
        } else {
            r.failures.push(format!("{} → {:?}", c[0], d));
        }
    }
    r
}

/// Questions: question, expected route written as "Kind arg arg" (- for none).
pub fn questions(tsv: &str) -> Report {
    questions_by(tsv, &mut |q| route(q))
}

/// The same scoring with any router (the bake-off passes the model's tool call alone).
pub fn questions_by(tsv: &str, route: &mut dyn FnMut(&str) -> Option<Ask>) -> Report {
    let mut r = Report::default();
    for c in rows(tsv) {
        if c.len() < 2 {
            continue;
        }
        r.total += 1;
        let got = match route(c[0]) {
            Some(Ask::SpendTotal { period, group, category: None }) => format!("SpendTotal {period} {}", group.unwrap_or("-")),
            Some(Ask::SpendTotal { period, group, category: Some(k) }) => format!("SpendTotal {period} {} {k}", group.unwrap_or("-")),
            Some(Ask::Compare { a, b }) => format!("Compare {a} {b}"),
            Some(Ask::List { period }) => format!("List {period}"),
            Some(Ask::SafeToSpend) => "SafeToSpend".into(),
            Some(Ask::BudgetStatus) => "BudgetStatus".into(),
            Some(Ask::LoanStatus) => "LoanStatus".into(),
            Some(Ask::WhySafe) => "WhySafe".into(),
            Some(Ask::WhatIf { extra, each }) => format!("WhatIf {} {}", extra.get(), if each { "each" } else { "once" }),
            None => "None".into(),
        };
        if got == c[1].trim() {
            r.passed += 1;
        } else {
            r.failures.push(format!("{} → {got} (want {})", c[0], c[1]));
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eval_sets_pass() {
        let q = quickadd(include_str!("../../../fixtures/eval/quickadd.tsv"));
        assert_eq!(q.total, 50);
        assert!(q.failures.is_empty(), "{:#?}", q.failures);
        assert_eq!(q.fields, [50; 4]);
        let a = questions(include_str!("../../../fixtures/eval/questions.tsv"));
        assert_eq!(a.total, 32);
        assert!(a.failures.is_empty(), "{:#?}", a.failures);
    }
}
