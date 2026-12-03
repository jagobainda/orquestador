use std::collections::BTreeMap;

use orq_core::python::{python_repr, python_text, python_truth};
use orq_core::secrets::contains_secret;
use rusqlite::types::Value as SqlValue;
use rusqlite::{OptionalExtension, params, params_from_iter};
use serde::Serialize;
use serde_json::{Map, Value};

use super::python::{dumps, list, tuple};
use super::{
    ASSIGNMENT_STATES, History, HistoryError, RESULTS, Row, SOURCES, field, now, rejected,
    required, sql,
};

const DESCRIPTION_LIMIT: usize = 200;
const NOTES_LIMIT: usize = 500;
const REASON_LIMIT: usize = 600;
const EVIDENCE_LIMIT: usize = 300;
const MAX_EVIDENCES: usize = 20;
const DEFAULT_BAN_REASON: &str = "baneado permanentemente por el usuario";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelDecision {
    #[serde(rename = "proveedor")]
    pub provider: String,
    #[serde(rename = "modelo")]
    pub model: String,
    pub version: Option<String>,
    #[serde(rename = "estado")]
    pub state: String,
    #[serde(rename = "fecha")]
    pub date: String,
    #[serde(rename = "motivo")]
    pub reason: Option<String>,
}

impl History {
    pub fn record_execution(&mut self, data: &Row) -> Result<Value, HistoryError> {
        for key in ["id", "orquestador_proveedor", "orquestador_modelo"] {
            if !python_truth(field(data, key)) {
                return Err(rejected(format!("ejecucion.{key} es obligatorio")));
            }
        }
        let scratchpad = checked_text(field(data, "scratchpad"), "scratchpad", EVIDENCE_LIMIT)?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO ejecuciones (id, fecha, orquestador_proveedor, orquestador_modelo, \
             orquestador_version, scratchpad) VALUES (?,?,?,?,?,?)",
            params![
                sql(&data["id"])?,
                or_now(field(data, "fecha"))?,
                sql(&data["orquestador_proveedor"])?,
                sql(&data["orquestador_modelo"])?,
                sql(field(data, "orquestador_version"))?,
                scratchpad,
            ],
        )?;
        tx.commit()?;
        Ok(data["id"].clone())
    }

    pub fn finish_execution(&mut self, data: &Row) -> Result<(), HistoryError> {
        let id = required(data, "id")?;
        let state = data.get("estado").cloned().unwrap_or("cerrada".into());
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE ejecuciones SET estado=? WHERE id=?",
            params![sql(&state)?, sql(id)?],
        )?;
        Ok(tx.commit()?)
    }

    pub fn record_task(
        &mut self,
        data: &Row,
        taxonomy: &BTreeMap<String, Vec<Value>>,
        criticalities: &[&str],
    ) -> Result<(), HistoryError> {
        let categories = match field(data, "categorias") {
            Value::Array(categories) if !categories.is_empty() => categories,
            _ => return Err(rejected("tarea.categorias: lista no vacía")),
        };
        let subcategories =
            |category: &Value| category.as_str().and_then(|name| taxonomy.get(name));
        let unknown: Vec<Value> = categories
            .iter()
            .filter(|category| subcategories(category).is_none())
            .cloned()
            .collect();
        if !unknown.is_empty() {
            return Err(rejected(format!(
                "tarea.categorias: {} no están en la taxonomía ({})",
                python_repr(&Value::Array(unknown)),
                list(taxonomy.keys().map(String::as_str))
            )));
        }
        let subcategory = field(data, "subcategoria");
        if python_truth(subcategory)
            && !categories.iter().any(|category| {
                subcategories(category).is_some_and(|subs| subs.contains(subcategory))
            })
        {
            return Err(rejected(format!(
                "tarea.subcategoria: '{}' no pertenece a {}",
                python_text(subcategory),
                python_repr(&Value::Array(categories.clone()))
            )));
        }
        if !field(data, "criticidad")
            .as_str()
            .is_some_and(|criticality| criticalities.contains(&criticality))
        {
            return Err(rejected(format!(
                "tarea.criticidad: una de {}",
                tuple(criticalities)
            )));
        }
        let complexity = field(data, "complejidad")
            .as_i64()
            .filter(|complexity| (1..=5).contains(complexity))
            .ok_or_else(|| rejected("tarea.complejidad: entero 1-5"))?;
        let execution = sql(required(data, "ejecucion_id")?)?;
        let id = sql(required(data, "id")?)?;
        let role = sql(required(data, "rol")?)?;
        let description =
            checked_text(field(data, "descripcion"), "descripcion", DESCRIPTION_LIMIT)?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO tareas VALUES (?,?,?,?,?,?,?,?) ON CONFLICT (ejecucion_id, id) DO UPDATE SET \
             rol=excluded.rol, categorias=excluded.categorias, subcategoria=excluded.subcategoria, \
             complejidad=excluded.complejidad, criticidad=excluded.criticidad, descripcion=excluded.descripcion",
            params![
                execution,
                id,
                role,
                dumps(&Value::Array(categories.clone()), true),
                sql(subcategory)?,
                complexity,
                sql(&data["criticidad"])?,
                description,
            ],
        )?;
        Ok(tx.commit()?)
    }

    pub fn record_selection(
        &mut self,
        execution_id: &str,
        task_id: &Value,
        result: &Row,
    ) -> Result<i64, HistoryError> {
        let chosen = field(result, "elegido");
        let chosen_field = |key: &str| chosen.get(key).unwrap_or(&Value::Null);
        let candidates: Vec<Value> = field(result, "candidatos")
            .as_array()
            .into_iter()
            .flatten()
            .map(|candidate| {
                ["ref", "clase", "media", "lcb", "n_eff", "excluido"]
                    .into_iter()
                    .map(|key| {
                        let value = candidate.get(key).cloned().unwrap_or(Value::Null);
                        (key.to_owned(), value)
                    })
                    .collect::<Map<_, _>>()
                    .into()
            })
            .collect();
        let reason: String = field(result, "motivo")
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(REASON_LIMIT)
            .collect();
        let reason = checked_str(&reason, "motivo", REASON_LIMIT)?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO selecciones (ejecucion_id, tarea_id, fecha, proveedor, modelo, accion, exploracion, \
             confianza, motivo, candidatos) VALUES (?,?,?,?,?,?,?,?,?,?)",
            params![
                execution_id,
                sql(task_id)?,
                now(),
                sql(chosen_field("proveedor"))?,
                sql(chosen_field("modelo"))?,
                sql(field(result, "accion"))?,
                i64::from(python_truth(field(result, "exploracion"))),
                sql(field(result, "confianza"))?,
                reason,
                dumps(&Value::Array(candidates), false),
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(id)
    }

    pub fn record_assignment(&mut self, data: &Row) -> Result<i64, HistoryError> {
        for key in [
            "ejecucion_id",
            "tarea_id",
            "proveedor",
            "modelo",
            "adaptador",
        ] {
            if !python_truth(field(data, key)) {
                return Err(rejected(format!("asignacion.{key} es obligatorio")));
            }
        }
        let escalated_from = positive_integer(
            field(data, "escalado_desde"),
            "asignacion.escalado_desde",
            Some("escalado_desde es el ID de la asignación anterior"),
        )?;
        let selection_id = positive_integer(
            field(data, "seleccion_id"),
            "asignacion.seleccion_id",
            Some("es el ID numérico de la selección"),
        )?;
        let pid = positive_integer(field(data, "pid"), "asignacion.pid", None)?;
        let (provider, model) = (
            python_text(&data["proveedor"]),
            python_text(&data["modelo"]),
        );
        let version = field(data, "version_modelo");
        let version = if python_truth(version) {
            python_text(version).into_owned()
        } else {
            String::new()
        };
        if let Some(reason) = self.ban_reason(&provider, &model, &version)? {
            return Err(rejected(format!(
                "{provider}/{model} está baneado por el usuario: {reason}"
            )));
        }
        let execution = &data["ejecucion_id"];
        let task = &data["tarea_id"];
        let tx = self.conn.transaction()?;
        let exists = |sql_text: &str, key: SqlValue| {
            tx.query_row(sql_text, [key], |_| Ok(()))
                .optional()
                .map(|row| row.is_some())
        };
        if !exists("SELECT 1 FROM ejecuciones WHERE id=?", sql(execution)?)? {
            return Err(rejected(format!(
                "ejecución '{}' no registrada: registra antes la ejecución con 'registrar ejecucion'",
                python_text(execution)
            )));
        }
        let task_exists = tx
            .query_row(
                "SELECT 1 FROM tareas WHERE ejecucion_id=? AND id=?",
                params![sql(execution)?, sql(task)?],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !task_exists {
            return Err(rejected(format!(
                "tarea '{}' no registrada en '{}': registra antes la tarea con 'registrar tarea' o \
                 'seleccionar --registrar'",
                python_text(task),
                python_text(execution)
            )));
        }
        if let Some(id) = escalated_from
            && !exists("SELECT 1 FROM asignaciones WHERE id=?", id.into())?
        {
            return Err(rejected(format!(
                "asignacion.escalado_desde={id} no existe (escalado_desde es el ID de la asignación anterior)"
            )));
        }
        if let Some(id) = selection_id
            && !exists("SELECT 1 FROM selecciones WHERE id=?", id.into())?
        {
            return Err(rejected(format!("asignacion.seleccion_id={id} no existe")));
        }
        let attempt: i64 = tx.query_row(
            "SELECT COALESCE(MAX(intento),0)+1 FROM asignaciones WHERE ejecucion_id=? AND tarea_id=?",
            params![sql(execution)?, sql(task)?],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO asignaciones (ejecucion_id, tarea_id, intento, seleccion_id, proveedor, modelo, \
             version_modelo, familia, esfuerzo, adaptador, exploracion, escalado_desde, inicio, estado, pid) \
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?, 'lanzado', ?)",
            params![
                sql(execution)?,
                sql(task)?,
                attempt,
                selection_id,
                sql(&data["proveedor"])?,
                sql(&data["modelo"])?,
                sql(field(data, "version_modelo"))?,
                sql(field(data, "familia"))?,
                sql(field(data, "esfuerzo"))?,
                sql(&data["adaptador"])?,
                i64::from(python_truth(field(data, "exploracion"))),
                escalated_from,
                or_now(field(data, "inicio"))?,
                pid,
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(id)
    }

    pub fn update_assignment_pid(
        &mut self,
        assignment_id: i64,
        pid: i64,
    ) -> Result<(), HistoryError> {
        positive_integer(&pid.into(), "pid", None)?;
        let tx = self.conn.transaction()?;
        if tx.execute(
            "UPDATE asignaciones SET pid=? WHERE id=?",
            params![pid, assignment_id],
        )? == 0
        {
            return Err(missing_assignment(&assignment_id.into()));
        }
        Ok(tx.commit()?)
    }

    pub fn record_close(&mut self, data: &Row, causes: &[&str]) -> Result<(), HistoryError> {
        let id = required(data, "asignacion_id")?;
        self.close_assignment(id, data, causes)
    }

    pub fn close_assignment(
        &mut self,
        assignment_id: &Value,
        data: &Row,
        causes: &[&str],
    ) -> Result<(), HistoryError> {
        let closed_states = &ASSIGNMENT_STATES[1..];
        let state = field(data, "estado");
        if !state
            .as_str()
            .is_some_and(|state| closed_states.contains(&state))
        {
            return Err(rejected(format!(
                "cierre.estado: uno de {}",
                tuple(closed_states)
            )));
        }
        let cause = field(data, "causa_fallo");
        if !cause.is_null() && !cause.as_str().is_some_and(|cause| causes.contains(&cause)) {
            let mut sorted = causes.to_vec();
            sorted.sort_unstable();
            return Err(rejected(format!(
                "cierre.causa_fallo: una de {}",
                list(sorted)
            )));
        }
        let mut assignments = vec!["estado=?".to_owned(), "fin=COALESCE(?, fin, ?)".to_owned()];
        let finished = field(data, "fin");
        let mut values = vec![
            sql(state)?,
            if python_truth(finished) {
                sql(finished)?
            } else {
                SqlValue::Null
            },
            now().into(),
        ];
        for key in ["duracion_s", "causa_fallo", "codigo_salida"] {
            if let Some(value) = data.get(key) {
                assignments.push(format!("{key}=?"));
                values.push(sql(value)?);
            }
        }
        if let Some(metrics) = data.get("metricas") {
            assignments.push("metricas=?".to_owned());
            values.push(metrics_text(metrics)?.into());
        }
        if let Some(evidences) = data.get("evidencias") {
            assignments.push("evidencias=?".to_owned());
            values.push(evidence_text(evidences)?.into());
        }
        values.push(sql(assignment_id)?);
        let tx = self.conn.transaction()?;
        let statement = format!(
            "UPDATE asignaciones SET {} WHERE id=?",
            assignments.join(", ")
        );
        if tx.execute(&statement, params_from_iter(values))? == 0 {
            return Err(missing_assignment(assignment_id));
        }
        Ok(tx.commit()?)
    }

    pub fn record_evaluation(&mut self, data: &Row) -> Result<i64, HistoryError> {
        let source = field(data, "fuente");
        if source == "trabajador" {
            return Err(rejected(
                "la autoevaluación del trabajador no se registra como evaluación",
            ));
        }
        if !source
            .as_str()
            .is_some_and(|source| SOURCES.contains(&source))
        {
            return Err(rejected(format!(
                "evaluacion.fuente: una de {}",
                tuple(&SOURCES)
            )));
        }
        if !field(data, "resultado")
            .as_str()
            .is_some_and(|result| RESULTS.contains(&result))
        {
            return Err(rejected(format!(
                "evaluacion.resultado: uno de {}",
                tuple(&RESULTS)
            )));
        }
        let confidence = fraction(data, "confianza")?;
        if confidence.is_null() {
            return Err(rejected("evaluacion.confianza es obligatoria (0-1)"));
        }
        let tx = self.conn.transaction()?;
        let assignment_id = required(data, "asignacion_id")?;
        let assignment = tx
            .query_row(
                "SELECT estado, proveedor, modelo FROM asignaciones WHERE id=?",
                [sql(assignment_id)?],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((state, provider, model)) = assignment else {
            return Err(missing_assignment(assignment_id));
        };
        if state == "lanzado" {
            return Err(rejected(
                "evalúa tras cerrar la asignación, no cuando el trabajador dice haber terminado",
            ));
        }
        let evaluator = field(data, "evaluador");
        if python_truth(evaluator)
            && *evaluator == format!("{provider}/{model}")
            && source == "revision"
        {
            return Err(rejected(
                "una revisión del mismo modelo que implementó no cuenta como independiente",
            ));
        }
        let defaulted = |key: &str, default: i64| sql(data.get(key).unwrap_or(&default.into()));
        tx.execute(
            "INSERT INTO evaluaciones (asignacion_id, fecha, fuente, evaluador, confianza, resultado, calidad, \
             cumplimiento_requisitos, cumplimiento_instrucciones, pruebas_ok, pruebas_fallidas, iteraciones, \
             correcciones, intervenciones_humanas, notas, evidencias) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![
                sql(assignment_id)?,
                or_now(field(data, "fecha"))?,
                sql(source)?,
                sql(evaluator)?,
                sql(confidence)?,
                sql(&data["resultado"])?,
                sql(fraction(data, "calidad")?)?,
                sql(fraction(data, "cumplimiento_requisitos")?)?,
                sql(fraction(data, "cumplimiento_instrucciones")?)?,
                sql(field(data, "pruebas_ok"))?,
                sql(field(data, "pruebas_fallidas"))?,
                defaulted("iteraciones", 1)?,
                defaulted("correcciones", 0)?,
                defaulted("intervenciones_humanas", 0)?,
                checked_text(field(data, "notas"), "notas", NOTES_LIMIT)?,
                evidence_text(field(data, "evidencias"))?,
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(id)
    }

    pub fn authorize_model(
        &mut self,
        provider: &str,
        model: &str,
        version: &str,
        reason: Option<&str>,
        force: bool,
    ) -> Result<ModelDecision, HistoryError> {
        if let Some(ban) = self.ban_reason(provider, model, version)?
            && !force
        {
            return Err(rejected(format!(
                "{provider}/{model} está baneado por el usuario ({ban}); usa 'modelo desbanear' si quieres levantarlo"
            )));
        }
        let reason = reason
            .map(|reason| checked_str(reason, "motivo", REASON_LIMIT))
            .transpose()?;
        let date = now();
        let tx = self.conn.transaction()?;
        if force {
            tx.execute(
                "DELETE FROM autorizaciones_modelos WHERE proveedor=? AND modelo=? AND estado='baneado' \
                 AND version_modelo IN ('', ?)",
                params![provider, model, version],
            )?;
        }
        upsert_decision(&tx, provider, model, version, "autorizado", &date, reason)?;
        tx.commit()?;
        Ok(ModelDecision {
            provider: provider.to_owned(),
            model: model.to_owned(),
            version: Some(version.to_owned()).filter(|version| !version.is_empty()),
            state: "autorizado".to_owned(),
            date,
            reason: reason.map(str::to_owned),
        })
    }

    pub fn ban_model(
        &mut self,
        provider: &str,
        model: &str,
        version: &str,
        reason: Option<&str>,
    ) -> Result<ModelDecision, HistoryError> {
        let reason = reason
            .filter(|reason| !reason.is_empty())
            .unwrap_or(DEFAULT_BAN_REASON);
        let reason = checked_str(reason, "motivo", REASON_LIMIT)?;
        let date = now();
        let tx = self.conn.transaction()?;
        if version.is_empty() {
            tx.execute(
                "DELETE FROM autorizaciones_modelos WHERE proveedor=? AND modelo=?",
                params![provider, model],
            )?;
        }
        upsert_decision(
            &tx,
            provider,
            model,
            version,
            "baneado",
            &date,
            Some(reason),
        )?;
        tx.commit()?;
        Ok(ModelDecision {
            provider: provider.to_owned(),
            model: model.to_owned(),
            version: Some(if version.is_empty() { "*" } else { version }.to_owned()),
            state: "baneado".to_owned(),
            date,
            reason: Some(reason.to_owned()),
        })
    }

    pub fn unban_model(&mut self, provider: &str, model: &str) -> Result<usize, HistoryError> {
        let tx = self.conn.transaction()?;
        let removed = tx.execute(
            "DELETE FROM autorizaciones_modelos WHERE proveedor=? AND modelo=? AND estado='baneado'",
            params![provider, model],
        )?;
        tx.commit()?;
        Ok(removed)
    }
}

fn upsert_decision(
    tx: &rusqlite::Transaction<'_>,
    provider: &str,
    model: &str,
    version: &str,
    state: &str,
    date: &str,
    reason: Option<&str>,
) -> rusqlite::Result<usize> {
    tx.execute(
        "INSERT INTO autorizaciones_modelos (proveedor, modelo, version_modelo, estado, fecha, motivo) \
         VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT (proveedor, modelo, version_modelo) DO UPDATE SET \
         estado=?4, fecha=excluded.fecha, motivo=excluded.motivo",
        params![provider, model, version, state, date, reason],
    )
}

fn or_now(value: &Value) -> rusqlite::Result<SqlValue> {
    if python_truth(value) {
        sql(value)
    } else {
        Ok(now().into())
    }
}

fn checked_text(value: &Value, field: &str, limit: usize) -> Result<Option<String>, HistoryError> {
    match value {
        Value::Null => Ok(None),
        Value::String(text) => checked_str(text, field, limit).map(|text| Some(text.to_owned())),
        _ => Err(rejected(format!("{field}: debe ser texto"))),
    }
}

fn checked_str<'a>(text: &'a str, field: &str, limit: usize) -> Result<&'a str, HistoryError> {
    if text.chars().count() > limit {
        return Err(rejected(format!(
            "{field}: máximo {limit} caracteres; guarda el detalle en el scratchpad"
        )));
    }
    if contains_secret(text) {
        return Err(rejected(format!(
            "{field}: parece contener un secreto; no se registra"
        )));
    }
    Ok(text)
}

fn evidence_text(value: &Value) -> Result<Option<String>, HistoryError> {
    if !python_truth(value) {
        return Ok(None);
    }
    let items = value
        .as_array()
        .filter(|items| items.len() <= MAX_EVIDENCES)
        .ok_or_else(|| rejected("evidencias: lista de hasta 20 referencias"))?;
    let checked = items
        .iter()
        .map(|item| checked_text(item, "evidencias[]", EVIDENCE_LIMIT).map(Value::from))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(dumps(&Value::Array(checked), false)))
}

fn metrics_text(metrics: &Value) -> Result<Option<String>, HistoryError> {
    if metrics.is_null() {
        return Ok(None);
    }
    let object = metrics
        .as_object()
        .ok_or_else(|| rejected("cierre.metricas: objeto"))?;
    let quotas = object
        .get("cuota")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    for quota in quotas {
        if !quota
            .as_object()
            .is_some_and(|quota| quota.contains_key("observado"))
        {
            return Err(rejected(
                "cierre.metricas.cuota[]: indica 'observado': true|false",
            ));
        }
    }
    Ok(Some(dumps(metrics, false)).filter(|_| !object.is_empty()))
}

fn fraction<'a>(data: &'a Row, key: &str) -> Result<&'a Value, HistoryError> {
    let value = field(data, key);
    match value {
        Value::Null => Ok(value),
        Value::Number(number)
            if number
                .as_f64()
                .is_some_and(|number| (0.0..=1.0).contains(&number)) =>
        {
            Ok(value)
        }
        _ => Err(rejected(format!("{key}: número entre 0 y 1"))),
    }
}

fn positive_integer(
    value: &Value,
    field: &str,
    detail: Option<&str>,
) -> Result<Option<i64>, HistoryError> {
    if value.is_null() {
        return Ok(None);
    }
    match value.as_i64().filter(|integer| *integer > 0) {
        Some(integer) => Ok(Some(integer)),
        None => {
            let extra = detail
                .map(|detail| format!(" ({detail})"))
                .unwrap_or_default();
            Err(rejected(format!(
                "{field}: debe ser un entero positivo{extra}"
            )))
        }
    }
}

fn missing_assignment(id: &Value) -> HistoryError {
    rejected(format!("asignación {} inexistente", python_text(id)))
}
