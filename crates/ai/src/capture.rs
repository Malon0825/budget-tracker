//! Payment messages in wording the rules don't know (PLAN §9B.1 "model fallback for unknown
//! formats"). The model says only which way the money went (a fixed choice) and copies the
//! other party's words from the message; the amount was already read by rules and is never
//! asked for. The result always waits for the user in the inbox.

use budget_core::capture::{Flow, Parsed, Unknown, flow_by_words, party_by_words};

use crate::runtime::{Request, TextModel};

const SYSTEM: &str = "You read one payment message from a Philippine bank or e-wallet (English or Tagalog). \
Say which way the money went for the owner of the phone: \"spent\" (paid a shop or a bill), \"sent\" (to a person), \
\"received\" (money came in), or \"none\" (no money moved: an offer, a reminder, a balance). \
Copy the other party's name exactly as written, or \"\" if there is none.";

const SCHEMA: &str = r#"{"type":"object","properties":{"flow":{"enum":["spent","sent","received","none"]},"party":{"type":"string","maxLength":60}},"required":["flow","party"],"additionalProperties":false}"#;

/// The reading, and who made it ("model" or "words"). `None`: no money moved.
pub fn read(model: &mut dyn TextModel, unknown: Unknown, text: &str) -> (Option<Parsed>, &'static str) {
    let short: String = text.chars().take(600).collect();
    let prompt = format!("Message:\n{short}\n\nAnswer in JSON.");
    let req = Request { system: SYSTEM, prompt: &prompt, json_schema: Some(SCHEMA), max_tokens: 48, max_ms: 15_000 };
    let answer = model
        .complete(&req, &mut |_| {})
        .ok()
        .and_then(|o| serde_json::from_str::<serde_json::Value>(o.trim()).ok());
    if let Some(v) = answer {
        let flow = match v["flow"].as_str() {
            Some("spent") => Some(Flow::Spent),
            Some("sent") => Some(Flow::Sent),
            Some("received") => Some(Flow::Received),
            Some("none") => return (None, "model"),
            _ => None,
        };
        if let Some(f) = flow {
            return (Some(unknown.with(text, f, v["party"].as_str())), "model");
        }
    }
    // No model, or an unusable answer: plain payment words.
    (flow_by_words(text).map(|f| unknown.with(text, f, party_by_words(text).as_deref())), "words")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{NoModel, Scripted};
    use budget_core::Centavos;
    use budget_core::capture::unknown;

    const T: &str = "BPI: PHP 1,250.00 was debited from your account for MERALCO. Ref No. 99887766";

    #[test]
    fn model_picks_the_direction_and_never_the_amount() {
        let mut m = Scripted::new([r#"{"flow":"spent","party":"MERALCO"}"#]);
        let (p, by) = read(&mut m, unknown("BPI", T).unwrap(), T);
        let p = p.unwrap();
        assert_eq!((p.flow, p.amount, p.counterparty.as_deref(), by), (Flow::Spent, Centavos::from_pesos(1_250), Some("MERALCO"), "model"));
        // An invented party is dropped; "none" means nothing is kept.
        let mut m = Scripted::new([r#"{"flow":"spent","party":"Shopee"}"#, r#"{"flow":"none","party":""}"#]);
        assert_eq!(read(&mut m, unknown("BPI", T).unwrap(), T).0.unwrap().counterparty, None);
        assert!(read(&mut m, unknown("BPI", T).unwrap(), T).0.is_none());
    }

    #[test]
    fn without_a_model_plain_words_decide() {
        let (p, by) = read(&mut NoModel, unknown("BPI", T).unwrap(), T);
        let p = p.unwrap();
        assert_eq!((p.flow, p.counterparty.as_deref(), by), (Flow::Spent, Some("MERALCO"), "words"));
        let mut bad = Scripted::new(["not json"]);
        assert_eq!(read(&mut bad, unknown("BPI", T).unwrap(), T).1, "words");
    }
}
