use chrono::Utc;
use orq_core::interaction::{
    Interaction, Permission, PermissionAnswer, PermissionDecision, RememberRule,
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{allow, deny, display, is_nonblank};

const MALFORMED: &str = "La solicitud de permiso no tiene un formato válido.";
const TOO_LONG: &str =
    "La entrada supera 256 KiB y no se puede revisar entera. Divide la operación.";
const INPUT_LIMIT: usize = 256 * 1024;
const DENIED: &str = "El usuario denegó el permiso.";
const CANNOT_REMEMBER: &str = "Solo se puede recordar un permiso permitido que lo admita.";
const SESSION: &str = "session";

pub(super) struct Pending {
    input: Value,
    session_rules: Vec<Value>,
}

pub(super) fn open(
    id: Uuid,
    source_agent_id: Option<String>,
    request: &Value,
) -> Result<(Interaction, Pending), &'static str> {
    let tool = request["tool_name"]
        .as_str()
        .filter(|tool| is_nonblank(tool))
        .ok_or(MALFORMED)?;
    let input = request
        .get("input")
        .filter(|input| input.is_object())
        .ok_or(MALFORMED)?;
    let shown = input.to_string();
    if shown.len() > INPUT_LIMIT {
        return Err(TOO_LONG);
    }
    let (session_rules, remember_rules) = if request["suppress_always_allow_rule"] == true {
        (Vec::new(), Vec::new())
    } else {
        session_rules(&request["permission_suggestions"])
    };
    let interaction = Interaction::Permission(Permission {
        id,
        source_agent_id,
        created_at: Utc::now(),
        tool: display(tool),
        input_summary: shown,
        remember_rules: remember_rules.concat(),
    });
    Ok((
        interaction,
        Pending {
            input: input.clone(),
            session_rules,
        },
    ))
}

fn session_rules(suggestions: &Value) -> (Vec<Value>, Vec<Vec<RememberRule>>) {
    suggestions
        .as_array()
        .into_iter()
        .flatten()
        .filter(|suggestion| suggestion["type"] == "addRules" && suggestion["behavior"] == "allow")
        .filter_map(|suggestion| {
            let rules = Vec::<RememberRule>::deserialize(&suggestion["rules"])
                .ok()
                .filter(|rules| !rules.is_empty())?;
            let mut rule = suggestion.clone();
            rule["destination"] = SESSION.into();
            Some((rule, rules))
        })
        .unzip()
}

impl Pending {
    pub(super) fn reply(&self, answer: PermissionAnswer) -> Result<Value, &'static str> {
        match (answer.decision, answer.remember) {
            (PermissionDecision::Deny, false) => Ok(deny(DENIED)),
            (PermissionDecision::Allow, false) => Ok(allow(self.input.clone())),
            (PermissionDecision::Allow, true) if !self.session_rules.is_empty() => {
                let mut response = allow(self.input.clone());
                response["updatedPermissions"] = json!(self.session_rules);
                Ok(response)
            }
            _ => Err(CANNOT_REMEMBER),
        }
    }
}
