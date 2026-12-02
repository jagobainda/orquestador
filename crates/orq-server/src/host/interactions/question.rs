use std::collections::HashSet;
use std::ops::RangeInclusive;

use chrono::Utc;
use orq_core::interaction::{
    FREE_TEXT_LIMIT, Interaction, OptionsAnswer, Question, QuestionAnswer, QuestionAnswers,
    QuestionDismissal, QuestionItem, QuestionOption, QuestionReply, TextAnswer,
};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::{allow, deny, display, is_nonblank};

pub(super) const MALFORMED: &str = "La pregunta no tiene un formato válido.";
const DISMISSED: &str = "El usuario descartó la pregunta.";
const INVALID_DISMISSAL: &str = "El descarte debe indicar dismiss: true.";
const ONE_ANSWER_EACH: &str = "Responde exactamente una vez a cada pregunta.";
const UNKNOWN_OPTION: &str = "La opción elegida no existe.";
const INVALID_SELECTION: &str =
    "Elige una opción, o varias distintas si la pregunta admite selección múltiple.";
const INVALID_TEXT: &str = "El texto libre no puede estar vacío ni superar 4000 caracteres.";
const QUESTION_COUNT: RangeInclusive<usize> = 1..=4;
const OPTION_COUNT: RangeInclusive<usize> = 2..=4;

pub(super) struct Pending {
    input: Value,
    asked: Vec<Asked>,
}

struct Asked {
    text: String,
    multi_select: bool,
    labels: Vec<String>,
}

pub(super) fn open(
    id: Uuid,
    source_agent_id: Option<String>,
    input: &Value,
) -> Option<(Interaction, Pending)> {
    let (questions, asked): (Vec<_>, Vec<_>) = input["questions"]
        .as_array()
        .filter(|questions| QUESTION_COUNT.contains(&questions.len()))?
        .iter()
        .enumerate()
        .map(|(index, question)| parse(index, question))
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .unzip();
    let texts: HashSet<&str> = asked.iter().map(|asked| asked.text.as_str()).collect();
    if texts.len() != asked.len() {
        return None;
    }
    let interaction = Interaction::Question(Question {
        id,
        source_agent_id,
        created_at: Utc::now(),
        questions,
    });
    Some((
        interaction,
        Pending {
            input: input.clone(),
            asked,
        },
    ))
}

fn parse(index: usize, question: &Value) -> Option<(QuestionItem, Asked)> {
    let text = question["question"]
        .as_str()
        .filter(|text| is_nonblank(text))?;
    let options = question["options"]
        .as_array()
        .filter(|options| OPTION_COUNT.contains(&options.len()))?;
    let labels = options
        .iter()
        .map(|option| {
            option["label"]
                .as_str()
                .filter(|label| is_nonblank(label))
                .map(str::to_owned)
        })
        .collect::<Option<Vec<_>>>()?;
    let multi_select = question["multiSelect"].as_bool().unwrap_or(false);
    let item = QuestionItem {
        id: question_id(index),
        title: display(question["header"].as_str().unwrap_or_default()),
        prompt: display(text),
        multi_select,
        options: options
            .iter()
            .zip(&labels)
            .enumerate()
            .map(|(index, (option, label))| QuestionOption {
                id: option_id(index),
                label: display(label),
                description: display(option["description"].as_str().unwrap_or_default()),
            })
            .collect(),
        allow_free_text: true,
    };
    let asked = Asked {
        text: text.into(),
        multi_select,
        labels,
    };
    Some((item, asked))
}

fn question_id(index: usize) -> String {
    format!("q{}", index + 1)
}

fn option_id(index: usize) -> String {
    format!("o{}", index + 1)
}

impl Pending {
    pub(super) fn reply(&self, reply: QuestionReply) -> Result<Value, &'static str> {
        let answers = match reply {
            QuestionReply::Dismissal(QuestionDismissal { dismiss: true }) => {
                return Ok(deny(DISMISSED));
            }
            QuestionReply::Dismissal(_) => return Err(INVALID_DISMISSAL),
            QuestionReply::Answers(QuestionAnswers { answers }) => answers,
        };
        if answers.len() != self.asked.len() {
            return Err(ONE_ANSWER_EACH);
        }
        let mut values = Map::new();
        for answer in answers {
            let (asked, value) = self.value(answer)?;
            if values.insert(asked.text.clone(), value).is_some() {
                return Err(ONE_ANSWER_EACH);
            }
        }
        let mut input = self.input.clone();
        input["answers"] = Value::Object(values);
        Ok(allow(input))
    }

    fn value(&self, answer: QuestionAnswer) -> Result<(&Asked, Value), &'static str> {
        match answer {
            QuestionAnswer::Text(TextAnswer { question_id, text }) => {
                let asked = self.asked(&question_id)?;
                if !is_nonblank(&text) || text.chars().count() > FREE_TEXT_LIMIT {
                    return Err(INVALID_TEXT);
                }
                Ok((asked, Value::String(text)))
            }
            QuestionAnswer::Options(OptionsAnswer {
                question_id,
                option_ids,
            }) => {
                let asked = self.asked(&question_id)?;
                let mut chosen = option_ids
                    .iter()
                    .map(|id| (0..asked.labels.len()).find(|index| option_id(*index) == *id))
                    .collect::<Option<Vec<_>>>()
                    .ok_or(UNKNOWN_OPTION)?;
                chosen.sort_unstable();
                chosen.dedup();
                if chosen.is_empty()
                    || chosen.len() != option_ids.len()
                    || (!asked.multi_select && chosen.len() != 1)
                {
                    return Err(INVALID_SELECTION);
                }
                Ok((asked, asked.selection(&chosen)))
            }
        }
    }

    fn asked(&self, id: &str) -> Result<&Asked, &'static str> {
        (0..self.asked.len())
            .find(|index| question_id(*index) == id)
            .map(|index| &self.asked[index])
            .ok_or(ONE_ANSWER_EACH)
    }
}

impl Asked {
    fn selection(&self, chosen: &[usize]) -> Value {
        let labels: Vec<&str> = chosen
            .iter()
            .map(|index| self.labels[*index].as_str())
            .collect();
        if self.multi_select && labels.iter().any(|label| label.contains(',')) {
            json!(labels)
        } else {
            labels.join(", ").into()
        }
    }
}
