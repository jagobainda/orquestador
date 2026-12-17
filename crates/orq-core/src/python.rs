use std::borrow::Cow;
use std::fmt::Write;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

pub fn python_string_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut repr = String::new();
    repr.push(quote);
    for character in text.chars() {
        match character {
            '\n' => repr.push_str(r"\n"),
            '\r' => repr.push_str(r"\r"),
            '\t' => repr.push_str(r"\t"),
            '\\' => repr.push_str(r"\\"),
            character if character == quote => {
                repr.push('\\');
                repr.push(character);
            }
            character if character.is_control() && (character as u32) < 256 => {
                write!(repr, "\\x{:02x}", character as u32).unwrap();
            }
            character => repr.push(character),
        }
    }
    repr.push(quote);
    repr
}

pub fn python_repr(value: &Value) -> Cow<'_, str> {
    match value {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(number) => number.to_string().into(),
        Value::String(string) => python_string_repr(string).into(),
        Value::Array(values) => python_list_repr(values).into(),
        Value::Object(object) => format!(
            "{{{}}}",
            object
                .iter()
                .map(|(key, value)| format!("{}: {}", python_string_repr(key), python_repr(value)))
                .collect::<Vec<_>>()
                .join(", ")
        )
        .into(),
    }
}

pub fn python_list_repr(values: &[Value]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| python_repr(value).into_owned())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

pub fn python_text(value: &Value) -> Cow<'_, str> {
    value
        .as_str()
        .map_or_else(|| python_repr(value), Cow::Borrowed)
}

pub fn python_type(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(number) if number.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

pub fn python_number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_bool().map(|boolean| u8::from(boolean).into()))
}

pub fn python_equal(left: &Value, right: &Value) -> bool {
    left == right
        || left.is_number() != right.is_number()
            && python_number(left)
                .zip(python_number(right))
                .is_some_and(|(left, right)| left == right)
        || left.is_f64() != right.is_f64()
            && left
                .as_f64()
                .zip(right.as_f64())
                .is_some_and(|(left, right)| left == right)
}

pub fn python_tuple<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let items = items
        .into_iter()
        .map(python_string_repr)
        .collect::<Vec<_>>();
    let trailing = if items.len() == 1 { "," } else { "" };
    format!("({}{trailing})", items.join(", "))
}

pub fn python_string_list<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    format!(
        "[{}]",
        items
            .into_iter()
            .map(python_string_repr)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

pub fn python_truth(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(boolean) => *boolean,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(string) => !string.is_empty(),
        Value::Array(array) => !array.is_empty(),
        Value::Object(object) => !object.is_empty(),
    }
}

pub fn python_truth_field<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    Value::deserialize(deserializer).map(|value| python_truth(&value))
}

pub fn python_text_mode(text: &str) -> String {
    if cfg!(windows) {
        text.replace('\n', "\r\n")
    } else {
        text.to_owned()
    }
}

pub fn python_iso_seconds(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Secs, false)
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;

    use super::python_iso_seconds;

    #[test]
    fn formats_like_python_isoformat_with_seconds() {
        let time = DateTime::from_timestamp(1_797_501_600, 987_654_321).unwrap();
        assert_eq!(python_iso_seconds(time), "2026-12-17T10:00:00+00:00");
    }
}
