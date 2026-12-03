use std::collections::{BTreeMap, BTreeSet, HashMap};

use rusqlite::types::Value as SqlValue;
use rusqlite::{OptionalExtension, params, params_from_iter};
use serde::Serialize;
use serde_json::Value;

use super::{History, HistoryError, Row, sql};

const UNSPECIFIED_BAN_REASON: &str = "decisión del usuario";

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
pub struct AssignmentTask {
    pub task_id: String,
    pub selection_reason: Option<String>,
}

impl History {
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

    pub fn assignment_task(
        &self,
        assignment_id: i64,
    ) -> Result<Option<AssignmentTask>, HistoryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT a.tarea_id, s.motivo FROM asignaciones a LEFT JOIN selecciones s ON s.id=a.seleccion_id \
                 WHERE a.id=?",
                [assignment_id],
                |row| {
                    Ok(AssignmentTask {
                        task_id: row.get(0)?,
                        selection_reason: row.get(1)?,
                    })
                },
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
            let metrics = match row["metricas"].as_str().filter(|text| !text.is_empty()) {
                Some(text) => serde_json::from_str(text)?,
                None => Value::Null,
            };
            row.insert("metricas".into(), metrics);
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
        self.rows(
            "SELECT id, proveedor, modelo, estado, causa_fallo FROM asignaciones WHERE ejecucion_id=? \
             AND tarea_id=? ORDER BY intento",
            params![execution_id, sql(task_id)?],
        )
    }

    pub fn execution_selections(&self, execution_id: &str) -> Result<Vec<Row>, HistoryError> {
        self.rows(
            "SELECT * FROM selecciones WHERE ejecucion_id=? ORDER BY id",
            [execution_id],
        )
    }

    pub fn history(&self, limit: i64) -> Result<Vec<Row>, HistoryError> {
        self.rows(
            "SELECT a.id, a.ejecucion_id, a.tarea_id, a.intento, a.proveedor, a.modelo, a.version_modelo, \
             a.esfuerzo, a.estado, a.causa_fallo, a.exploracion, a.pid, s.motivo, s.confianza, \
             (SELECT GROUP_CONCAT(e.fuente || ':' || e.resultado, ' ') FROM evaluaciones e \
             WHERE e.asignacion_id=a.id) AS evaluaciones FROM asignaciones a \
             LEFT JOIN selecciones s ON s.id=a.seleccion_id ORDER BY a.inicio DESC, a.id DESC LIMIT ?",
            [limit],
        )
    }

    pub fn ban_reason(
        &self,
        provider: &str,
        model: &str,
        version: &str,
    ) -> Result<Option<String>, HistoryError> {
        let reason: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT motivo FROM autorizaciones_modelos WHERE proveedor=? AND modelo=? AND estado='baneado' \
                 AND version_modelo IN ('', ?) ORDER BY version_modelo='' DESC LIMIT 1",
                params![provider, model, version],
                |row| row.get(0),
            )
            .optional()?;
        Ok(reason.map(stated_reason))
    }

    pub fn model_states(&self) -> Result<ModelStates, HistoryError> {
        let mut states = ModelStates::default();
        let mut used = self.conn.prepare(
            "SELECT DISTINCT proveedor, modelo, COALESCE(version_modelo, '') FROM asignaciones",
        )?;
        for key in used.query_map([], |row| model_key(row, 0))? {
            states.authorized.insert(key?);
        }
        let mut decisions = self.conn.prepare(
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
