use std::fmt::{self, Write};

use serde_json::{Number, Value};

use crate::text::value_text;

use super::{
    AuthorizationOption, CandidateOutput, Confidence, Evidence, ExecutionMode, GateDecision,
    ModelState, NightCandidate, PendingAuthorization, SelectedModel, SelectionError,
    SelectionInput, SelectionResult, Task, Thresholds,
    candidates::{Candidate, EvidenceClass},
    evidence::numeric,
    launch_gate, profile, same_optional_text,
};

const AUTHORIZATION_OPTIONS: [AuthorizationOption; 3] = [
    AuthorizationOption {
        id: "autorizar",
        label: "Autorizar y empezar a probarlo (solo esta primera vez)",
    },
    AuthorizationOption {
        id: "banear",
        label: "Banear este modelo permanentemente (no volver a usarlo para nada)",
    },
    AuthorizationOption {
        id: "rechazar_esta_vez",
        label: "No usarlo en esta tarea (elegir otra alternativa sin banear)",
    },
];

pub(super) fn build_result(
    input: &SelectionInput<'_>,
    action: &str,
    choice: Option<(&Candidate<'_>, bool)>,
    candidates: &[Candidate<'_>],
    minimum: f64,
    reason: String,
    state: &ModelState,
) -> SelectionResult {
    let task = input.task;
    let task_label = task.id.as_ref().map_or_else(
        || "Tarea sin id".to_owned(),
        |id| format!("Tarea: {}", value_text(id)),
    );
    let mut result = SelectionResult {
        task: task.id.clone(),
        mode: if input.options.night_execution.is_some() {
            ExecutionMode::Night
        } else {
            ExecutionMode::Normal
        },
        action: action.into(),
        chosen: None,
        exploration: false,
        confidence: None,
        requires_user_authorization: false,
        pending_authorization: None,
        requires_launch_confirmation: false,
        authorization_id: None,
        explanation: format!("{task_label}.\nSin selección: {reason}."),
        reason,
        limitations: Vec::new(),
        candidates: candidates
            .iter()
            .map(|candidate| CandidateOutput::Detailed(candidate.summary()))
            .collect(),
        warnings: Vec::new(),
        selection_id: None,
    };
    let Some((candidate, exploration)) = choice else {
        return result;
    };
    let chosen = SelectedModel {
        provider: candidate.provider.id.clone(),
        model: candidate.model.id.clone(),
        alias: candidate.model.alias.clone().unwrap_or(Value::Null),
        version: candidate.model.version.clone(),
        effort: candidate.effort.map(str::to_owned),
        adapter: candidate
            .integration
            .expect("eligible candidate has integration")
            .adaptador
            .clone(),
        tier: candidate.model.tier.clone(),
        unsandboxed: candidate.unsandboxed,
    };
    let confidence = candidate.confidence(minimum);
    let task_count = candidate.profile.task_count;
    let confidence_text = if confidence == Confidence::Low {
        format!(
            "baja: sin evidencia suficiente ({task_count} tareas evaluadas; peso efectivo {})",
            float_text(candidate.profile.effective_samples)
        )
    } else {
        format!(
            "{}, basada en {task_count} tareas evaluadas (peso efectivo {})",
            confidence.as_str(),
            float_text(candidate.profile.effective_samples)
        )
    };
    let categories = task.categories.join("/");
    let effort = candidate.effort.filter(|effort| !effort.is_empty());
    result.explanation = format!(
        "{task_label} ({categories}, complejidad {}, criticidad {}).\nSeleccionado: {} con esfuerzo {}.\nMotivo: {}.\nConfianza: {confidence_text}.",
        task.complexity,
        task.criticality,
        candidate.reference,
        effort.unwrap_or("no configurable"),
        result.reason
    );
    if !state.is_authorized(&chosen.provider, &chosen.model, &chosen.version) {
        result.requires_user_authorization = true;
        result.pending_authorization = Some(pending_authorization(
            task,
            &chosen,
            &candidate.reference,
            &categories,
        ));
        result.explanation.push_str(
            "\nAutorización requerida: modelo no registrado aún en la BD interna; preguntar al usuario con AskUserQuestion/ask_question (o equivalente) antes de lanzar, ofreciendo autorizar, banear permanentemente o descartar solo esta vez.",
        );
    }
    let gate = launch_gate(input);
    let launched = NightCandidate::configured(&candidate.provider.id, candidate.model);
    let decision = gate.decide(&launched);
    result.authorization_id = decision.authorization_id();
    if let GateDecision::Confirm { family, .. } = decision {
        result.requires_launch_confirmation = true;
        let _ = write!(
            result.explanation,
            "\nConfirmación: {} pertenece a la familia {family}, que requiere confirmación del usuario en cada lanzamiento.",
            candidate.reference
        );
    }
    result.exploration = exploration;
    result.confidence = Some(confidence);
    result.limitations = candidate.limitations.clone();
    result.chosen = Some(chosen);
    result
}

fn pending_authorization(
    task: &Task,
    chosen: &SelectedModel,
    reference: &str,
    categories: &str,
) -> PendingAuthorization {
    let mut purpose = format!("{} ({categories})", task.role);
    if let Some(description) = task
        .description
        .as_deref()
        .filter(|description| !description.is_empty())
    {
        purpose.push_str(": ");
        purpose.push_str(description);
    }
    let effort = chosen
        .effort
        .as_deref()
        .filter(|effort| !effort.is_empty())
        .unwrap_or("predeterminado");
    PendingAuthorization {
        provider: chosen.provider.clone(),
        model: chosen.model.clone(),
        version: chosen.version.clone(),
        effort: chosen.effort.clone(),
        task_id: task.id.clone(),
        suggested_question: format!(
            "Voy a utilizar {reference} (esfuerzo {effort}) para {purpose}. Este modelo aún no está registrado en la base de datos interna de la skill. ¿Me autorizas a empezar a probarlo? (Solo se pregunta esta primera vez.)"
        ),
        purpose,
        options: AUTHORIZATION_OPTIONS,
    }
}

pub(super) fn selection_reason(
    chosen: &Candidate<'_>,
    equivalents: &[&Candidate<'_>],
    exploring: bool,
    thresholds: &Thresholds<'_>,
    input: &SelectionInput<'_>,
    evidence: &Evidence<'_>,
    action: &str,
) -> Result<String, SelectionError> {
    let task = input.task;
    let categories = task.categories.join("/");
    let task_count = chosen.profile.task_count;
    let alternatives = equivalents
        .iter()
        .copied()
        .filter(|candidate| candidate.order != chosen.order)
        .map(|candidate| candidate.reference.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let mut reason = if exploring {
        format!(
            "exploración controlada: tarea de bajo riesgo, verificable y reversible; {} solo tiene {task_count} tareas evaluadas en {categories}",
            chosen.reference
        )
    } else if chosen.class == Some(EvidenceClass::Demonstrated) {
        let mut reason = format!(
            "calidad demostrada en {categories} (media {}, cota inferior {})",
            float_text(chosen.profile.mean),
            float_text(chosen.profile.lower_bound)
        );
        if !alternatives.is_empty() {
            let _ = write!(
                reason,
                "; equivalente a {alternatives}: desempate por independencia, fiabilidad, cuota y coste"
            );
        }
        reason
    } else {
        let weight = float_text(chosen.profile.effective_samples);
        let evidence_reason = if chosen.profile.effective_samples < thresholds.minimum.value() {
            format!(
                "sin evidencia suficiente (peso efectivo {weight} < mínimo {} para criticidad {}; {task_count} tareas)",
                thresholds.minimum, task.criticality,
            )
        } else {
            format!(
                "evidencia no concluyente (cota inferior {} < calidad mínima {}; peso efectivo {weight})",
                float_text(chosen.profile.lower_bound),
                thresholds.quality_floor,
            )
        };
        let mut reason = format!(
            "{evidence_reason}: política conservadora por gama configurada ({})",
            chosen.model.tier.as_deref().unwrap_or("sin gama"),
        );
        if !alternatives.is_empty() {
            let _ = write!(
                reason,
                "; misma gama que {alternatives}: desempate por independencia, cuota y coste"
            );
        }
        let other_versions = evidence.samples.iter().filter(|sample| {
            let row = sample.assignment;
            row.provider == chosen.provider.id
                && same_optional_text(row.family.as_deref(), &chosen.model.family)
                && (row.model != chosen.model.id
                    || !same_optional_text(row.version.as_deref(), &chosen.model.version))
        });
        let provisional = profile(
            other_versions,
            &task.categories,
            task.complexity.as_f64(),
            &input.policy.selection,
            input.now,
        )?;
        if provisional.task_count != 0 {
            let _ = write!(
                reason,
                "; referencia provisional de otras versiones: media {} con {} tareas, no es evidencia de esta",
                float_text(provisional.mean),
                provisional.task_count
            );
        }
        reason
    };
    if let Some(failure) = input.options.failure.filter(|_| action == "escalar") {
        reason = format!(
            "escalado tras fallo de {} ({}): {reason}",
            failure.reference, failure.cause
        );
    }
    if let Some((budget, brief_reason)) = &chosen.brief_budget {
        let _ = write!(
            reason,
            "; presupuesto {budget} de perfil breve (máx. 1 en vuelo; {brief_reason})"
        );
    }
    Ok(reason)
}

pub(super) struct PolicyNumber<'a> {
    source: &'a Number,
    value: f64,
}

impl<'a> PolicyNumber<'a> {
    pub(super) fn new(source: &'a Value, key: &'static str) -> Result<Self, SelectionError> {
        let source = source
            .as_number()
            .ok_or(SelectionError::InvalidValue(key))?;
        Ok(Self {
            source,
            value: numeric(source),
        })
    }

    pub(super) fn value(&self) -> f64 {
        self.value
    }
}

impl fmt::Display for PolicyNumber<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&number_text(self.source))
    }
}

pub(super) fn number_text(number: &Number) -> String {
    if number.is_f64() {
        float_text(numeric(number))
    } else {
        number.to_string()
    }
}

pub(super) fn float_text(value: f64) -> String {
    format!("{value:?}")
}
