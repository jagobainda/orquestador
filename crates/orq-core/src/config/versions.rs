use std::collections::HashSet;
use std::sync::LazyLock;

use regex::{Regex, escape};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Model, Policy, ProhibitionMatcher, Provider};
use crate::text::non_empty_str;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VersionNotice {
    #[serde(rename = "familia")]
    pub family: Value,
    #[serde(rename = "actual")]
    pub current: String,
    #[serde(rename = "version_actual")]
    pub current_version: Value,
    #[serde(rename = "nueva")]
    pub new: String,
    #[serde(rename = "version_nueva")]
    pub new_version: String,
    #[serde(rename = "aviso")]
    pub warning: String,
    #[serde(rename = "sugerencia")]
    pub suggestion: String,
}

type VersionKey = Vec<(usize, String)>;

static DECIMAL_DIGIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d\z").unwrap());

pub fn detect_new_versions<'a>(
    provider: &Provider,
    catalog: impl IntoIterator<Item = &'a str>,
    policy: &Policy,
) -> Vec<VersionNotice> {
    let catalog: Vec<_> = catalog.into_iter().collect();
    let mut families = Vec::<(&Model, &str, &str, VersionKey)>::new();
    let mut enabled = HashSet::new();
    for model in provider.models.iter().filter(|model| model.enabled) {
        enabled.insert(model.id.as_str());
        let (Some(version), Some(family)) =
            (non_empty_str(&model.version), non_empty_str(&model.family))
        else {
            continue;
        };
        let Some(key) = version_key(version) else {
            continue;
        };
        match families
            .iter_mut()
            .find(|(_, _, existing_family, _)| *existing_family == family)
        {
            Some((existing, existing_version, _, existing_key)) if key > *existing_key => {
                *existing = model;
                *existing_version = version;
                *existing_key = key;
            }
            Some(_) => (),
            None => families.push((model, version, family, key)),
        }
    }

    let prohibitions = ProhibitionMatcher::new(policy);
    let mut notices = Vec::new();
    for (model, current_version, family, current_key) in families {
        let Some(pattern) = version_pattern(&model.id, current_version) else {
            continue;
        };
        let mut best = None::<(VersionKey, &str, String)>;
        for &id in &catalog {
            if id.is_empty() || enabled.contains(id) {
                continue;
            }
            let Some(captures) = pattern.captures(id) else {
                continue;
            };
            let version = captures[1].replace('-', ".");
            if let Some(key) = version_key(&version)
                && key > current_key
                && best.as_ref().is_none_or(|(best_key, _, _)| key > *best_key)
                && prohibitions.reason(&provider.id, id).is_none()
            {
                best = Some((key, id, version));
            }
        }
        if let Some((_, id, version)) = best {
            let provider_id = &provider.id;
            let current = &model.id;
            let warning = format!(
                "{provider_id}: el catálogo ofrece {id} (v{version}), más nueva que {current} (v{current_version}) en la familia {family}"
            );
            let suggestion = format!(
                "Añade {id} en proveedores.json (y deshabilita {current}), ejecuta `orq validar` y banea la anterior: `orq modelo banear --proveedor {provider_id} --modelo {current} --motivo \"versión antigua: sustituida por {id}\"`"
            );
            notices.push(VersionNotice {
                family: model.family.clone(),
                current: current.clone(),
                current_version: model.version.clone(),
                new: id.into(),
                new_version: version,
                warning,
                suggestion,
            });
        }
    }
    notices
}

fn version_key(version: &str) -> Option<VersionKey> {
    let mut parts = version
        .trim()
        .split(['.', '-'])
        .map(|part| {
            if part.is_empty() {
                return None;
            }
            let digits = part
                .chars()
                .map(decimal_digit)
                .collect::<Option<String>>()?;
            let digits = digits.trim_start_matches('0');
            Some((digits.len(), digits.to_owned()))
        })
        .collect::<Option<Vec<_>>>()?;
    while parts.len() > 1 && parts.last().is_some_and(|(len, _)| *len == 0) {
        parts.pop();
    }
    Some(parts)
}

fn is_decimal_digit(character: char) -> bool {
    DECIMAL_DIGIT.is_match(character.encode_utf8(&mut [0; 4]))
}

fn decimal_digit(character: char) -> Option<char> {
    if character.is_ascii_digit() {
        return Some(character);
    }
    if !is_decimal_digit(character) {
        return None;
    }
    let code = character as u32;
    let start = (0..code)
        .rev()
        .take_while(|&code| char::from_u32(code).is_some_and(is_decimal_digit))
        .count();
    Some(char::from(b'0' + (start % 10) as u8))
}

fn version_pattern(model: &str, version: &str) -> Option<Regex> {
    for (token, separator) in [
        (version.to_owned(), r"\."),
        (version.replace('.', "-"), "-"),
    ] {
        let matched = model.char_indices().find_map(|(start, _)| {
            let suffix = model[start..].strip_prefix(&token)?;
            let prefix = &model[..start];
            if prefix.chars().next_back().is_some_and(is_decimal_digit)
                || suffix.chars().next().is_some_and(is_decimal_digit)
            {
                return None;
            }
            Some((prefix, suffix))
        });
        if let Some((prefix, suffix)) = matched {
            return Regex::new(&format!(
                r"\A{}(\d+(?:{separator}\d+)*){}\z",
                escape(prefix),
                escape(suffix)
            ))
            .ok();
        }
    }
    None
}
