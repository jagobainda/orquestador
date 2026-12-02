use chrono::Utc;
use orq_core::event::INPUT_SUMMARY_LIMIT;
use orq_core::interaction::{Interaction, Permission, PermissionAnswer, PermissionDecision};
use orq_engine::providers::bounded_text;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{allow, deny, display, is_nonblank};

pub(super) const MALFORMED: &str = "La solicitud de permiso no tiene un formato válido.";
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
) -> Option<(Interaction, Pending)> {
    let tool = request["tool_name"]
        .as_str()
        .filter(|tool| is_nonblank(tool))?;
    let input = request.get("input").filter(|input| input.is_object())?;
    let session_rules = if request["suppress_always_allow_rule"] == true {
        Vec::new()
    } else {
        session_rules(&request["permission_suggestions"])
    };
    let interaction = Interaction::Permission(Permission {
        id,
        source_agent_id,
        created_at: Utc::now(),
        tool: display(tool),
        input_summary: bounded_text(&input.to_string(), INPUT_SUMMARY_LIMIT),
        can_remember: !session_rules.is_empty(),
    });
    Some((
        interaction,
        Pending {
            input: input.clone(),
            session_rules,
        },
    ))
}

fn session_rules(suggestions: &Value) -> Vec<Value> {
    suggestions
        .as_array()
        .into_iter()
        .flatten()
        .filter(|suggestion| suggestion["type"] == "addRules" && suggestion["behavior"] == "allow")
        .map(|suggestion| {
            let mut rule = suggestion.clone();
            rule["destination"] = SESSION.into();
            rule
        })
        .collect()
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
