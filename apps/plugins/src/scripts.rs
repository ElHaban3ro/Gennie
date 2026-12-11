use crate::Controller;
use gennie_browser::routines;
use gennie_core::Result;
use gennie_db::{SqliteConnection, params};
use gennie_employees::traces::{Status as TraceStatus, TraceWriter};
use gennie_mcp::CallContext;
use gennie_plugin_lab::ActivityLog;
use serde_json::{Value, json};
use std::{
    sync::{Arc, atomic::Ordering},
    time::Instant,
};

impl Controller {
    pub(crate) fn script_request(&self, action: &str, request: &Value) -> Result<Value> {
        let db = &self.0.store.0;
        let can_generate = action == "script_list" && self.ca2web_settings().is_ok();
        let can_generate_boss =
            can_generate && self.builder_settings("ca2web_boss", "Ca2Web Boss").is_ok();
        match action {
            "script_list" => db.with_connection(|c| {
                let mut statement = c.prepare(
                    "SELECT id,revision,json_extract(bundle,'$.name'),json_extract(bundle,'$.description'),
                     json_extract(bundle,'$.origin'),json_array_length(bundle,'$.functions'),updated_at
                     FROM plugin_scripts ORDER BY updated_at DESC, id",
                )?;
                let scripts = statement.query_map([], |row| Ok(json!({
                    "id":row.get::<_, String>(0)?, "revision":row.get::<_, i64>(1)?,
                    "name":row.get::<_, String>(2)?, "description":row.get::<_, String>(3)?,
                    "origin":row.get::<_, String>(4)?, "function_count":row.get::<_, i64>(5)?,
                    "updated_at":row.get::<_, String>(6)?,
                })))?.collect::<std::result::Result<Vec<_>, _>>()?;
                Ok(json!({"scripts":scripts,"can_generate":can_generate,"can_generate_boss":can_generate_boss}))
            }),
            "script_get" => db.with_connection(|c| {
                let (key, revision, bundle) = read(c, id(request)?)?;
                let mut statement = c.prepare(
                    "SELECT id,revision,function,status,duration_ms,started_at
                     FROM plugin_script_runs WHERE script_key=?1 ORDER BY id DESC LIMIT 30",
                )?;
                let history = statement.query_map([key], |row| Ok(json!({
                    "id": row.get::<_, i64>(0)?, "revision": row.get::<_, i64>(1)?,
                    "function": row.get::<_, String>(2)?, "status": row.get::<_, String>(3)?,
                    "duration_ms": row.get::<_, Option<i64>>(4)?, "started_at": row.get::<_, String>(5)?,
                })))?.collect::<std::result::Result<Vec<_>, _>>()?;
                let generation: Option<String> = c.query_row(
                    "SELECT generation FROM plugin_scripts WHERE key=?1", [key], |row| row.get(0),
                )?;
                let generation = generation.as_deref().map(serde_json::from_str::<Value>).transpose()?;
                Ok(json!({"bundle":bundle,"key":key,"revision":revision,"history":history,"generation":generation}))
            }),
            "script_save" => {
                let raw = serde_json::to_vec(&request["bundle"])?;
                let bundle = routines::decode(&raw)?;
                let expected = expected(request)?;
                if expected > 0 && id(request)? != bundle.id {
                    return Err("El identificador del plugin se fija al crearlo".into());
                }
                let previous = if expected == 0 { None } else { Some(key(request)?) };
                let (key, revision) = db.with_connection(|c| save(c, &bundle, previous, expected, None))?;
                Ok(json!({"bundle":bundle,"key":key,"revision":revision}))
            }
            "script_delete" => db.with_connection(|c| {
                let changed = c.execute(
                    "DELETE FROM plugin_scripts WHERE id=?1 AND revision=?2 AND key=?3
                     AND NOT EXISTS(SELECT 1 FROM plugin_script_runs WHERE script_key=plugin_scripts.key AND status='running')",
                    params![id(request)?, expected(request)?, key(request)?],
                )?;
                if changed != 1 {
                    return Err("El plugin cambió o tiene una ejecución en curso".into());
                }
                Ok(json!({"status":"deleted"}))
            }),
            "script_run" => self.run_script(request),
            "script_generate" => self.generate_script(request),
            "script_generate_boss" => self.generate_with_boss(request),
            "script_boss_job" => self.boss_job(request["job_id"].as_i64().ok_or("Falta el trabajo de Ca2Web Boss")?),
            _ => Err("Acción de scripts no disponible".into()),
        }
    }

    pub(crate) fn ca2web_settings(&self) -> Result<gennie_llm::Settings> {
        self.builder_settings("ca2web", "Ca2Web")
    }
    pub(crate) fn builder_settings(&self, id: &str, name: &str) -> Result<gennie_llm::Settings> {
        let settings =
            gennie_employees::runtime_settings_by_id(&self.0.store.0, id).map_err(|error| {
                if error.is::<gennie_employees::HelperDisabled>() {
                    format!("Activa {name} en Empleados").into()
                } else {
                    error
                }
            })?;
        if settings.provider != gennie_employees::Provider::Codex.id() {
            return Err(format!("{name} requiere Codex con ChatGPT").into());
        }
        if !settings.local_actions {
            return Err(
                format!("{name} requiere el permiso efectivo de control de aplicaciones").into(),
            );
        }
        Ok(settings)
    }

    fn generate_script(&self, request: &Value) -> Result<Value> {
        let id = id(request)?;
        if !routines::identifier(id) {
            return Err("Usa un identificador válido para el nuevo plugin".into());
        }
        let objective = request["objective"]
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty() && value.len() <= 8000)
            .ok_or("Describe el objetivo del plugin en hasta 8000 bytes")?;
        let _execution = self
            .0
            .script_execution
            .try_lock()
            .map_err(|_| "Ya hay una operación JavaScript en curso")?;
        let trace = self.0.traces.start("ca2web", "Construcción de plugin");
        trace.event("Ca2Web", "Preparando la construcción y el navegador");
        trace.detail("Solicitud", &format!("Plugin solicitado · {id}"), objective);
        let outcome = (|| -> Result<Value> {
            self.check()?;
            let settings = self.ca2web_settings()?;
            let db = &self.0.store.0;
            db.with_connection(|c| {
                let exists: bool = c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM plugin_scripts WHERE id=?1)",
                    [id],
                    |row| row.get(0),
                )?;
                if exists {
                    return Err("Ya existe un plugin JavaScript con ese identificador".into());
                }
                Ok(())
            })?;
            self.0.browser.check_runtime()?;
            let activity = trace_activity(trace.writer());
            let (bundle, generation) = gennie_plugin_lab::Codex::generate_script(
                self.0.browser.clone(),
                &settings,
                objective,
                Arc::clone(&self.0.stopping),
                &activity,
            )?;
            let Some(mut bundle) = bundle else {
                return Ok(
                    json!({"status":"blocked","generation":generation,"activity":activity.snapshot()}),
                );
            };
            self.check()?;
            bundle.id = id.into();
            let (key, revision) =
                db.with_connection(|c| save(c, &bundle, None, 0, Some(&generation)))?;
            Ok(
                json!({"status":"saved","bundle":bundle,"key":key,"revision":revision,
            "generation":generation,"activity":activity.snapshot()}),
            )
        })();
        let (status, message) = match &outcome {
            Ok(value) if value["status"] == "saved" => (TraceStatus::Completed, "Plugin guardado"),
            Ok(_) => (TraceStatus::Blocked, "No quedó una rutina para guardar"),
            Err(_) if self.0.stopping.load(Ordering::Acquire) => {
                (TraceStatus::Interrupted, "La construcción se interrumpió")
            }
            Err(_) => (TraceStatus::Failed, "La construcción falló"),
        };
        trace.finish(status, message);
        outcome
    }

    fn run_script(&self, request: &Value) -> Result<Value> {
        let _execution = self
            .0
            .script_execution
            .try_lock()
            .map_err(|_| "Ya hay un script en ejecución")?;
        self.check()?;
        let db = &self.0.store.0;
        let id = id(request)?;
        let expected = expected(request)?;
        let expected_key = key(request)?;
        let name = request["function"]
            .as_str()
            .ok_or("Falta la función del script")?;
        let arguments = request["arguments"].clone();
        if !arguments.is_object() {
            return Err("Los argumentos deben ser un objeto JSON".into());
        }
        let (run_id, origin, source) = db.with_connection(|c| {
            let tx = c.transaction()?;
            let (key, revision, bundle) = read(&tx, id)?;
            if revision != expected || key != expected_key {
                return Err("El plugin cambió. Recarga su revisión antes de ejecutarlo.".into());
            }
            let source = bundle.functions.into_iter().find(|function| function.name == name)
                .ok_or("La función no forma parte del plugin guardado")?.source;
            let run_id = tx.query_row(
                "INSERT INTO plugin_script_runs(script_key,revision,function,status) VALUES (?1,?2,?3,'running') RETURNING id",
                params![key, revision, name], |row| row.get::<_, i64>(0),
            )?;
            tx.commit()?;
            Ok((run_id, bundle.origin, source))
        })?;
        let started = Instant::now();
        let mut activity = Vec::new();
        let outcome = routines::execute(
            &self.0.browser,
            &origin,
            &source,
            arguments,
            CallContext::default().with_shutdown(Arc::clone(&self.0.stopping)),
            routines::ExecutionOptions::default(),
            Some(&mut |event| activity.push(event.to_owned())),
        );
        let duration = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
        let status = if outcome.is_ok() {
            "ok"
        } else if self.0.stopping.load(Ordering::Acquire) {
            "interrupted"
        } else {
            "failed"
        };
        db.with_connection(|c| {
            c.execute(
                "UPDATE plugin_script_runs SET status=?2,duration_ms=?3 WHERE id=?1",
                params![run_id, status, duration],
            )?;
            Ok(())
        })?;
        Ok(match outcome {
            Ok(result) => {
                json!({"run_id":run_id,"revision":expected,"status":status,"duration_ms":duration,"data":result.result["data"],"activity":activity})
            }
            Err(error) => {
                json!({"run_id":run_id,"revision":expected,"status":status,"duration_ms":duration,"error":error.to_string(),"activity":activity})
            }
        })
    }
}

pub(crate) fn trace_activity(writer: TraceWriter) -> ActivityLog {
    ActivityLog::with_observer(move |source, message, detail| {
        if let Some(text) = detail {
            writer.detail(source, message, text);
        } else {
            writer.event(source, message);
        }
    })
}

pub(crate) fn save(
    c: &SqliteConnection,
    bundle: &routines::Bundle,
    previous: Option<i64>,
    expected: i64,
    generation: Option<&Value>,
) -> Result<(i64, i64)> {
    let revision = expected
        .checked_add(1)
        .ok_or("Revisión de plugin agotada")?;
    let raw = serde_json::to_string(bundle)?;
    if raw.len() > routines::OUTPUT_LIMIT {
        return Err("El plugin supera el límite de 256 KiB".into());
    }
    let changed = if expected == 0 {
        let generation = generation.map(serde_json::to_string).transpose()?;
        c.execute(
            "INSERT INTO plugin_scripts(id,revision,bundle,generation) VALUES (?1,1,?2,?3) ON CONFLICT(id) DO NOTHING",
            params![bundle.id, raw, generation],
        )?
    } else {
        c.execute(
            "UPDATE plugin_scripts SET revision=?3,bundle=?2,generation=NULL,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
             WHERE id=?1 AND revision=?4 AND key=?5",
            params![bundle.id, raw, revision, expected, previous],
        )?
    };
    if changed != 1 {
        return Err("El identificador ya existe o la revisión cambió. Recarga el plugin.".into());
    }
    let key = c.query_row(
        "SELECT key FROM plugin_scripts WHERE id=?1",
        [&bundle.id],
        |row| row.get(0),
    )?;
    Ok((key, revision))
}

fn id(request: &Value) -> Result<&str> {
    request["id"]
        .as_str()
        .ok_or_else(|| "Falta el identificador del plugin".into())
}

fn expected(request: &Value) -> Result<i64> {
    request["expected_revision"]
        .as_i64()
        .filter(|value| *value >= 0)
        .ok_or_else(|| "Falta la revisión esperada del plugin".into())
}

fn key(request: &Value) -> Result<i64> {
    request["key"]
        .as_i64()
        .filter(|value| *value > 0)
        .ok_or_else(|| "Falta la identidad del plugin guardado".into())
}

fn read(c: &SqliteConnection, id: &str) -> Result<(i64, i64, routines::Bundle)> {
    let mut query = c.prepare("SELECT key,revision,bundle FROM plugin_scripts WHERE id=?1")?;
    let mut rows = query.query([id])?;
    let row = rows.next()?.ok_or("No existe ese plugin con código")?;
    let (key, revision, raw): (i64, i64, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
    Ok((key, revision, routines::decode(raw.as_bytes())?))
}
