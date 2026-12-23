//! Coach lines (PLAN §9B.2). Rust picks the moment and computes every number into a
//! template sentence plus its facts; the model may reword it in the coach's voice, behind
//! the number guard, and the template is what shows with no model.

use crate::guard::Facts;
use crate::reply::{self, Reply};
use crate::runtime::TextModel;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    MorningBrief,
    AfterSpend,
    Why,
    EveningRecap,
    WeeklyReview,
    Payday,
    Celebration,
    /// Home's standing line about the pay period.
    Pace,
}

impl Moment {
    /// The key stored in `nudges.kind`.
    pub fn key(self) -> &'static str {
        match self {
            Moment::MorningBrief => "morning_brief",
            Moment::AfterSpend => "after_spend",
            Moment::Why => "why",
            Moment::EveningRecap => "evening_recap",
            Moment::WeeklyReview => "weekly_review",
            Moment::Payday => "payday",
            Moment::Celebration => "celebration",
            Moment::Pace => "pace",
        }
    }

    /// What the model is asked to do with the facts.
    fn ask(self) -> &'static str {
        match self {
            Moment::MorningBrief => "Write this morning's brief: today's budget and what is usual today.",
            Moment::AfterSpend => "React in one line to the spend just logged, with the new status.",
            Moment::Why => "Explain why this is amber or red, from the facts only.",
            Moment::EveningRecap => "Write tonight's short recap of the day.",
            Moment::WeeklyReview => "Write the weekly review with the one change to try.",
            Moment::Payday => "Write the payday note: saving first, then the plan.",
            Moment::Celebration => "Celebrate this win warmly in one or two lines.",
            Moment::Pace => "Say how this pay period is going and one next step.",
        }
    }
}

/// Tone follows the status (§9B.2): calm when green, concrete when amber, supportive after a miss.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Calm,
    Concrete,
    Supportive,
}

impl Tone {
    fn hint(self) -> &'static str {
        match self {
            Tone::Calm => "Tone: calm and short.",
            Tone::Concrete => "Tone: friendly and concrete. At most one small idea to try, as a suggestion, never an order to stop or cancel something.",
            Tone::Supportive => "Tone: supportive, a fresh start, never 'you failed'.",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Line {
    pub moment: Moment,
    pub tone: Tone,
    pub template: String,
    pub facts: Facts,
}

/// The line as it will be shown: model-worded when a model is loaded, else the template.
pub fn say(model: &mut dyn TextModel, line: &Line) -> Reply {
    let q = format!("{} {}", line.moment.ask(), line.tone.hint());
    let r = reply::write(model, &q, &line.facts, &line.template, &[], &mut |_| {});
    if r.by_model && bossy(&r.text) {
        return Reply { text: line.template.clone(), guarded: true, rejected: Some(r.text), ..r };
    }
    r
}

/// Orders and blame: the coach suggests and never shames (§9B.2). Qwen told the owner's phone
/// to "cancel your restaurant dates immediately"; such a line is replaced by the template.
fn bossy(text: &str) -> bool {
    let t = text.to_lowercase();
    ["immediately", "cancel your", "stop buying", "stop spending", "you must", "you failed", "you have to", "irresponsible"].iter().any(|w| t.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{NoModel, Scripted};
    use budget_core::Centavos;

    fn line() -> Line {
        Line {
            moment: Moment::MorningBrief,
            tone: Tone::Calm,
            template: "₱780 for today. Fridays usually run ₱700.".into(),
            facts: Facts::default().amount(Centavos::from_pesos(780)).amount(Centavos::from_pesos(700)),
        }
    }

    #[test]
    fn template_without_a_model() {
        assert_eq!(say(&mut NoModel, &line()).text, "₱780 for today. Fridays usually run ₱700.");
    }

    #[test]
    fn model_line_is_guarded() {
        let mut ok = Scripted::new(["Good morning! ₱780 for today; Fridays are fuel days, usually ₱700."]);
        let r = say(&mut ok, &line());
        assert!(r.by_model && !r.guarded);
        assert!(ok.seen[0].contains("Tone: calm"));
        let mut bad = Scripted::new(["Good morning! You can spend ₱1,000 today."]);
        let r = say(&mut bad, &line());
        assert!(r.guarded && !r.text.contains("1,000"));
    }

    #[test]
    fn an_order_is_replaced_by_the_template() {
        let mut m = Scripted::new(["₱780 for today. Stop buying online and cancel your restaurant dates immediately."]);
        let r = say(&mut m, &line());
        assert_eq!((r.text.as_str(), r.guarded), ("₱780 for today. Fridays usually run ₱700.", true));
    }
}
