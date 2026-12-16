use std::cell::OnceCell;

use regex::{Regex, escape};

use super::Policy;

pub fn prohibition<'a>(policy: &'a Policy, provider: &str, model: &str) -> Option<&'a str> {
    ProhibitionMatcher::new(policy).reason(provider, model)
}

pub struct ProhibitionMatcher<'a> {
    rules: Vec<(Pattern, &'a str)>,
}

impl<'a> ProhibitionMatcher<'a> {
    pub fn new(policy: &'a Policy) -> Self {
        Self::from_rules(
            policy
                .prohibited_models
                .iter()
                .flatten()
                .map(|rule| (rule.pattern.as_str(), rule.reason.as_str())),
        )
    }

    pub(super) fn from_rules(rules: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let rules = rules
            .into_iter()
            .map(|(pattern, reason)| {
                let pattern = pattern.to_lowercase();
                let pattern = if pattern.contains(['*', '?', '[']) {
                    Pattern::Wildcard(pattern, OnceCell::new())
                } else {
                    Pattern::Literal(pattern)
                };
                (pattern, reason)
            })
            .collect();
        Self { rules }
    }

    pub fn reason(&self, provider: &str, model: &str) -> Option<&'a str> {
        let reference = format!("{provider}/{model}").to_lowercase();
        self.rules
            .iter()
            .find_map(|(pattern, reason)| pattern.matches(&reference).then_some(*reason))
            .filter(|reason| !reason.is_empty())
    }
}

enum Pattern {
    Literal(String),
    Wildcard(String, OnceCell<Option<Regex>>),
}

impl Pattern {
    fn matches(&self, reference: &str) -> bool {
        match self {
            Self::Literal(pattern) => pattern == reference,
            Self::Wildcard(pattern, regex) => regex
                .get_or_init(|| compile_pattern(pattern))
                .as_ref()
                .is_some_and(|regex| regex.is_match(reference)),
        }
    }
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
                    contents.push_str(&escape(start.encode_utf8(&mut [0; 4])));
                    contents.push('-');
                    contents.push_str(&escape(end.encode_utf8(&mut [0; 4])));
                }
                members = rest;
            }
            [literal, rest @ ..] => {
                contents.push_str(&escape(literal.encode_utf8(&mut [0; 4])));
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
