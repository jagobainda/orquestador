use std::io::{self, Write};

use orq_core::secrets::redact_secrets;
use serde::Serialize;
use serde_json::Value;

use crate::error::CliError;

pub fn print_json(value: &impl Serialize) -> Result<(), CliError> {
    print_text(&serde_json::to_string_pretty(value).map_err(serialization_error)?)
}

pub fn print_json_line(value: &impl Serialize) -> Result<(), CliError> {
    print_text(&serde_json::to_string(value).map_err(serialization_error)?)
}

pub fn print_text(text: &str) -> Result<(), CliError> {
    writeln!(io::stdout().lock(), "{text}").map_err(|error| {
        CliError::runtime(format!("error: no se pudo escribir la salida: {error}"))
    })
}

pub fn print_diagnostic(text: &str) {
    eprint!("{}", redact_secrets(text));
}

pub fn table(rows: &[impl Serialize], columns: &[&str]) -> Result<String, CliError> {
    if rows.is_empty() {
        return Ok("(sin datos)".into());
    }
    let cells = rows
        .iter()
        .map(|row| {
            let row = serde_json::to_value(row)?;
            Ok(columns.iter().map(|column| cell(&row[*column])).collect())
        })
        .collect::<Result<Vec<Vec<String>>, serde_json::Error>>()
        .map_err(serialization_error)?;
    let widths: Vec<usize> = columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            cells
                .iter()
                .map(|row| row[index].chars().count())
                .fold(column.chars().count(), usize::max)
        })
        .collect();
    let line = |values: &[&str]| {
        values
            .iter()
            .zip(&widths)
            .map(|(value, &width)| format!("{value:<width$}"))
            .collect::<Vec<_>>()
            .join("  ")
    };
    let mut lines = vec![line(columns)];
    lines.extend(
        cells
            .iter()
            .map(|row| line(&row.iter().map(String::as_str).collect::<Vec<_>>())),
    );
    Ok(lines.join("\n"))
}

fn cell(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        value => value.to_string(),
    }
}

fn serialization_error(error: serde_json::Error) -> CliError {
    CliError::runtime(format!("error: no se pudo serializar la salida: {error}"))
}
