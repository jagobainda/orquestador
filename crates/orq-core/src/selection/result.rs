use serde_json::Value;

use crate::python::python_text;

use super::{
    AuthorizationOption, CandidateOutput, Confidence, ModelState, PendingAuthorization,
    SelectedModel, SelectionInput, SelectionResult, Task, candidates::Candidate, float_text,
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
    let task_id = task.id.as_ref().map_or("None".into(), python_text);
    let mut result = SelectionResult {
        task: task.id.clone(),
        action: action.into(),
        chosen: None,
        exploration: false,
        confidence: None,
        requires_user_authorization: false,
        pending_authorization: None,
        requires_launch_confirmation: false,
        explanation: format!("Tarea: {task_id}.\nSin selección: {reason}."),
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
        "Tarea: {task_id} ({categories}, complejidad {}, criticidad {}).\nSeleccionado: {} con esfuerzo {}.\nMotivo: {}.\nConfianza: {confidence_text}.",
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
    if let Some(family) = candidate.model.family.as_str().filter(|_| {
        input
            .policy
            .requires_launch_confirmation(&candidate.model.family)
    }) {
        result.requires_launch_confirmation = true;
        result.explanation.push_str(&format!(
            "\nConfirmación: {} pertenece a la familia {family}, que requiere confirmación del usuario en cada lanzamiento.",
            candidate.reference
        ));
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
