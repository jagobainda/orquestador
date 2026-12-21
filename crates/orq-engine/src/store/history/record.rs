use std::collections::BTreeMap;

use chrono::Utc;
use orq_core::config::{CRITICALITIES, Config, same_model, validate_task_taxonomy};
use orq_core::rounding::round_to;
use orq_core::secrets::contains_secret;
use orq_core::selection::{
    Authorization, ExecutionMode, ModelState, RegisteredAuthorization, night_mode_rejection,
};
use orq_core::text::{boolean_flag, invalid_type, non_empty_str, quoted_list, value_text};
use orq_core::time::parse_utc_timestamp;
use rusqlite::types::Value as SqlValue;
use rusqlite::{OptionalExtension, params, params_from_iter};
use serde::Serialize;
use serde_json::{Map, Value};

use super::query::{
    stored_authorizations, stored_ban_reason, stored_mode, stored_model_states,
    stored_registered_authorizations,
};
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
const TOKEN_KEYS: [&str; 5] = ["entrada", "salida", "pensamiento", "cache_leida", "total"];

pub struct AssignmentChecks {
    pub mode: Option<ExecutionMode>,
    pub authorizations: Vec<RegisteredAuthorization>,
    pub model_states: ModelState,
}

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
        self.record_authorized_execution(data, None)
    }

    pub fn record_authorized_execution(
        &mut self,
        data: &Row,
        authorizations: Option<&[Authorization]>,
    ) -> Result<Value, HistoryError> {
        for key in ["id", "orquestador_proveedor", "orquestador_modelo"] {
            if non_empty_str(field(data, key)).is_none() {
                return Err(rejected(format!("ejecucion.{key} es obligatorio")));
            }
        }
        let scratchpad = checked_text(field(data, "scratchpad"), "scratchpad", EVIDENCE_LIMIT)?;
        let mode = match field(data, "modo") {
            Value::Null => None,
            mode => Some(
                mode.as_str()
                    .and_then(ExecutionMode::parse)
                    .ok_or_else(|| {
                        rejected(format!(
                            "ejecucion.modo: uno de {}",
                            quoted_list(ExecutionMode::NAMES)
                        ))
                    })?,
            ),
        };
        let tx = self.conn.transaction()?;
        let stored = stored_mode(&tx, &data["id"])?;
        if let Some(stored) = stored
            && mode.is_some_and(|mode| mode != stored)
        {
            return Err(rejected(format!(
                "la ejecución {} ya existe con modo {}",
                value_text(&data["id"]),
                stored.as_str()
            )));
        }
        if stored.is_some()
            && let Some(authorizations) = authorizations
            && authorizations != stored_authorizations(&tx, &data["id"])?
        {
            return Err(rejected(format!(
                "la ejecución {} ya existe con otras autorizaciones",
                value_text(&data["id"])
            )));
        }
        tx.execute(
            "INSERT OR IGNORE INTO ejecuciones (id, fecha, orquestador_proveedor, orquestador_modelo, \
             orquestador_version, scratchpad, modo) VALUES (?,?,?,?,?,?,?)",
            params![
                sql(&data["id"])?,
                or_now(field(data, "fecha"))?,
                sql(&data["orquestador_proveedor"])?,
                sql(&data["orquestador_modelo"])?,
                sql(field(data, "orquestador_version"))?,
                scratchpad,
                mode.unwrap_or_default().as_str(),
            ],
        )?;
        if stored.is_none() {
            for authorization in authorizations.unwrap_or_default() {
                insert_authorization(&tx, &data["id"], authorization)?;
            }
        }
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
        let tx = self.conn.transaction()?;
        insert_task(&tx, data, taxonomy, criticalities)?;
        Ok(tx.commit()?)
    }

    pub fn record_selection(
        &mut self,
        execution_id: &str,
        task_id: &Value,
        result: &Row,
    ) -> Result<i64, HistoryError> {
        let tx = self.conn.transaction()?;
        let id = insert_selection(&tx, execution_id, task_id, result, Some(REASON_LIMIT))?;
        tx.commit()?;
        Ok(id)
    }

    pub fn record_task_selection(
        &mut self,
        task: &Row,
        taxonomy: &BTreeMap<String, Vec<Value>>,
        execution_id: &str,
        result: &Row,
        limit_reason: bool,
    ) -> Result<i64, HistoryError> {
        let tx = self.conn.transaction()?;
        insert_task(&tx, task, taxonomy, CRITICALITIES)?;
        let limit = limit_reason.then_some(REASON_LIMIT);
        let id = insert_selection(&tx, execution_id, field(task, "id"), result, limit)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn record_assignment(&mut self, data: &Row) -> Result<i64, HistoryError> {
        self.record_authorized_assignment(data, |_| Ok(None))
    }

    pub fn record_authorized_assignment(
        &mut self,
        data: &Row,
        authorize: impl FnOnce(&AssignmentChecks) -> Result<Option<i64>, String>,
    ) -> Result<i64, HistoryError> {
        for key in [
            "ejecucion_id",
            "tarea_id",
            "proveedor",
            "modelo",
            "adaptador",
        ] {
            if non_empty_str(field(data, key)).is_none() {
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
        let version = match field(data, "version_modelo") {
            Value::Null => None,
            Value::String(version) => Some(version.as_str()),
            other => {
                return Err(rejected(invalid_type(
                    "asignacion.version_modelo",
                    other,
                    "una cadena",
                )));
            }
        };
        let exploration =
            boolean_flag(field(data, "exploracion"), "asignacion.exploracion").map_err(rejected)?;
        let (provider, model) = (value_text(&data["proveedor"]), value_text(&data["modelo"]));
        let execution = &data["ejecucion_id"];
        let task = &data["tarea_id"];
        let tx = self.conn.transaction()?;
        let checks = AssignmentChecks {
            mode: stored_mode(&tx, execution)?,
            authorizations: stored_registered_authorizations(&tx, execution)?,
            model_states: stored_model_states(&tx, None)?.into(),
        };
        let authorization = authorize(&checks).map_err(HistoryError::Rejected)?;
        if let Some(reason) =
            stored_ban_reason(&tx, &provider, &model, version.unwrap_or_default())?
        {
            return Err(rejected(format!(
                "{provider}/{model} está baneado por el usuario: {reason}"
            )));
        }
        let exists = |sql_text: &str, key: SqlValue| {
            tx.query_row(sql_text, [key], |_| Ok(()))
                .optional()
                .map(|row| row.is_some())
        };
        if !exists("SELECT 1 FROM ejecuciones WHERE id=?", sql(execution)?)? {
            return Err(rejected(format!(
                "ejecución '{}' no registrada: registra antes la ejecución con 'registrar ejecucion'",
                value_text(execution)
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
                value_text(task),
                value_text(execution)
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
             version_modelo, familia, esfuerzo, adaptador, exploracion, escalado_desde, inicio, estado, pid, \
             autorizacion_id) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?, 'lanzado', ?, ?)",
            params![
                sql(execution)?,
                sql(task)?,
                attempt,
                selection_id,
                sql(&data["proveedor"])?,
                sql(&data["modelo"])?,
                version,
                sql(field(data, "familia"))?,
                sql(field(data, "esfuerzo"))?,
                sql(&data["adaptador"])?,
                i64::from(exploration),
                escalated_from,
                or_now(field(data, "inicio"))?,
                pid,
                authorization,
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(id)
    }

    pub fn reserve_night_launch(
        &mut self,
        assignment_id: i64,
        pid: i64,
    ) -> Result<(), HistoryError> {
        let tx = self.conn.transaction()?;
        let assignment: Option<(String, String, Option<i64>)> = tx
            .query_row(
                "SELECT ejecucion_id, estado, pid FROM asignaciones WHERE id=?",
                [assignment_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((execution, state, launched)) = assignment else {
            return Ok(());
        };
        if stored_mode(&tx, &execution.as_str().into())? != Some(ExecutionMode::Night) {
            return Ok(());
        }
        if state != "lanzado" || launched.is_some() {
            return Err(rejected(night_mode_rejection(
                &execution,
                &format!("la asignación {assignment_id} ya se lanzó o está cerrada"),
            )));
        }
        tx.execute(
            "UPDATE asignaciones SET pid=? WHERE id=?",
            params![pid, assignment_id],
        )?;
        Ok(tx.commit()?)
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
        let by_task = data.contains_key("tarea_id") || data.contains_key("proveedor");
        if !by_task {
            return self.close_assignment(required(data, "asignacion_id")?, data, causes);
        }
        if data.contains_key("asignacion_id") {
            return Err(rejected(
                "cierre: usa asignacion_id o tarea_id y proveedor, sin mezclarlos",
            ));
        }
        let task = sql(required(data, "tarea_id")?)?;
        let provider = sql(required(data, "proveedor")?)?;
        let update = closing_update(data, causes)?;
        let tx = self.conn.transaction()?;
        let launched: Vec<(i64, String)> = tx
            .prepare(
                "SELECT id, inicio FROM asignaciones WHERE tarea_id=? AND proveedor=? AND estado='lanzado' LIMIT 2",
            )?
            .query_map(params![task, provider], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let [(id, started)] = launched.as_slice() else {
            let problem = if launched.is_empty() {
                "no hay ninguna asignación"
            } else {
                "hay varias asignaciones"
            };
            return Err(rejected(format!(
                "cierre: {problem} en estado lanzado para la tarea '{}' y el proveedor '{}'",
                value_text(field(data, "tarea_id")),
                value_text(field(data, "proveedor"))
            )));
        };
        apply_close(&tx, &(*id).into(), data, update, true)?;
        if data
            .get("duracion_s")
            .and_then(Value::as_f64)
            .is_some_and(f64::is_finite)
            && let Ok(started) = parse_utc_timestamp(started)
        {
            let cap = round_to((Utc::now() - started).as_seconds_f64().max(0.0), 1);
            tx.execute(
                "UPDATE asignaciones SET duracion_s=?1 WHERE id=?2 AND duracion_s > ?1",
                params![cap, id],
            )?;
        }
        Ok(tx.commit()?)
    }

    pub fn close_assignment(
        &mut self,
        assignment_id: &Value,
        data: &Row,
        causes: &[&str],
    ) -> Result<(), HistoryError> {
        let update = closing_update(data, causes)?;
        let tx = self.conn.transaction()?;
        if !apply_close(&tx, assignment_id, data, update, false)? {
            return Err(missing_assignment(assignment_id));
        }
        Ok(tx.commit()?)
    }

    pub fn close_if_launched(
        &mut self,
        assignment_id: &Value,
        data: &Row,
        causes: &[&str],
    ) -> Result<bool, HistoryError> {
        let update = closing_update(data, causes)?;
        let tx = self.conn.transaction()?;
        let closed = apply_close(&tx, assignment_id, data, update, true)?;
        tx.commit()?;
        Ok(closed)
    }

    pub fn record_evaluation(
        &mut self,
        data: &Row,
        config: Option<&Config>,
    ) -> Result<i64, HistoryError> {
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
                quoted_list(SOURCES)
            )));
        }
        if !field(data, "resultado")
            .as_str()
            .is_some_and(|result| RESULTS.contains(&result))
        {
            return Err(rejected(format!(
                "evaluacion.resultado: uno de {}",
                quoted_list(RESULTS)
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
        let author = format!("{provider}/{model}");
        let same_as_author = evaluator.as_str().is_some_and(|evaluator| {
            evaluator == author
                || config.is_some_and(|config| same_model(config, evaluator, &author))
        });
        if same_as_author && source == "revision" {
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
        let tx = self.conn.transaction()?;
        if let Some(ban) = stored_ban_reason(&tx, provider, model, version)?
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

fn insert_task(
    tx: &rusqlite::Transaction<'_>,
    data: &Row,
    taxonomy: &BTreeMap<String, Vec<Value>>,
    criticalities: &[&str],
) -> Result<(), HistoryError> {
    let subcategory = field(data, "subcategoria");
    let categories = validate_task_taxonomy(taxonomy, field(data, "categorias"), subcategory)
        .map_err(rejected)?;
    if !field(data, "criticidad")
        .as_str()
        .is_some_and(|criticality| criticalities.contains(&criticality))
    {
        return Err(rejected(format!(
            "tarea.criticidad: una de {}",
            quoted_list(criticalities.iter().copied())
        )));
    }
    let complexity = field(data, "complejidad")
        .as_i64()
        .filter(|complexity| (1..=5).contains(complexity))
        .ok_or_else(|| rejected("tarea.complejidad: entero 1-5"))?;
    let execution = sql(required(data, "ejecucion_id")?)?;
    let id = sql(required(data, "id")?)?;
    let role = sql(required(data, "rol")?)?;
    let description = checked_text(field(data, "descripcion"), "descripcion", DESCRIPTION_LIMIT)?;
    tx.execute(
        "INSERT INTO tareas VALUES (?,?,?,?,?,?,?,?) ON CONFLICT (ejecucion_id, id) DO UPDATE SET \
         rol=excluded.rol, categorias=excluded.categorias, subcategoria=excluded.subcategoria, \
         complejidad=excluded.complejidad, criticidad=excluded.criticidad, descripcion=excluded.descripcion",
        params![
            execution,
            id,
            role,
            categories.to_string(),
            sql(subcategory)?,
            complexity,
            sql(&data["criticidad"])?,
            description,
        ],
    )?;
    Ok(())
}

fn insert_authorization(
    tx: &rusqlite::Transaction<'_>,
    execution_id: &Value,
    authorization: &Authorization,
) -> Result<(), HistoryError> {
    let tasks = authorization
        .tasks
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    tx.execute(
        "INSERT INTO autorizaciones_ejecucion (ejecucion_id, familia, tareas, max_lanzamientos, fecha) \
         VALUES (?,?,?,?,?)",
        params![
            sql(execution_id)?,
            authorization.family,
            tasks,
            authorization.max_launches,
            now(),
        ],
    )?;
    Ok(())
}

fn insert_selection(
    tx: &rusqlite::Transaction<'_>,
    execution_id: &str,
    task_id: &Value,
    result: &Row,
    limit: Option<usize>,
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
    let reason = field(result, "motivo").as_str().unwrap_or_default();
    let limit = limit.unwrap_or(usize::MAX);
    let end = reason
        .char_indices()
        .nth(limit)
        .map_or(reason.len(), |(index, _)| index);
    let reason = checked_str(&reason[..end], "motivo", limit)?;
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
            i64::from(field(result, "exploracion").as_bool() == Some(true)),
            sql(field(result, "confianza"))?,
            reason,
            Value::Array(candidates).to_string(),
        ],
    )?;
    Ok(tx.last_insert_rowid())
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
    if is_absent(value) {
        Ok(now().into())
    } else {
        sql(value)
    }
}

fn is_absent(value: &Value) -> bool {
    value.is_null() || value == ""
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
    if is_absent(value) {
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
    Ok(Some(Value::Array(checked).to_string()))
}

struct ClosingUpdate {
    assignments: Vec<String>,
    values: Vec<SqlValue>,
}

fn closing_update(data: &Row, causes: &[&str]) -> Result<ClosingUpdate, HistoryError> {
    let closed_states = &ASSIGNMENT_STATES[1..];
    let state = field(data, "estado");
    if !state
        .as_str()
        .is_some_and(|state| closed_states.contains(&state))
    {
        return Err(rejected(format!(
            "cierre.estado: uno de {}",
            quoted_list(closed_states.iter().copied())
        )));
    }
    let cause = field(data, "causa_fallo");
    if !cause.is_null() && !cause.as_str().is_some_and(|cause| causes.contains(&cause)) {
        let mut sorted = causes.to_vec();
        sorted.sort_unstable();
        return Err(rejected(format!(
            "cierre.causa_fallo: una de {}",
            quoted_list(sorted)
        )));
    }
    for key in ["aviso", "reset_cuota"] {
        checked_text(field(data, key), &format!("cierre.{key}"), EVIDENCE_LIMIT)?;
    }
    if let Some(tokens) = data.get("tokens") {
        normalized_tokens(tokens)?;
    }
    let mut assignments = vec!["estado=?".to_owned(), "fin=COALESCE(?, fin, ?)".to_owned()];
    let finished = field(data, "fin");
    let mut values = vec![
        sql(state)?,
        if is_absent(finished) {
            SqlValue::Null
        } else {
            sql(finished)?
        },
        now().into(),
    ];
    for key in ["duracion_s", "causa_fallo", "codigo_salida"] {
        if let Some(value) = data.get(key) {
            assignments.push(format!("{key}=?"));
            values.push(sql(value)?);
        }
    }
    if let Some(evidences) = data.get("evidencias") {
        assignments.push("evidencias=?".to_owned());
        values.push(evidence_text(evidences)?.into());
    }
    Ok(ClosingUpdate {
        assignments,
        values,
    })
}

fn apply_close(
    tx: &rusqlite::Transaction<'_>,
    assignment_id: &Value,
    data: &Row,
    ClosingUpdate {
        mut assignments,
        mut values,
    }: ClosingUpdate,
    only_launched: bool,
) -> Result<bool, HistoryError> {
    if let Some(metrics) = closing_metrics(tx, assignment_id, data)? {
        assignments.push("metricas=?".to_owned());
        values.push(metrics_text(&metrics)?.into());
    }
    values.push(sql(assignment_id)?);
    let condition = if only_launched {
        " AND estado='lanzado'"
    } else {
        ""
    };
    let statement = format!(
        "UPDATE asignaciones SET {} WHERE id=?{condition}",
        assignments.join(", ")
    );
    Ok(tx.execute(&statement, params_from_iter(values))? > 0)
}

fn closing_metrics(
    tx: &rusqlite::Transaction<'_>,
    assignment_id: &Value,
    data: &Row,
) -> Result<Option<Value>, HistoryError> {
    let mut merged: Vec<(String, Value)> = ["aviso", "reset_cuota"]
        .into_iter()
        .filter_map(|key| data.get(key).map(|value| (key.to_owned(), value.clone())))
        .collect();
    if let Some(tokens) = data.get("tokens") {
        merged.push(("tokens".to_owned(), normalized_tokens(tokens)?));
    }
    let explicit = data.get("metricas");
    if merged.is_empty() {
        return Ok(explicit.cloned());
    }
    let mut metrics: Map<String, Value> = match explicit {
        Some(Value::Object(metrics)) => metrics.clone(),
        Some(Value::Null) => Map::new(),
        Some(_) => return Err(rejected("cierre.metricas: objeto")),
        None => {
            let stored: Option<String> = tx
                .query_row(
                    "SELECT metricas FROM asignaciones WHERE id=?",
                    [sql(assignment_id)?],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            match stored {
                Some(text) => serde_json::from_str(&text)?,
                None => Map::new(),
            }
        }
    };
    metrics.extend(merged);
    Ok(Some(metrics.into()))
}

fn metrics_text(metrics: &Value) -> Result<Option<String>, HistoryError> {
    if metrics.is_null() {
        return Ok(None);
    }
    let object = metrics
        .as_object()
        .ok_or_else(|| rejected("cierre.metricas: objeto"))?;
    let quotas = match object.get("cuota") {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(quotas)) => quotas,
        Some(other) => {
            return Err(rejected(invalid_type(
                "cierre.metricas.cuota",
                other,
                "una lista",
            )));
        }
    };
    for quota in quotas {
        let observed = quota
            .as_object()
            .and_then(|quota| quota.get("observado"))
            .ok_or_else(|| rejected("cierre.metricas.cuota[]: indica 'observado': true|false"))?;
        boolean_flag(observed, "cierre.metricas.cuota[].observado").map_err(rejected)?;
    }
    Ok(Some(metrics.to_string()).filter(|_| !object.is_empty()))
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

pub(crate) fn normalized_tokens(value: &Value) -> Result<Value, HistoryError> {
    let object = value
        .as_object()
        .filter(|object| !object.is_empty())
        .ok_or_else(|| {
            rejected("cierre.tokens: objeto no vacío con claves de tokens enteras no negativas")
        })?;
    for (key, count) in object {
        if !TOKEN_KEYS.contains(&key.as_str()) {
            return Err(rejected(format!("cierre.tokens.{key}: clave desconocida")));
        }
        if !count.is_u64() {
            return Err(rejected(format!("cierre.tokens.{key}: entero no negativo")));
        }
    }
    let ordered: Map<String, Value> = TOKEN_KEYS
        .into_iter()
        .filter_map(|key| object.get(key).map(|count| (key.to_owned(), count.clone())))
        .collect();
    Ok(ordered.into())
}

fn missing_assignment(id: &Value) -> HistoryError {
    rejected(format!("asignación {} inexistente", value_text(id)))
}
