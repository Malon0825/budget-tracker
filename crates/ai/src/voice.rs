//! Turning a heard sentence into something the assistant can act on (PLAN §9A.5): yes/no to a
//! draft ("oo", "sige", "hindi"), and the transcript cleaned for the same rules the typed chat
//! uses.

/// Whether the user said yes or no to "Log these?". `None` when it was something else, so the
/// draft is asked again or the new sentence answered; a yes is never guessed.
pub fn confirmation(text: &str) -> Option<bool> {
    let t = text.to_lowercase();
    let words: Vec<&str> = t.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).collect();
    if words.is_empty() || words.len() > 6 || words.iter().any(|w| w.chars().any(|c| c.is_ascii_digit())) {
        return None;
    }
    const NO: &[&str] = &["no", "nope", "hindi", "hinde", "huwag", "wag", "cancel", "mali", "wrong", "don't", "dont", "ayaw", "not"];
    const YES: &[&str] = &["yes", "yeah", "yep", "yup", "oo", "opo", "oho", "sige", "ok", "okay", "okey", "sure", "tama", "correct", "right", "confirm", "go"];
    // Any "no" wins: a wrong save is worse than asking again.
    if words.iter().any(|w| NO.contains(w)) {
        return Some(false);
    }
    // "log it", "save it", "i-log mo na": the verb itself.
    const FILL: &[&str] = &["log", "save", "it", "that", "them", "both", "these", "please", "na", "po", "lang", "mo", "i", "nga", "yan", "ahead", "the"];
    let yes = words.iter().any(|w| YES.contains(w)) || matches!(words[0], "log" | "save") || (words[0] == "i" && words.get(1) == Some(&"log"));
    let only = words.iter().all(|w| YES.contains(w) || FILL.contains(w));
    (yes && only).then_some(true)
}

/// The transcript as the typed rules expect it: amounts as digits, no trailing full stop.
pub fn clean(transcript: &str) -> String {
    let t = budget_core::speech::spoken_numbers(transcript.trim());
    t.trim_end_matches(['.', ',']).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yes_no_or_neither() {
        for t in ["Oo.", "oo, sige", "Yes!", "Sige na", "okay log it", "log both", "Tama yan", "go ahead", "i-log mo na"] {
            assert_eq!(confirmation(t), Some(true), "{t}");
        }
        for t in ["Hindi", "no", "wag na", "mali yan", "yes no", "don't log it", "cancel"] {
            assert_eq!(confirmation(t), Some(false), "{t}");
        }
        // A misheard yes, a new spend or a question is not a yes.
        for t in ["Utside.", "", "yes 300 lang", "magkano sa gas", "how much is safe to spend today", "okay what about food"] {
            assert_eq!(confirmation(t), None, "{t}");
        }
    }

    #[test]
    fn heard_spends_read_like_typed_ones() {
        // The transcript Deepgram returned for a spoken "Nag-gas ako three hundred, tapos one
        // eighty sa merienda" (Nova-3, tl/multi).
        let t = clean("Nag-gas ako 300, tapos 1 80 sa merienda.");
        let items = crate::quickadd::split_items(&t);
        let read: Vec<_> = items.iter().map(|i| crate::quickadd::parse(i)).map(|d| (d.amount.unwrap().get(), d.category)).collect();
        assert_eq!(read, vec![(30_000, Some("fuel")), (18_000, Some("snacks"))]);
    }
}
