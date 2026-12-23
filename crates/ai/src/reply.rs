//! Model-written replies behind the number guard (PLAN §9A.5, §9B.2). The model rewords
//! facts Rust gave it; each sentence is checked as it completes, before it is shown or
//! spoken. At the first sentence with a number that isn't a fact, the rest of the reply is
//! dropped and the template takes its place. With no model, the template is the reply.

use crate::guard::{Facts, numbers_in};
use crate::runtime::{Request, TextModel};

/// The rules every model-written line follows (§9A.1, §9B.2).
pub const SYSTEM: &str = "You are the coach inside a personal budget app in the Philippines. \
Write in plain, warm English; the user may write in Taglish. Use only the facts given. \
Copy amounts exactly as written in the facts and never calculate, estimate or add a number: \
no differences, remainders, totals or per-day amounts of your own. \
Answer in the first sentence and never repeat the question back. One to three short sentences, one next step at most. Never shame. Never recommend a bank, \
card, loan, investment or other financial product, and never present yourself as a licensed adviser.";

/// One earlier exchange kept for follow-ups ("eh last month?").
#[derive(Debug, Clone)]
pub struct Turn {
    pub user: String,
    pub reply: String,
}

/// How many earlier turns go into the prompt (§9A.5: the last 4–6).
pub const HISTORY: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub text: String,
    /// The model wrote it (some sentences may still have been replaced).
    pub by_model: bool,
    /// The guard replaced part or all of it with the template.
    pub guarded: bool,
    /// The first sentence the guard rejected (for the diagnostics log, §9C).
    pub rejected: Option<String>,
    /// Why the model's text wasn't used (the runtime's error), when it failed.
    pub error: Option<String>,
}

/// Splits after `.`, `!` or `?` followed by a space or the end. "₱1,234.50" stays whole.
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        cur.push(c);
        let end = matches!(c, '.' | '!' | '?') && chars.get(i + 1).is_none_or(|n| n.is_whitespace());
        if end {
            let s = cur.trim().to_string();
            if !s.is_empty() {
                out.push(s);
            }
            cur.clear();
        }
    }
    let s = cur.trim().to_string();
    if !s.is_empty() {
        out.push(s);
    }
    out
}

fn sentence_ok(s: &str, facts: &Facts) -> bool {
    crate::guard::check(s, facts, "").is_ok()
}

/// The right amount with the wrong period is still wrong: a sentence with a number may name a
/// month, week or year only when the facts do. (On the owner's phone Qwen turned "safe to
/// spend for 14 days" into a "limit for the month".)
fn period_ok(s: &str, template: &str) -> bool {
    if numbers_in(s).is_empty() {
        return true;
    }
    let (s, t) = (s.to_lowercase(), template.to_lowercase());
    [&["month", "buwan"][..], &["week", "linggo"], &["year", "taon"]]
        .iter()
        .all(|words| !words.iter().any(|w| s.contains(w)) || words.iter().any(|w| t.contains(w)))
}

/// Checks sentences as text streams in and hands on only the safe ones.
pub struct SentenceGuard<'a> {
    facts: &'a Facts,
    template: &'a str,
    buf: String,
    out: Vec<String>,
    tripped: bool,
    rejected: Option<String>,
}

impl<'a> SentenceGuard<'a> {
    pub fn new(facts: &'a Facts, template: &'a str) -> Self {
        SentenceGuard { facts, template, buf: String::new(), out: Vec::new(), tripped: false, rejected: None }
    }

    fn take(&mut self, s: String, emit: &mut dyn FnMut(&str)) {
        if self.tripped {
            return;
        }
        // The answer comes first: a reply that opens with a question (Qwen echoed "Magkano ang
        // ₱600 sa gas this month?" back on the emulator) is replaced like a bad number.
        let echo = self.out.is_empty() && s.trim_end().ends_with('?');
        if sentence_ok(&s, self.facts) && period_ok(&s, self.template) && !echo {
            emit(&s);
            self.out.push(s);
        } else {
            self.tripped = true;
            self.rejected = Some(s.clone());
            // Say the template's content once, not on top of what it already said.
            for t in sentences(self.template) {
                if !self.out.contains(&t) {
                    emit(&t);
                    self.out.push(t);
                }
            }
        }
    }

    /// Feeds a streamed piece; `emit` gets each finished, checked sentence.
    pub fn push(&mut self, piece: &str, emit: &mut dyn FnMut(&str)) {
        self.buf.push_str(piece);
        // Complete sentences are those followed by whitespace.
        loop {
            let mut cut = None;
            let chars: Vec<(usize, char)> = self.buf.char_indices().collect();
            for w in chars.windows(2) {
                if matches!(w[0].1, '.' | '!' | '?') && w[1].1.is_whitespace() {
                    cut = Some(w[1].0);
                    break;
                }
            }
            let Some(at) = cut else { break };
            let s = self.buf[..at].trim().to_string();
            self.buf = self.buf[at..].trim_start().to_string();
            if !s.is_empty() {
                self.take(s, emit);
            }
        }
    }

    /// The first rejected sentence so far.
    pub fn rejected(&self) -> Option<&str> {
        self.rejected.as_deref()
    }

    pub fn finish(self, emit: &mut dyn FnMut(&str)) -> (String, bool) {
        let (t, _, tripped) = self.finish_full(emit);
        (t, tripped)
    }

    /// Like [`finish`](Self::finish), also returning the first rejected sentence.
    pub fn finish_full(mut self, emit: &mut dyn FnMut(&str)) -> (String, Option<String>, bool) {
        let rest = std::mem::take(&mut self.buf);
        if !rest.trim().is_empty() {
            self.take(rest.trim().to_string(), emit);
        }
        (self.out.join(" "), self.rejected, self.tripped)
    }
}

/// The whole-text form of the guard: safe sentences kept, the template from the first bad one.
pub fn guard_reply(reply: &str, facts: &Facts, template: &str) -> (String, bool) {
    let mut g = SentenceGuard::new(facts, template);
    let mut sink = |_: &str| {};
    g.push(reply, &mut sink);
    g.push(" ", &mut sink);
    g.finish(&mut sink)
}

/// The prompt for rewording `template` (the facts as Rust wrote them) as a reply to `question`.
pub fn prompt(question: &str, template: &str, history: &[Turn]) -> String {
    let mut p = String::new();
    let start = history.len().saturating_sub(HISTORY);
    for t in &history[start..] {
        p.push_str(&format!("User: {}\nCoach: {}\n", t.user, t.reply));
    }
    p.push_str(&format!("User: {question}\nFacts: {template}\nCoach:"));
    p
}

/// Writes the reply with the model, streaming checked sentences to `on_sentence`. Falls back
/// to the template when there is no model, it fails, or it writes nothing.
pub fn write(
    model: &mut dyn TextModel,
    question: &str,
    facts: &Facts,
    template: &str,
    history: &[Turn],
    on_sentence: &mut dyn FnMut(&str),
) -> Reply {
    let fallback = |on_sentence: &mut dyn FnMut(&str)| {
        for s in sentences(template) {
            on_sentence(&s);
        }
        Reply { text: template.to_string(), by_model: false, guarded: false, rejected: None, error: None }
    };
    if !model.available() {
        return fallback(on_sentence);
    }
    let p = prompt(question, template, history);
    let req = Request { system: SYSTEM, prompt: &p, json_schema: None, max_tokens: 160, max_ms: 30_000 };
    let mut g = SentenceGuard::new(facts, template);
    let mut emitted = false;
    let result = {
        let mut on_token = |t: &str| {
            g.push(t, &mut |s: &str| {
                emitted = true;
                on_sentence(s);
            })
        };
        model.complete(&req, &mut on_token)
    };
    let (text, rejected, tripped) = g.finish_full(&mut |s: &str| {
        emitted = true;
        on_sentence(s);
    });
    match result {
        Ok(_) if !text.is_empty() => Reply { text, by_model: true, guarded: tripped, rejected, error: None },
        Err(e) if emitted => Reply { text, by_model: true, guarded: true, rejected, error: Some(e.to_string()) },
        _ if emitted => Reply { text, by_model: true, guarded: true, rejected, error: None },
        Err(e) => Reply { error: Some(e.to_string()), ..fallback(on_sentence) },
        Ok(_) => Reply { error: Some("empty output".into()), ..fallback(on_sentence) },
    }
}

/// True when a text has no numbers at all (used by tests and the eval report).
pub fn numberless(text: &str) -> bool {
    numbers_in(text).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{NoModel, Scripted};
    use budget_core::Centavos;

    fn facts() -> Facts {
        Facts::default().amount(Centavos::from_pesos(2_340)).amount(Centavos::from_pesos(410)).number(7)
    }
    const TPL: &str = "You've spent ₱2,340 on fuel this month. That's ₱410 more than last month.";

    #[test]
    fn splits_sentences_but_not_amounts() {
        assert_eq!(sentences("You spent ₱1,234.50 today. Nice! Keep going"), vec!["You spent ₱1,234.50 today.", "Nice!", "Keep going"]);
    }

    #[test]
    fn no_model_gives_the_template() {
        let mut said = Vec::new();
        let r = write(&mut NoModel, "gas this month?", &facts(), TPL, &[], &mut |s| said.push(s.to_string()));
        assert_eq!(r, Reply { text: TPL.into(), by_model: false, guarded: false, rejected: None, error: None });
        assert_eq!(said.len(), 2);
    }

    #[test]
    fn model_reply_with_only_facts_passes() {
        let mut m = Scripted::new(["₱2,340 on gas so far this month, ₱410 more than last month. That's 7 fill-ups."]);
        let mut said = Vec::new();
        let r = write(&mut m, "gas this month?", &facts(), TPL, &[], &mut |s| said.push(s.to_string()));
        assert!(r.by_model && !r.guarded);
        assert_eq!(said, vec!["₱2,340 on gas so far this month, ₱410 more than last month.", "That's 7 fill-ups."]);
    }

    #[test]
    fn a_period_the_facts_do_not_name_is_replaced() {
        let f = Facts::default().amount(Centavos::from_pesos(9_377)).amount(Centavos::from_pesos(670)).number(14);
        let tpl = "₱9,377 is safe to spend: about ₱670 a day for 14 days.";
        let mut m = Scripted::new(["You can still spend tonight as long as you stay within the ₱9,377 limit for the month."]);
        let r = write(&mut m, "Can I still spend tonight?", &f, tpl, &[], &mut |_| {});
        assert!(r.guarded);
        assert_eq!(r.text, tpl);
    }

    #[test]
    fn invented_number_is_replaced_from_that_sentence_on() {
        let mut m = Scripted::new(["You spent ₱2,340 on gas. At this rate that's ₱5,000 by month end. Ride safe!"]);
        let mut said = Vec::new();
        let r = write(&mut m, "gas?", &facts(), TPL, &[], &mut |s| said.push(s.to_string()));
        assert!(r.guarded);
        assert!(!r.text.contains("5,000"));
        assert!(!said.iter().any(|s| s.contains("5,000") || s.contains("Ride safe")));
        assert!(r.text.contains("₱410 more than last month"));
        // The diagnostics log gets the sentence that tripped the guard.
        assert_eq!(r.rejected.as_deref(), Some("At this rate that's ₱5,000 by month end."));
        assert_eq!(m.last_stats().map(|s| s.output_tokens), Some(15), "one per word");
    }

    #[test]
    fn empty_model_output_falls_back() {
        let mut m = Scripted::new([""]);
        let r = write(&mut m, "gas?", &facts(), TPL, &[], &mut |_| {});
        assert_eq!(r.text, TPL);
        assert!(!r.by_model);
        assert_eq!(r.error.as_deref(), Some("empty output"));
    }

    #[test]
    fn prompt_keeps_the_last_turns() {
        let h: Vec<Turn> = (0..9).map(|i| Turn { user: format!("q{i}"), reply: format!("a{i}") }).collect();
        let p = prompt("eh last month?", TPL, &h);
        assert!(!p.contains("q2") && p.contains("q3") && p.contains("q8"));
        assert!(p.ends_with("Coach:"));
    }

    /// A model that runs out of time: the template is shown and the error kept for the log.
    struct TooSlow;
    impl crate::runtime::TextModel for TooSlow {
        fn name(&self) -> &str {
            "slow"
        }
        fn complete(&mut self, req: &crate::runtime::Request<'_>, _: &mut dyn FnMut(&str)) -> Result<String, crate::runtime::ModelError> {
            assert!(req.max_ms > 0, "every reply has a time limit");
            Err(crate::runtime::ModelError::Timeout)
        }
    }

    #[test]
    fn a_reply_opening_with_a_question_is_replaced() {
        let facts = Facts::default().amount(budget_core::Centavos::from_pesos(600));
        let tpl = "You spent ₱600 on motorcycle fuel this month.";
        let (shown, tripped) = guard_reply("Magkano ang ₱600 sa gas this month? ", &facts, tpl);
        assert!(tripped);
        assert_eq!(shown, tpl);
        // A question after the answer is fine.
        let (shown, tripped) = guard_reply("₱600 on fuel this month. Want to set a fuel budget? ", &facts, tpl);
        assert!(!tripped && shown.ends_with('?'));
    }

    #[test]
    fn timeout_falls_back_to_the_template() {
        let facts = Facts::default().amount(budget_core::Centavos::from_pesos(300));
        let r = write(&mut TooSlow, "gas?", &facts, "₱300 on fuel today.", &[], &mut |_| {});
        assert_eq!(r.text, "₱300 on fuel today.");
        assert!(!r.by_model);
        assert_eq!(r.error.as_deref(), Some("model took too long"));
    }

}
