use std::borrow::Cow;

use serde_json::Value;

pub fn quoted_list<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    items
        .into_iter()
        .map(|item| format!("'{item}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn value_list(values: &[Value]) -> String {
    match values.iter().map(Value::as_str).collect::<Option<Vec<_>>>() {
        Some(items) => quoted_list(items),
        None => Value::from(values).to_string(),
    }
}

pub fn value_text(value: &Value) -> Cow<'_, str> {
    value
        .as_str()
        .map_or_else(|| value.to_string().into(), Cow::Borrowed)
}

pub fn json_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "booleano",
        Value::Number(_) => "número",
        Value::String(_) => "cadena",
        Value::Array(_) => "lista",
        Value::Object(_) => "objeto",
    }
}

pub fn invalid_type(field: &str, value: &Value, expected: &str) -> String {
    format!(
        "{field}: tipo no válido ({}), se esperaba {expected}",
        json_type_name(value)
    )
}

pub fn boolean_flag(value: &Value, field: &str) -> Result<bool, String> {
    match value {
        Value::Null => Ok(false),
        Value::Bool(flag) => Ok(*flag),
        other => Err(invalid_type(field, other, "un booleano")),
    }
}

pub fn non_empty_str(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

pub fn has_content(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
    }
}

pub fn one_line(text: &str, limit: usize) -> String {
    let line = text
        .split(|character: char| {
            character.is_whitespace()
                || character.is_control()
                || matches!(
                    character,
                    '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                )
        })
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    match line.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn quoted_list_quotes_each_item_without_brackets() {
        assert_eq!(quoted_list(["codex"]), "'codex'");
        assert_eq!(quoted_list(["normal", "breve"]), "'normal', 'breve'");
        assert_eq!(quoted_list([]), "");
    }

    #[test]
    fn value_list_quotes_strings_and_falls_back_to_compact_json() {
        assert_eq!(value_list(&[json!("low"), json!("high")]), "'low', 'high'");
        assert_eq!(
            value_list(&[json!("inexistente"), json!(5)]),
            r#"["inexistente",5]"#
        );
    }

    #[test]
    fn value_text_keeps_strings_and_writes_other_values_as_json() {
        assert_eq!(value_text(&json!("rel\\dir")), "rel\\dir");
        assert_eq!(value_text(&json!(null)), "null");
        assert_eq!(value_text(&json!(true)), "true");
        assert_eq!(value_text(&json!(0.025)), "0.025");
        assert_eq!(
            value_text(&json!({"model": {"display_name": "Fable"}, "surface": null})),
            r#"{"model":{"display_name":"Fable"},"surface":null}"#
        );
    }

    #[test]
    fn json_type_name_uses_spanish_json_names() {
        let names: Vec<_> = [
            json!(null),
            json!("x"),
            json!(false),
            json!(1),
            json!(1.5),
            json!([]),
            json!({}),
        ]
        .iter()
        .map(json_type_name)
        .collect();
        assert_eq!(
            names,
            [
                "null", "cadena", "booleano", "número", "número", "lista", "objeto"
            ]
        );
    }

    #[test]
    fn boolean_flag_reads_null_as_false_and_names_the_field_without_the_value() {
        assert_eq!(boolean_flag(&json!(null), "x"), Ok(false));
        assert_eq!(boolean_flag(&json!(true), "x"), Ok(true));
        assert_eq!(
            boolean_flag(&json!("sk-ABCDEFGHIJKLMNOP"), "requiere_red"),
            Err("requiere_red: tipo no válido (cadena), se esperaba un booleano".into())
        );
        assert_eq!(
            boolean_flag(&json!(1), "exploracion"),
            Err("exploracion: tipo no válido (número), se esperaba un booleano".into())
        );
    }

    #[test]
    fn non_empty_str_accepts_only_non_empty_strings() {
        assert_eq!(non_empty_str(&json!("5.5")), Some("5.5"));
        assert_eq!(non_empty_str(&json!("")), None);
        assert_eq!(non_empty_str(&json!(5)), None);
        assert_eq!(non_empty_str(&json!(null)), None);
    }

    #[test]
    fn has_content_rejects_absent_false_zero_and_empty_values() {
        for empty in [
            json!(null),
            json!(false),
            json!(0),
            json!(""),
            json!([]),
            json!({}),
        ] {
            assert!(!has_content(&empty), "{empty}");
        }
        for present in [
            json!(true),
            json!(2),
            json!("x"),
            json!([0]),
            json!({"a": null}),
        ] {
            assert!(has_content(&present), "{present}");
        }
    }

    #[test]
    fn one_line_collapses_whitespace_and_controls_and_truncates() {
        assert_eq!(one_line("  hola\t\u{202e}mundo\n ", 20), "hola mundo");
        assert_eq!(one_line("abcdef", 6), "abcdef");
        assert_eq!(one_line("abcdefg", 6), "abcdef…");
    }
}
