use orq_core::event::TEXT_LIMIT;
use orq_core::interaction::Answer;
use orq_core::projection::{ClosedInteraction, InteractionOutcome, task_agent_id};
use orq_core::secrets::bounded_text;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    BrokerDecision, CanUseToolRequest, ControlReply, HostError, InteractionAnswer,
    InteractionBroker, InteractionId,
};

mod permission;
mod question;

const QUESTION_TOOL: &str = "AskUserQuestion";
const WRONG_KIND: &str = "La respuesta no corresponde al tipo de interacción.";

#[derive(Default)]
pub struct ClaudeInteractions {
    pending: Vec<Pending>,
}

struct Pending {
    id: Uuid,
    request_id: String,
    request: PendingRequest,
}

enum PendingRequest {
    Question(question::Pending),
    Permission(permission::Pending),
}

impl InteractionBroker for ClaudeInteractions {
    fn open(&mut self, request: CanUseToolRequest) -> BrokerDecision {
        let CanUseToolRequest {
            request_id,
            request,
        } = request;
        let id = Uuid::new_v4();
        let source_agent_id = request["agent_id"]
            .as_str()
            .filter(|agent| is_nonblank(agent))
            .map(|agent| task_agent_id(&display(agent)));
        let opened = if request["tool_name"] == QUESTION_TOOL {
            question::open(id, source_agent_id, &request["input"])
                .map(|(interaction, pending)| (interaction, PendingRequest::Question(pending)))
                .ok_or(question::MALFORMED)
        } else {
            permission::open(id, source_agent_id, &request)
                .map(|(interaction, pending)| (interaction, PendingRequest::Permission(pending)))
        };
        match opened {
            Ok((interaction, request)) => {
                self.pending.push(Pending {
                    id,
                    request_id,
                    request,
                });
                BrokerDecision::Open(interaction)
            }
            Err(message) => BrokerDecision::Reply(ControlReply {
                request_id,
                response: deny(message),
            }),
        }
    }

    fn answer(
        &mut self,
        interaction: InteractionId,
        answer: InteractionAnswer,
    ) -> Result<ControlReply, HostError> {
        let index = self
            .pending
            .iter()
            .position(|pending| pending.id == interaction)
            .ok_or(HostError::StaleInteraction)?;
        let response = match (&self.pending[index].request, answer) {
            (PendingRequest::Question(question), Answer::Question(reply)) => question.reply(reply),
            (PendingRequest::Permission(permission), Answer::Permission(answer)) => {
                permission.reply(answer)
            }
            _ => Err(WRONG_KIND),
        }
        .map_err(|message| HostError::InvalidAnswer(message.into()))?;
        Ok(ControlReply {
            request_id: self.pending.remove(index).request_id,
            response,
        })
    }

    fn withdraw(&mut self, request_id: &str) -> Option<ClosedInteraction> {
        let index = self
            .pending
            .iter()
            .position(|pending| pending.request_id == request_id)?;
        Some(closed(
            self.pending.remove(index),
            InteractionOutcome::Withdrawn,
        ))
    }

    fn withdraw_all(&mut self, reason: &str) -> Vec<(ClosedInteraction, ControlReply)> {
        self.pending
            .drain(..)
            .map(|pending| {
                let reply = ControlReply {
                    request_id: pending.request_id.clone(),
                    response: deny(reason),
                };
                (closed(pending, InteractionOutcome::Withdrawn), reply)
            })
            .collect()
    }

    fn close_all(&mut self) -> Vec<ClosedInteraction> {
        self.pending
            .drain(..)
            .map(|pending| closed(pending, InteractionOutcome::Expired))
            .collect()
    }
}

fn closed(pending: Pending, outcome: InteractionOutcome) -> ClosedInteraction {
    ClosedInteraction {
        id: pending.id,
        outcome,
    }
}

fn allow(input: Value) -> Value {
    json!({"behavior": "allow", "updatedInput": input})
}

fn deny(message: &str) -> Value {
    json!({"behavior": "deny", "message": message})
}

fn display(text: &str) -> String {
    bounded_text(text, TEXT_LIMIT)
}

fn is_nonblank(text: &str) -> bool {
    !text.trim().is_empty()
}
