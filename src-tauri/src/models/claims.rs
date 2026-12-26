//! Local checks that an extracted fact agrees with the quote it cites.
//!
//! This is a word-level check, not language understanding. It catches flipped
//! decisions, changed numbers and unrelated quotes, and leaves the rest alone.
use std::collections::HashSet;

const NEGATORS: &[&str] = &[
    "not", "no", "never", "cannot", "cant", "wont", "dont", "didnt", "doesnt", "isnt", "wasnt",
    "arent", "shouldnt", "without", "neither", "nor", "none",
];
/// Word starts that make a statement negative by themselves.
const NEGATIVE: &[&str] = &[
    "reject", "declin", "refus", "cancel", "avoid", "against", "drop", "skip", "exclud", "abandon",
    "stop", "remov", "disabl", "discard", "deny", "denied", "dismiss", "expensive", "unsuitable",
    "unable", "fail", "forbid", "prohibit", "ban", "ruled", "costly", "pricey",
];
const FILLER: &[&str] = &[
    "is", "it", "in", "of", "on", "to", "by", "we", "us", "an", "as", "at", "be", "do", "he", "if",
    "me", "my", "or", "so", "up", "am", "she", "him",
    "the", "and", "for", "that", "this", "with", "from", "has", "have", "had", "was", "were",
    "are", "will", "would", "should", "user", "they", "their", "our", "his", "her", "its", "you",
    "your", "been", "being", "into", "about", "can", "does", "did",
];
const CLAUSE_BREAKS: &[&str] = &["but", "because", "instead", "rather", "although", "though", "while", "since"];

fn is_negator(word: &str) -> bool {
    NEGATORS.contains(&word)
}

fn is_negative(word: &str) -> bool {
    NEGATIVE.iter().any(|stem| word.starts_with(stem))
        // Ordinary words that share a stem with the list above.
        && !["bank", "band", "banner", "dropdown", "dropbox", "unfail"].iter().any(|ok| word.starts_with(ok))
}

struct Clause {
    words: HashSet<String>,
    negative: bool,
}

fn clauses(text: &str) -> Vec<Clause> {
    let text = text.to_lowercase().replace(['\'', '\u{2019}'], "");
    let mut groups: Vec<Vec<String>> = vec![vec![]];
    for part in text.split([',', '.', ';', ':', '!', '?', '\n', '(', ')']) {
        groups.push(vec![]);
        for word in part.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()) {
            if CLAUSE_BREAKS.contains(&word) {
                groups.push(vec![]);
            } else {
                groups.last_mut().unwrap().push(word.to_owned());
            }
        }
    }
    groups
        .into_iter()
        .filter(|words| !words.is_empty())
        .map(|words| {
            let mut negators = vec![];
            let mut verbs = 0;
            let mut undone = 0;
            for (index, word) in words.iter().enumerate() {
                if is_negator(word) {
                    negators.push(index);
                } else if is_negative(word) {
                    // "did not reject" is positive.
                    if negators.last().is_some_and(|at| index - at <= 2) {
                        negators.pop();
                        undone += 1;
                    }
                    verbs += 1;
                }
            }
            Clause {
                negative: !negators.is_empty() || verbs > undone,
                words: words.iter().filter(|word| is_content(word)).map(|word| stem(word)).collect(),
            }
        })
        .collect()
}

fn is_content(word: &str) -> bool {
    word.chars().count() >= 2
        && !FILLER.contains(&word)
        && !is_negator(word)
        && !is_negative(word)
        && !word.chars().all(|c| c.is_ascii_digit())
}

/// A short prefix matches "deploys" with "deployment" without a dictionary.
fn stem(word: &str) -> String {
    word.chars().take(5).collect::<String>().trim_end_matches('s').to_owned()
}

fn numbers(text: &str) -> HashSet<u64> {
    let chars: Vec<char> = text.chars().collect();
    // Join "1,000" but keep "3, 4" apart.
    let joined: String = chars
        .iter()
        .enumerate()
        .filter(|(i, c)| {
            !(**c == ','
                && *i > 0
                && chars[i - 1].is_ascii_digit()
                && chars[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count() == 3)
        })
        .map(|(_, c)| *c)
        .collect();
    joined
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|digits| digits.parse().ok())
        .collect()
}

pub fn contradicts(fact: &str, quote: &str) -> bool {
    // The word lists are English. Never judge other languages with them.
    if !fact.is_ascii() && !fact.replace('\u{2019}', "").is_ascii()
        || !quote.is_ascii() && !quote.replace('\u{2019}', "").is_ascii()
    {
        return false;
    }
    let quoted = numbers(quote);
    let wrong_number = !quoted.is_empty()
        && numbers(fact).iter().any(|n| {
            // Years may be resolved from context and 5 PM may be written as 17:00.
            !(1900..2100).contains(n)
                && *n != 0
                && !quoted.contains(n)
                && !(*n <= 24 && (quoted.contains(&(n + 12)) || (*n > 12 && quoted.contains(&(n - 12)))))
        });
    if wrong_number {
        return true;
    }
    let source = clauses(quote);
    let mut related = false;
    for claim in clauses(fact) {
        let overlap = |clause: &Clause| clause.words.intersection(&claim.words).count();
        let best = source.iter().map(overlap).max().unwrap_or(0);
        if best == 0 {
            continue;
        }
        related = true;
        if source.iter().filter(|clause| overlap(clause) == best).all(|clause| clause.negative != claim.negative) {
            return true;
        }
    }
    !related
}

#[cfg(test)]
mod tests {
    use super::contradicts;

    #[test]
    fn rejects_flipped_decisions_changed_numbers_and_unrelated_quotes() {
        for (fact, quote) in [
            ("The client rejected Rust", "We chose Rust for the client."),
            ("The team will use Redis", "We won't use Redis for this."),
            ("The team approved the vendor", "The vendor was rejected by the team"),
            ("The API allows 1000 requests", "The API allows 100 requests per minute"),
            ("The user prefers window seats", "Quarterly revenue grew in the north"),
        ] {
            assert!(contradicts(fact, quote), "accepted {fact:?} from {quote:?}");
        }
    }

    #[test]
    fn keeps_supported_paraphrases() {
        for (fact, quote) in [
            ("The client will use Rust", "We chose Rust for the client."),
            ("The team chose Rust", "We chose Rust, not Go."),
            ("The team rejected Go", "We chose Rust, not Go tooling. Go was rejected."),
            ("InvoiceOwl was rejected over its price", "InvoiceOwl is too expensive for us"),
            ("The team did not reject the plan", "The plan was approved"),
            ("The plan costs $1,000", "The plan is 1000 dollars"),
            ("The build is due at 17:00 on January 2, 2026", "Build due January 2 at 5 PM"),
            ("The bank account uses banner alerts", "Bank account alerts appear in a banner"),
            ("El cliente rechaz\u{f3} Rust", "Elegimos Rust"),
            ("Deployments happen on Fridays", "We deploy every Friday"),
        ] {
            assert!(!contradicts(fact, quote), "dropped {fact:?} from {quote:?}");
        }
    }
}
