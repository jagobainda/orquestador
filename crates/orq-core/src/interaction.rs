use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const FREE_TEXT_LIMIT: usize = 4000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Interaction {
    Question(Question),
    Permission(Permission),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub id: Uuid,
    pub source_agent_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub questions: Vec<QuestionItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionItem {
    pub id: String,
    pub title: String,
    pub prompt: String,
    pub multi_select: bool,
    pub options: Vec<QuestionOption>,
    pub allow_free_text: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionOption {
    pub id: String,
    pub label: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Permission {
    pub id: Uuid,
    pub source_agent_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub tool: String,
    pub input_summary: String,
    pub remember_rules: Vec<RememberRule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RememberRule {
    pub tool_name: String,
    pub rule_content: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractionKind {
    Question,
    Permission,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InteractionRef {
    pub id: Uuid,
    pub kind: InteractionKind,
}

impl Interaction {
    pub fn reference(&self) -> InteractionRef {
        match self {
            Self::Question(question) => InteractionRef {
                id: question.id,
                kind: InteractionKind::Question,
            },
            Self::Permission(permission) => InteractionRef {
                id: permission.id,
                kind: InteractionKind::Permission,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Answer {
    Question(QuestionReply),
    Permission(PermissionAnswer),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum QuestionReply {
    Answers(QuestionAnswers),
    Dismissal(QuestionDismissal),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuestionAnswers {
    pub answers: Vec<QuestionAnswer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuestionDismissal {
    pub dismiss: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum QuestionAnswer {
    Options(OptionsAnswer),
    Text(TextAnswer),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OptionsAnswer {
    pub question_id: String,
    pub option_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextAnswer {
    pub question_id: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PermissionAnswer {
    pub decision: PermissionDecision,
    pub remember: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionDecision {
    Allow,
    Deny,
}

#[cfg(test)]
mod tests {
    use super::{Answer, Interaction, QuestionAnswer, QuestionReply};

    fn assert_round_trip<T>(json: &str)
    where
        T: serde::Serialize + serde::de::DeserializeOwned,
    {
        let value: T = serde_json::from_str(json).unwrap();
        assert_eq!(serde_json::to_string(&value).unwrap(), json);
    }

    #[test]
    fn parses_contract_answers() {
        let answer: Answer = serde_json::from_str(
            r#"{"kind":"question","answers":[{"questionId":"q1","optionIds":["option-blue"]},{"questionId":"q2","text":"Una carpeta temporal"}]}"#,
        )
        .unwrap();
        let Answer::Question(QuestionReply::Answers(reply)) = answer else {
            panic!("question answers expected");
        };
        assert!(matches!(reply.answers[0], QuestionAnswer::Options(_)));
        assert!(matches!(reply.answers[1], QuestionAnswer::Text(_)));
        assert_round_trip::<Answer>(r#"{"kind":"question","dismiss":true}"#);
        assert_round_trip::<Answer>(r#"{"kind":"permission","decision":"allow","remember":true}"#);
    }

    #[test]
    fn rejects_unknown_answer_keys() {
        assert!(
            serde_json::from_str::<Answer>(
                r#"{"kind":"permission","decision":"allow","remember":true,"extra":1}"#
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<Answer>(r#"{"kind":"question","dismiss":true,"x":1}"#).is_err()
        );
    }

    #[test]
    fn round_trips_interactions() {
        assert_round_trip::<Interaction>(
            r#"{"kind":"question","id":"22222222-2222-4222-8222-222222222222","sourceAgentId":null,"createdAt":"2026-12-02T18:00:00Z","questions":[{"id":"q1","title":"Color","prompt":"¿Qué color?","multiSelect":false,"options":[{"id":"option-blue","label":"Azul","description":"Frío"},{"id":"option-red","label":"Rojo","description":"Cálido"}],"allowFreeText":true}]}"#,
        );
        assert_round_trip::<Interaction>(
            r#"{"kind":"permission","id":"22222222-2222-4222-8222-222222222222","sourceAgentId":"task:1","createdAt":"2026-12-02T18:00:00Z","tool":"Bash","inputSummary":"npm test","rememberRules":[{"toolName":"Bash","ruleContent":"npm test"},{"toolName":"Read","ruleContent":null}]}"#,
        );
    }
}
