use std::collections::{BTreeMap, BTreeSet, HashMap};

use orq_core::progress::{DurationSample, ExecutionTask, ProgressAttempt};
use orq_core::selection::{Authorization, ExecutionMode, ModelState, RegisteredAuthorization};
use orq_core::text::value_text;
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde::Serialize;
use serde_json::Value;

use super::{History, HistoryError, Row, json_value, rejected, sql, user_version};

const UNSPECIFIED_BAN_REASON: &str = "decisión del usuario";
const MODE_SCHEMA: i64 = 4;
const AUTHORIZATION_SCHEMA: i64 = 5;
pub(super) const AUTHORIZATION_COLUMNS: &str = "au.id, au.familia, au.tareas, au.max_lanzamientos, \
     (SELECT COUNT(*) FROM asignaciones a WHERE a.autorizacion_id = au.id)";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModelKey {
    pub provider: String,
    pub model: String,
    pub version: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelStates {
    pub authorized: BTreeSet<ModelKey>,
    pub banned: BTreeMap<ModelKey, String>,
}

impl From<ModelStates> for ModelState {
    fn from(states: ModelStates) -> Self {
        let key = |key: ModelKey| (key.provider, key.model, key.version);
        Self {
            authorized: states.authorized.into_iter().map(key).collect(),
            banned: states
                .banned
                .into_iter()
                .map(|(model, reason)| (key(model), reason))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RegisteredModel {
    #[serde(rename = "proveedor")]
    pub provider: String,
    #[serde(rename = "modelo")]
    pub model: String,
    #[serde(rename = "version_modelo")]
    pub version: String,
    #[serde(rename = "estado")]
    pub state: String,
    #[serde(rename = "fecha")]
    pub date: Option<String>,
    #[serde(rename = "motivo")]
    pub reason: Option<String>,
    #[serde(rename = "origen")]
    pub origin: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignedModel {
    pub execution: String,
    pub provider: String,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProgressSnapshot {
    pub execution_state: String,
    pub tasks: Vec<ExecutionTask>,
    pub attempts: Vec<ProgressAttempt>,
    pub samples: Vec<DurationSample>,
}

impl History {
    pub fn execution_state(&self, execution_id: &str) -> Result<Option<String>, HistoryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT estado FROM ejecuciones WHERE id=?",
                [execution_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn execution_mode(
        &self,
        execution_id: &str,
    ) -> Result<Option<ExecutionMode>, HistoryError> {
        stored_mode(&self.conn, &execution_id.into())
    }

    pub fn execution_authorizations(
        &self,
        execution_id: &str,
    ) -> Result<Vec<RegisteredAuthorization>, HistoryError> {
        stored_registered_authorizations(&self.conn, &execution_id.into())
    }

    pub fn assignment_authorization(
        &self,
        assignment_id: i64,
    ) -> Result<Option<RegisteredAuthorization>, HistoryError> {
        if user_version(&self.conn)? < AUTHORIZATION_SCHEMA {
            return Ok(None);
        }
        Ok(self
            .conn
            .query_row(
                "SELECT au.id, au.familia FROM autorizaciones_ejecucion au \
                 JOIN asignaciones a ON a.autorizacion_id = au.id AND au.ejecucion_id = a.ejecucion_id \
                 WHERE a.id=?",
                [assignment_id],
                |row| {
                    Ok(RegisteredAuthorization::held_by_assignment(
                        row.get(0)?,
                        row.get(1)?,
                    ))
                },
            )
            .optional()?)
    }

    pub fn assigned_model(
        &self,
        assignment_id: i64,
    ) -> Result<Option<AssignedModel>, HistoryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT ejecucion_id, proveedor, modelo FROM asignaciones WHERE id=?",
                [assignment_id],
                |row| {
                    Ok(AssignedModel {
                        execution: row.get(0)?,
                        provider: row.get(1)?,
                        model: row.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn assignment_identity(
        &self,
        assignment_id: i64,
    ) -> Result<Option<Vec<SqlValue>>, HistoryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT ejecucion_id, tarea_id, intento, inicio FROM asignaciones WHERE id=?",
                [assignment_id],
                |row| (0..4).map(|index| row.get(index)).collect(),
            )
            .optional()?)
    }

    pub fn assignments_with_evaluations(
        &self,
        provider: Option<&str>,
        model: Option<&str>,
    ) -> Result<Vec<Row>, HistoryError> {
        let mut filter = String::from(
            "FROM asignaciones a JOIN tareas t ON t.ejecucion_id=a.ejecucion_id AND t.id=a.tarea_id \
             WHERE a.estado != 'lanzado'",
        );
        let mut values = Vec::new();
        for (column, value) in [("a.proveedor", provider), ("a.modelo", model)] {
            if let Some(value) = value.filter(|value| !value.is_empty()) {
                filter.push_str(&format!(" AND {column}=?"));
                values.push(value);
            }
        }
        let mut rows = self.rows(
            &format!(
                "SELECT a.*, t.categorias, t.subcategoria, t.complejidad, t.criticidad, t.rol {filter} \
                 ORDER BY a.ejecucion_id, a.tarea_id, a.intento"
            ),
            params_from_iter(&values),
        )?;
        let mut evaluations: HashMap<i64, Vec<Value>> = HashMap::new();
        for evaluation in self.rows(
            &format!(
                "SELECT * FROM evaluaciones WHERE asignacion_id IN (SELECT a.id {filter}) ORDER BY id"
            ),
            params_from_iter(&values),
        )? {
            let assignment = evaluation["asignacion_id"].as_i64().unwrap_or_default();
            evaluations.entry(assignment).or_default().push(evaluation.into());
        }
        for row in &mut rows {
            let categories = serde_json::from_str(row["categorias"].as_str().unwrap_or("null"))?;
            row.insert("categorias".into(), categories);
            parse_row_metrics(row)?;
            let assignment = row["id"].as_i64().unwrap_or_default();
            let evaluations = evaluations.remove(&assignment).unwrap_or_default();
            row.insert("evaluaciones".into(), evaluations.into());
        }
        Ok(rows)
    }

    pub fn in_flight(&self, execution_id: &str) -> Result<BTreeMap<String, i64>, HistoryError> {
        let mut statement = self.conn.prepare(
            "SELECT proveedor, COUNT(*) FROM asignaciones WHERE ejecucion_id=? AND estado='lanzado' \
             GROUP BY proveedor",
        )?;
        let counts = statement.query_map([execution_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(counts.collect::<Result<_, _>>()?)
    }

    pub fn in_flight_detail(&self, execution_id: Option<&str>) -> Result<Vec<Row>, HistoryError> {
        let select = "SELECT id, ejecucion_id, tarea_id, proveedor, modelo, pid, inicio FROM asignaciones \
                      WHERE estado='lanzado'";
        match execution_id.filter(|id| !id.is_empty()) {
            Some(id) => self.rows(&format!("{select} AND ejecucion_id=? ORDER BY id"), [id]),
            None => self.rows(&format!("{select} ORDER BY id"), []),
        }
    }

    pub fn attempts(&self, execution_id: &str, task_id: &Value) -> Result<Vec<Row>, HistoryError> {
        let mut rows = self.rows(
            "SELECT id, proveedor, modelo, estado, causa_fallo, metricas FROM asignaciones WHERE ejecucion_id=? \
             AND tarea_id=? ORDER BY intento",
            params![execution_id, sql(task_id)?],
        )?;
        for row in &mut rows {
            parse_row_metrics(row)?;
        }
        Ok(rows)
    }

    pub fn progress_snapshot(
        &self,
        execution_id: &str,
    ) -> Result<Option<ProgressSnapshot>, HistoryError> {
        let Some(execution_state) = self.execution_state(execution_id)? else {
            return Ok(None);
        };
        let mut task_stmt = self
            .conn
            .prepare("SELECT id, rol, complejidad FROM tareas WHERE ejecucion_id=?")?;
        let tasks = task_stmt
            .query_map([execution_id], |row| {
                Ok(ExecutionTask {
                    id: row.get(0)?,
                    role: row.get(1)?,
                    complexity: optional_complexity(row.get_ref(2)?),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut attempt_stmt = self.conn.prepare(
            "SELECT tarea_id, inicio, duracion_s, estado, metricas \
             FROM asignaciones WHERE ejecucion_id=? ORDER BY tarea_id, intento",
        )?;
        let attempts = attempt_stmt
            .query_map([execution_id], |row| {
                let metrics: Option<String> = row.get(4)?;
                Ok(ProgressAttempt {
                    task_id: row.get(0)?,
                    started_at: row.get(1)?,
                    duration_s: optional_f64(row.get_ref(2)?),
                    state: row.get(3)?,
                    notice: metrics.as_deref().and_then(parse_metrics_notice),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut sample_stmt = self.conn.prepare(
            "SELECT t.rol, t.complejidad, a.duracion_s \
             FROM asignaciones a \
             JOIN tareas t ON t.ejecucion_id=a.ejecucion_id AND t.id=a.tarea_id \
             WHERE a.estado='terminado' AND a.duracion_s > 0 AND a.duracion_s <= 604800",
        )?;
        let samples = sample_stmt
            .query_map([], |row| {
                Ok(
                    optional_f64(row.get_ref(2)?).map(|duration_s| DurationSample {
                        role: row.get(0).unwrap_or_default(),
                        complexity: optional_complexity(row.get_ref(1).unwrap_or(ValueRef::Null)),
                        duration_s,
                    }),
                )
            })?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect();

        Ok(Some(ProgressSnapshot {
            execution_state,
            tasks,
            attempts,
            samples,
        }))
    }

    pub fn execution_selections(&self, execution_id: &str) -> Result<Vec<Row>, HistoryError> {
        self.rows(
            "SELECT * FROM selecciones WHERE ejecucion_id=? ORDER BY id",
            [execution_id],
        )
    }

    pub fn execution_explorations(&self, execution_id: &str) -> Result<Vec<bool>, HistoryError> {
        let mut statement = self
            .conn
            .prepare("SELECT exploracion FROM selecciones WHERE ejecucion_id=? ORDER BY id")?;
        let flags = statement.query_map([execution_id], |row| {
            Ok(matches!(row.get_ref(0)?, ValueRef::Integer(flag) if flag != 0))
        })?;
        Ok(flags.collect::<Result<_, _>>()?)
    }

    pub fn history(&self, limit: i64, execution: Option<&str>) -> Result<Vec<Row>, HistoryError> {
        let authorization = if user_version(&self.conn)? < AUTHORIZATION_SCHEMA {
            "NULL"
        } else {
            "a.autorizacion_id"
        };
        let mut rows = self.rows(
            &format!(
                "SELECT a.id, a.ejecucion_id, a.tarea_id, a.intento, a.proveedor, a.modelo, a.version_modelo, \
                 a.esfuerzo, a.estado, a.causa_fallo, a.exploracion, a.pid, \
                 {authorization} AS autorizacion_id, s.motivo, s.confianza, \
                 (SELECT GROUP_CONCAT(e.fuente || ':' || e.resultado, ' ') FROM evaluaciones e \
                 WHERE e.asignacion_id=a.id) AS evaluaciones FROM asignaciones a \
                 LEFT JOIN selecciones s ON s.id=a.seleccion_id WHERE ?2 IS NULL OR a.ejecucion_id=?2 \
                 ORDER BY a.inicio DESC, a.id DESC LIMIT ?1"
            ),
            params![limit, execution],
        )?;
        for row in &mut rows {
            if row["autorizacion_id"].is_null() {
                row.shift_remove("autorizacion_id");
            }
        }
        Ok(rows)
    }

    pub fn ban_reason(
        &self,
        provider: &str,
        model: &str,
        version: &str,
    ) -> Result<Option<String>, HistoryError> {
        stored_ban_reason(&self.conn, provider, model, version)
    }

    pub fn model_states(&self) -> Result<ModelStates, HistoryError> {
        self.model_states_without(None)
    }

    pub fn model_states_without(
        &self,
        assignment_id: Option<i64>,
    ) -> Result<ModelStates, HistoryError> {
        stored_model_states(&self.conn, assignment_id)
    }

    pub fn registered_models(&self) -> Result<Vec<RegisteredModel>, HistoryError> {
        let mut statement = self.conn.prepare(
            "SELECT proveedor, modelo, version_modelo, estado, fecha, motivo FROM autorizaciones_modelos \
             ORDER BY estado DESC, proveedor, modelo, version_modelo",
        )?;
        let mut models = statement
            .query_map([], |row| {
                Ok(RegisteredModel {
                    provider: row.get(0)?,
                    model: row.get(1)?,
                    version: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    state: row.get(3)?,
                    date: row.get(4)?,
                    reason: row.get(5)?,
                    origin: "autorizacion".to_owned(),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let explicit: BTreeSet<(String, String, String)> = models
            .iter()
            .map(|row| (row.provider.clone(), row.model.clone(), row.version.clone()))
            .collect();
        let banned_globally: BTreeSet<(String, String)> = models
            .iter()
            .filter(|row| row.state == "baneado" && row.version.is_empty())
            .map(|row| (row.provider.clone(), row.model.clone()))
            .collect();
        let mut used = self.conn.prepare(
            "SELECT proveedor, modelo, COALESCE(version_modelo, '') AS version_modelo, MIN(inicio) AS fecha, \
             COUNT(*) AS usos FROM asignaciones GROUP BY proveedor, modelo, COALESCE(version_modelo, '') \
             ORDER BY proveedor, modelo, version_modelo",
        )?;
        let used = used.query_map([], |row| {
            Ok(RegisteredModel {
                provider: row.get(0)?,
                model: row.get(1)?,
                version: row.get(2)?,
                state: "usado".to_owned(),
                date: row.get(3)?,
                reason: Some(format!(
                    "{} asignación(es) en histórico",
                    row.get::<_, i64>(4)?
                )),
                origin: "asignaciones".to_owned(),
            })
        })?;
        for row in used {
            let row = row?;
            let key = (row.provider.clone(), row.model.clone(), row.version.clone());
            if !explicit.contains(&key)
                && !banned_globally.contains(&(row.provider.clone(), row.model.clone()))
            {
                models.push(row);
            }
        }
        Ok(models)
    }
}

pub(super) fn stored_ban_reason(
    conn: &Connection,
    provider: &str,
    model: &str,
    version: &str,
) -> Result<Option<String>, HistoryError> {
    let reason: Option<Option<String>> = conn
        .query_row(
            "SELECT motivo FROM autorizaciones_modelos WHERE proveedor=? AND modelo=? AND estado='baneado' \
             AND version_modelo IN ('', ?) ORDER BY version_modelo='' DESC LIMIT 1",
            params![provider, model, version],
            |row| row.get(0),
        )
        .optional()?;
    Ok(reason.map(stated_reason))
}

pub(super) fn stored_model_states(
    conn: &Connection,
    assignment_id: Option<i64>,
) -> Result<ModelStates, HistoryError> {
    let mut states = ModelStates::default();
    let mut used = conn.prepare(
        "SELECT DISTINCT proveedor, modelo, COALESCE(version_modelo, '') FROM asignaciones \
         WHERE ?1 IS NULL OR id != ?1",
    )?;
    for key in used.query_map([assignment_id], |row| model_key(row, 0))? {
        states.authorized.insert(key?);
    }
    let mut decisions = conn.prepare(
        "SELECT proveedor, modelo, version_modelo, estado, motivo FROM autorizaciones_modelos",
    )?;
    let rows = decisions.query_map([], |row| {
        Ok((
            model_key(row, 0)?,
            row.get::<_, String>(3)?,
            row.get::<_, Option<String>>(4)?,
        ))
    })?;
    for row in rows {
        let (key, state, reason) = row?;
        match state.as_str() {
            "baneado" => {
                states.banned.insert(key, stated_reason(reason));
            }
            "autorizado" => {
                states.authorized.insert(key);
            }
            _ => {}
        }
    }
    Ok(states)
}

pub(super) fn stored_mode(
    conn: &Connection,
    execution_id: &Value,
) -> Result<Option<ExecutionMode>, HistoryError> {
    let column = if user_version(conn)? < MODE_SCHEMA {
        "'normal'"
    } else {
        "modo"
    };
    let stored = conn
        .query_row(
            &format!("SELECT {column} FROM ejecuciones WHERE id=?"),
            [sql(execution_id)?],
            |row| Ok(json_value(row.get_ref(0)?)),
        )
        .optional()?;
    stored
        .map(|mode| {
            mode.as_str().and_then(ExecutionMode::parse).ok_or_else(|| {
                rejected(format!(
                    "la ejecución {} tiene un modo no válido en el histórico: {}",
                    value_text(execution_id),
                    value_text(&mode)
                ))
            })
        })
        .transpose()
}

pub(super) fn stored_registered_authorizations(
    conn: &Connection,
    execution_id: &Value,
) -> Result<Vec<RegisteredAuthorization>, HistoryError> {
    if user_version(conn)? < AUTHORIZATION_SCHEMA {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(&format!(
        "SELECT {AUTHORIZATION_COLUMNS} FROM autorizaciones_ejecucion au WHERE au.ejecucion_id=? \
         ORDER BY au.familia"
    ))?;
    let rows = statement.query_map([sql(execution_id)?], registered_authorization)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(super) fn stored_authorizations(
    conn: &Connection,
    execution_id: &Value,
) -> Result<Vec<Authorization>, HistoryError> {
    Ok(stored_registered_authorizations(conn, execution_id)?
        .into_iter()
        .map(|registered| registered.authorization)
        .collect())
}

pub(super) fn registered_authorization(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<RegisteredAuthorization> {
    let tasks = row
        .get::<_, Option<String>>(2)?
        .map(|text| serde_json::from_str(&text))
        .transpose()
        .map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, error.into())
        })?;
    Ok(RegisteredAuthorization {
        id: row.get(0)?,
        authorization: Authorization {
            family: row.get(1)?,
            tasks,
            max_launches: row.get(3)?,
        },
        launches: row.get(4)?,
    })
}

fn model_key(row: &rusqlite::Row<'_>, start: usize) -> rusqlite::Result<ModelKey> {
    Ok(ModelKey {
        provider: row.get(start)?,
        model: row.get(start + 1)?,
        version: row.get::<_, Option<String>>(start + 2)?.unwrap_or_default(),
    })
}

fn stated_reason(reason: Option<String>) -> String {
    reason
        .filter(|reason| !reason.is_empty())
        .unwrap_or_else(|| UNSPECIFIED_BAN_REASON.to_owned())
}

fn optional_f64(value: ValueRef<'_>) -> Option<f64> {
    match value {
        ValueRef::Integer(integer) => Some(integer as f64),
        ValueRef::Real(real) => Some(real),
        _ => None,
    }
}

fn optional_complexity(value: ValueRef<'_>) -> Option<u8> {
    match value {
        ValueRef::Integer(integer) if (1..=5).contains(&integer) => Some(integer as u8),
        _ => None,
    }
}

fn parse_row_metrics(row: &mut Row) -> Result<(), HistoryError> {
    let metrics = match row["metricas"].as_str().filter(|text| !text.is_empty()) {
        Some(text) => serde_json::from_str(text)?,
        None => Value::Null,
    };
    row.insert("metricas".into(), metrics);
    Ok(())
}

fn parse_metrics_notice(text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    serde_json::from_str::<Value>(text)
        .ok()?
        .get("aviso")?
        .as_str()
        .map(str::to_owned)
}
