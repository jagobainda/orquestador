use std::collections::{HashMap, HashSet};

use orq_core::secrets::redact_secrets;
use serde_json::{Map, Value};

pub(super) fn redact_value(value: &mut Value) {
    match value {
        Value::String(text) => *text = redact_secrets(text).into_owned(),
        Value::Array(items) => items.iter_mut().for_each(redact_value),
        Value::Object(fields) => redact_fields(fields),
        _ => {}
    }
}

fn redact_fields(fields: &mut Map<String, Value>) {
    let entries: Vec<_> = std::mem::take(fields)
        .into_iter()
        .map(|(key, mut field)| {
            redact_value(&mut field);
            let redacted = redact_secrets(&key).into_owned();
            let literal = redacted == key;
            (redacted, literal, field)
        })
        .collect();
    let mut taken: HashSet<String> = entries
        .iter()
        .filter(|(_, literal, _)| *literal)
        .map(|(key, _, _)| key.clone())
        .collect();
    let mut copies = HashMap::new();
    for (key, literal, field) in entries {
        let key = if literal {
            key
        } else {
            unique_key(key, &mut taken, &mut copies)
        };
        fields.insert(key, field);
    }
}

fn unique_key(
    base: String,
    taken: &mut HashSet<String>,
    copies: &mut HashMap<String, usize>,
) -> String {
    let copy = copies.entry(base.clone()).or_insert(1);
    loop {
        let key = match *copy {
            1 => base.clone(),
            n => format!("{base}#{n}"),
        };
        *copy += 1;
        if taken.insert(key.clone()) {
            return key;
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const FIRST: &str = "sk-ABCDEFGHIJKLMNOP";
    const SECOND: &str = "sk-QRSTUVWXYZABCDEF";
    const THIRD: &str = "sk-GHIJKLMNOPQRSTUV";

    #[test]
    fn literal_keys_keep_their_names_and_redacted_keys_take_the_next_free_suffix() {
        let mut value = json!({
            FIRST: 1,
            SECOND: 2,
            "[redactado]#2": "literal",
            THIRD: 3,
        });

        redact_value(&mut value);

        let keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            keys,
            [
                "[redactado]",
                "[redactado]#3",
                "[redactado]#2",
                "[redactado]#4"
            ]
        );
        assert_eq!(value["[redactado]#2"], "literal");
        assert_eq!(value["[redactado]#4"], 3);
    }

    #[test]
    fn many_colliding_keys_are_all_kept() {
        let count = 2_000;
        let fields: Map<String, Value> = (0..count)
            .map(|index| (format!("sk-{index:016}ABCDEF"), json!(index)))
            .collect();
        let mut value = Value::Object(fields);

        redact_value(&mut value);

        let fields = value.as_object().unwrap();
        assert_eq!(fields.len(), count);
        assert_eq!(fields["[redactado]"], 0);
        assert_eq!(fields[&format!("[redactado]#{count}")], count - 1);
    }
}
