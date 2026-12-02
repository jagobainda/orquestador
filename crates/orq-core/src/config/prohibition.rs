use regex::{Regex, escape};

use super::Policy;

pub fn prohibition<'a>(policy: &'a Policy, provider: &str, model: &str) -> Option<&'a str> {
    first_prohibition(
        policy
            .prohibited_models
            .iter()
            .flatten()
            .map(|rule| (rule.pattern.as_str(), rule.reason.as_str())),
        provider,
        model,
    )
}

pub(super) fn first_prohibition<'a>(
    rules: impl IntoIterator<Item = (&'a str, &'a str)>,
    provider: &str,
    model: &str,
) -> Option<&'a str> {
    let reference = format!("{provider}/{model}").to_lowercase();
    rules.into_iter().find_map(|(pattern, reason)| {
        let pattern = pattern.to_lowercase();
        let matched = if pattern.contains(['*', '?', '[']) {
            compile_pattern(&pattern).is_some_and(|pattern| pattern.is_match(&reference))
        } else {
            pattern == reference
        };
        matched.then_some(reason)
    })
}

fn compile_pattern(pattern: &str) -> Option<Regex> {
    let mut regex = String::from(r"(?s)\A");
    let mut characters = pattern.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '*' => {
                while characters.next_if_eq(&'*').is_some() {}
                regex.push_str(".*");
            }
            '?' => regex.push('.'),
            '[' => {
                let mut class = characters.clone();
                let negated = class.next_if_eq(&'!').is_some();
                let mut members = Vec::new();
                members.extend(class.next_if_eq(&']'));
                let Some(length) = class.clone().position(|character| character == ']') else {
                    regex.push_str(r"\[");
                    continue;
                };
                members.extend(class.by_ref().take(length));
                class.next();
                add_class(&mut regex, &members, negated)?;
                characters = class;
            }
            literal => regex.push_str(&escape(literal.encode_utf8(&mut [0; 4]))),
        }
    }
    regex.push_str(r"\z");
    Regex::new(&regex).ok()
}

fn add_class(target: &mut String, mut members: &[char], negated: bool) -> Option<()> {
    let mut contents = String::new();
    while !members.is_empty() {
        match members {
            [start, '-', end, rest @ ..] => {
                if start <= end {
                    contents.push_str(&escape(&start.to_string()));
                    contents.push('-');
                    contents.push_str(&escape(&end.to_string()));
                }
                members = rest;
            }
            [literal, rest @ ..] => {
                contents.push_str(&escape(&literal.to_string()));
                members = rest;
            }
            [] => unreachable!(),
        }
    }
    if contents.is_empty() {
        if negated {
            target.push('.');
            return Some(());
        }
        return None;
    }
    target.push('[');
    if negated {
        target.push('^');
    }
    target.push_str(&contents);
    target.push(']');
    Some(())
}
