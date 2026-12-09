use orch_core::FailureKind;

const STATUS_WORDS: [&str; 4] = ["status", "code", "error", "http"];

pub(crate) fn failure_kind(message: &str) -> FailureKind {
    let lower = message.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    let code = status_code(&lower);
    let status = |matches: fn(&str) -> bool| code.is_some_and(matches);
    if status(|code| code == "429") || says(&["rate limit", "rate_limit", "too many requests"]) {
        FailureKind::RateLimited
    } else if status(|code| code == "401" || code == "403")
        || says(&["auth", "unauthorized", "forbidden"])
    {
        FailureKind::Authentication
    } else if status(|code| code.starts_with('5')) || says(&["overloaded"]) {
        FailureKind::Server
    } else if says(&["context", "length"]) {
        FailureKind::MaxOutputTokens
    } else {
        FailureKind::Other(message.into())
    }
}

fn status_code(message: &str) -> Option<&str> {
    let words: Vec<&str> = message
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    words.iter().enumerate().find_map(|(at, word)| {
        let numbered = word.len() == 3 && word.bytes().all(|b| b.is_ascii_digit());
        let named = at == 0 || STATUS_WORDS.contains(&words[at - 1]);
        (numbered && named).then_some(*word)
    })
}
