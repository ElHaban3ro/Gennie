use crate::{Controller, scripts};
use gennie_browser::routines::{self, Bundle, Routine};
use gennie_ca2web::{BossPlan, Check, CheckStatus, DelegatedFunction};
use gennie_core::Result;
use gennie_db::{SqliteConnection, params};
use gennie_employees::traces::{Status as TraceStatus, TraceRun};
use gennie_plugin_lab::Codex;
use serde_json::{Value, json};
use std::{
    sync::{Arc, atomic::Ordering},
    time::Instant,
};

#[derive(Clone, Debug)]
pub struct BossAssignment {
    pub instance_id: String,
    pub assignment_id: i64,
    pub revision: u32,
    pub source: u32,
    pub origin: String,
    pub objective: String,
}

impl BossAssignment {
    pub fn web_source(url: &str) -> Option<(String, String)> {
        let mut url = reqwest::Url::parse(url).ok()?;
        if !matches!(url.scheme(), "https" | "http")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return None;
        }
        url.set_query(None);
        url.set_fragment(None);
        Some((url.origin().ascii_serialization(), url.into()))
    }
}

pub type AssignmentCheck = Arc<dyn Fn(&BossAssignment) -> Result<()> + Send + Sync>;

impl Controller {
    pub(crate) fn start_boss(&self) -> Result<()> {
        self.0.store.0.with_connection(|c| {
            c.execute("UPDATE plugin_boss_jobs SET status='interrupted', detail='La construcción se interrumpió.' WHERE status='running'", [])?;
            Ok(())
        })?;
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let controller = self.clone();
        let worker = std::thread::Builder::new()
            .name("ca2web-boss".into())
            .spawn(move || worker(controller, receiver))?;
        *self
            .0
            .boss_worker
            .lock()
            .map_err(|_| "Worker de Ca2Web Boss inválido")? = Some(worker);
        *self
            .0
            .boss_wake
            .lock()
            .map_err(|_| "Avisos de Ca2Web Boss inválidos")? = Some(sender);
        self.wake_boss();
        Ok(())
    }

    pub(crate) fn stop_boss(&self) -> Result<()> {
        self.0
            .boss_wake
            .lock()
            .map_err(|_| "Avisos de Ca2Web Boss inválidos")?
            .take();
        if let Some(worker) = self
            .0
            .boss_worker
            .lock()
            .map_err(|_| "Worker de Ca2Web Boss inválido")?
            .take()
        {
            worker
                .join()
                .map_err(|_| "El worker de Ca2Web Boss terminó inesperadamente")?;
        }
        Ok(())
    }

    fn wake_boss(&self) {
        if let Ok(wake) = self.0.boss_wake.lock()
            && let Some(wake) = wake.as_ref()
        {
            let _ = wake.try_send(());
        }
    }

    pub fn configure_boss_assignments(&self, check: AssignmentCheck) -> Result<()> {
        *self
            .0
            .boss_check
            .lock()
            .map_err(|_| "Validador del Boss inválido")? = Some(check);
        Ok(())
    }

    pub fn enqueue_boss(&self, source: &BossAssignment) -> Result<Value> {
        self.check()?;
        self.builder_settings("ca2web_boss", "Ca2Web Boss")?;
        self.ca2web_settings()?;
        self.validate_boss_assignment(source)?;
        let plugin_id = format!(
            "assignment_{}_{}_{}",
            source.instance_id, source.revision, source.source
        );
        if source.assignment_id <= 0
            || !routines::identifier(&plugin_id)
            || !routines::valid_origin(&source.origin)
        {
            return Err("Fuente de Encargos inválida".into());
        }
        let id = self.0.store.0.with_connection(|c| {
            c.execute(
                "INSERT INTO plugin_boss_jobs(assignment_id,instance_id,revision,source,origin,objective,plugin_id)
                 VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(instance_id,revision,source) DO NOTHING",
                params![source.assignment_id,source.instance_id,source.revision,source.source,source.origin,source.objective,plugin_id],
            )?;
            Ok(c.query_row(
                "SELECT id FROM plugin_boss_jobs WHERE instance_id=?1 AND revision=?2 AND source=?3",
                params![source.instance_id,source.revision,source.source], |row| row.get::<_, i64>(0),
            )?)
        })?;
        self.wake_boss();
        self.boss_job(id)
    }

    pub fn boss_job(&self, id: i64) -> Result<Value> {
        self.check()?;
        let (mut status, generation) = self.0.store.0.with_connection(|c| Ok(c.query_row(
            "SELECT assignment_id,revision,source,plugin_id,status,detail,generation FROM plugin_boss_jobs WHERE id=?1",
            [id], |row| Ok((json!({
                "job_id":id,"assignment_id":row.get::<_, i64>(0)?,"revision":row.get::<_, u32>(1)?,
                "source":row.get::<_, u32>(2)?,"plugin_id":row.get::<_, String>(3)?,
                "status":row.get::<_, String>(4)?,"detail":row.get::<_, String>(5)?,
            }), row.get::<_, Option<String>>(6)?)),
        )?))?;
        if let Some(generation) = generation {
            status["generation"] = serde_json::from_str(&generation)?;
        }
        Ok(status)
    }

    pub(crate) fn generate_with_boss(&self, request: &Value) -> Result<Value> {
        let id = request["id"]
            .as_str()
            .filter(|id| routines::identifier(id))
            .ok_or("Identificador del plugin inválido")?;
        let objective = request["objective"]
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty() && text.len() <= 8000)
            .ok_or("Describe el objetivo del plugin")?;
        let _execution = self
            .0
            .script_execution
            .try_lock()
            .map_err(|_| "Ya hay una operación JavaScript en curso")?;
        let result = self.build_with_boss(id, objective, None)?;
        self.persist_boss(id, result, None)
    }

    fn build_with_boss(
        &self,
        id: &str,
        objective: &str,
        source: Option<&BossAssignment>,
    ) -> Result<BossResult> {
        let trace = self
            .0
            .traces
            .start("ca2web_boss", "Planificación y delegación");
        trace.event("Ca2Web Boss", "Preparando la visita al sitio");
        trace.detail("Solicitud", &format!("Plugin solicitado · {id}"), objective);
        let result = (|| {
            self.check()?;
            if let Some(source) = source {
                self.validate_boss_assignment(source)?;
            }
            let boss = self.builder_settings("ca2web_boss", "Ca2Web Boss")?;
            self.ca2web_settings()?;
            self.0.store.0.with_connection(|c| {
                let exists: bool = c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM plugin_scripts WHERE id=?1)",
                    [id],
                    |r| r.get(0),
                )?;
                if exists {
                    return Err("Ya existe un plugin JavaScript con ese identificador".into());
                }
                Ok(())
            })?;
            let started = Instant::now();
            let plan = Codex::plan_script(
                self.0.browser.clone(),
                &boss,
                objective,
                source.map(|source| source.origin.as_str()),
                &self.0.stopping,
                &scripts::trace_activity(trace.writer()),
            )?;
            trace.detail("Codex", "Resumen del plan", &plan.summary);
            let result = if let Some(origin) = plan.origin.as_deref() {
                trace.event(
                    "Ca2Web Boss",
                    &format!("Plan validado con {} funciones", plan.functions.len()),
                );
                for function in &plan.functions {
                    trace.event("Plan", &function.name);
                }
                let mut built = Vec::new();
                for (index, function) in plan.functions.iter().enumerate() {
                    self.check()?;
                    self.builder_settings("ca2web_boss", "Ca2Web Boss")?;
                    if let Some(source) = source {
                        self.validate_boss_assignment(source)?;
                    }
                    trace.event(
                        "Ca2Web Boss",
                        &format!(
                            "Iniciando Ca2Web para {} ({}/{})",
                            function.name,
                            index + 1,
                            plan.functions.len()
                        ),
                    );
                    let delegated = self.build_delegated(origin, function, objective, &trace);
                    trace.detail(
                        "Ca2Web",
                        &format!("{} · {}", function.name, delegated.label()),
                        &delegated.check.detail,
                    );
                    built.push(delegated);
                }
                merge_plan(id, &plan, built)
            } else {
                BossResult {
                    bundle: None,
                    checks: Vec::new(),
                    status: "blocked",
                    detail: plan.summary.clone(),
                    generation: Value::Null,
                }
            };
            if let Some(bundle) = &result.bundle {
                trace.event(
                    "Ca2Web Boss",
                    &format!("Título del plugin · {}", bundle.name),
                );
            }
            let generation = json!({
               "builder":"ca2web_boss","model":boss.model,"duration_ms":started.elapsed().as_millis() as u64,
               "analysis":{"analysis":plan.summary}, "plan":plan, "functions":result.checks,
               "check":{"status":result.status,"detail":result.detail},
            });
            Ok(BossResult {
                generation,
                ..result
            })
        })();
        let (status, message) = match &result {
            Ok(BossResult {
                bundle: Some(_), ..
            }) => (TraceStatus::Completed, "Construcción delegada terminada"),
            Ok(result) if result.status == "build_failed" => (
                TraceStatus::Failed,
                "La construcción terminó con errores. Consulta el resultado de cada función.",
            ),
            Ok(_) => (TraceStatus::Blocked, "No se obtuvo una rutina para guardar"),
            Err(_) if self.0.stopping.load(Ordering::Acquire) => {
                (TraceStatus::Interrupted, "La construcción se interrumpió")
            }
            Err(_) => (
                TraceStatus::Failed,
                "No se pudo completar la construcción delegada",
            ),
        };
        trace.finish(status, message);
        result
    }

    fn build_delegated(
        &self,
        origin: &str,
        function: &DelegatedFunction,
        objective: &str,
        boss_trace: &TraceRun,
    ) -> DelegatedBuild {
        let trace = self.0.traces.start("ca2web", "Función delegada");
        trace.event("Ca2Web Boss", &format!("Recibió {}", function.name));
        let scope = format!(
            "Solicitud original y alcance que debes respetar:\n{objective}\n\nÚnica función delegada, {}:\n{}",
            function.name, function.objective
        );
        boss_trace.detail(
            "Ca2Web Boss",
            &format!("Encargo enviado a Ca2Web · {}", function.name),
            &scope,
        );
        trace.detail(
            "Ca2Web Boss",
            &format!("Encargo recibido · {}", function.name),
            &scope,
        );
        let result = self.ca2web_settings().and_then(|settings| {
            Codex::generate_delegated_script(
                self.0.browser.clone(),
                &settings,
                (origin, &function.name, &scope),
                self.0.stopping.clone(),
                &scripts::trace_activity(trace.writer()),
            )
        });
        let delegated = DelegatedBuild::from_result(
            origin,
            &function.name,
            result,
            self.0.stopping.load(Ordering::Acquire),
        );
        let status = match (&delegated.bundle, delegated.check.status) {
            (Some(_), _) => TraceStatus::Completed,
            (None, CheckStatus::Blocked) => TraceStatus::Blocked,
            (None, CheckStatus::Interrupted) => TraceStatus::Interrupted,
            (None, _) => TraceStatus::Failed,
        };
        trace.detail("Ca2Web", "Motivo del resultado", &delegated.check.detail);
        trace.finish(status, delegated.label());
        delegated
    }

    fn persist_boss(&self, id: &str, result: BossResult, job: Option<i64>) -> Result<Value> {
        self.check()?;
        self.0.store.0.with_connection(|c| {
            let tx = c.transaction()?;
            let (status, key, revision) = match &result.bundle {
                Some(bundle) => {
                    let (key, revision) =
                        scripts::save(&tx, bundle, None, 0, Some(&result.generation))?;
                    ("saved", Some(key), Some(revision))
                }
                None if result.status == "build_failed" => ("failed", None, None),
                None => ("blocked", None, None),
            };
            if let Some(job) = job {
                let final_status = if result.status == "partial" {
                    "partial"
                } else {
                    status
                };
                finish_job(
                    &tx,
                    job,
                    final_status,
                    &result.detail,
                    Some(&result.generation),
                )?;
            }
            tx.commit()?;
            Ok(
                json!({"status":status,"plugin_id":id,"key":key,"revision":revision,
                "bundle":result.bundle,"generation":result.generation}),
            )
        })
    }

    fn validate_boss_assignment(&self, source: &BossAssignment) -> Result<()> {
        let check = self
            .0
            .boss_check
            .lock()
            .map_err(|_| "Validador de Ca2Web Boss inválido")?
            .clone()
            .ok_or("Ca2Web Boss no está conectado a Encargos")?;
        check(source)
    }
}

struct BossResult {
    bundle: Option<Bundle>,
    checks: Vec<Value>,
    status: &'static str,
    detail: String,
    generation: Value,
}

struct DelegatedBuild {
    bundle: Option<Bundle>,
    check: Check,
    metadata: Value,
}

impl DelegatedBuild {
    fn from_result(
        origin: &str,
        name: &str,
        result: Result<(Option<Bundle>, Value)>,
        stopping: bool,
    ) -> Self {
        let (bundle, check, metadata) = match result {
            Ok((bundle, mut metadata)) => {
                let mut check: Check = serde_json::from_value(metadata["check"].take())
                    .unwrap_or_else(|_| Check {
                        status: CheckStatus::BuildFailed,
                        detail: "Ca2Web no devolvió un resultado de construcción válido.".into(),
                    });
                let valid = bundle.as_ref().is_none_or(|candidate| {
                    candidate.origin == origin
                        && candidate.functions.len() == 1
                        && candidate.functions[0].name == name
                });
                if !valid {
                    check = Check {
                        status: CheckStatus::BuildFailed,
                        detail: "Ca2Web entregó una rutina con otro nombre, origen o número de funciones.".into(),
                    };
                }
                (bundle.filter(|_| valid), check, metadata)
            }
            Err(error) => {
                let status = if stopping {
                    CheckStatus::Interrupted
                } else if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::TimedOut)
                {
                    CheckStatus::TimedOut
                } else {
                    CheckStatus::BuildFailed
                };
                (
                    None,
                    Check {
                        status,
                        detail: error.to_string(),
                    },
                    Value::Null,
                )
            }
        };
        Self {
            bundle,
            check,
            metadata,
        }
    }

    fn label(&self) -> &'static str {
        match (&self.bundle, self.check.status) {
            (Some(_), _) => "Candidata entregada",
            (None, CheckStatus::Blocked) => "Bloqueada",
            (None, CheckStatus::TimedOut) => "Tiempo agotado",
            (None, CheckStatus::Interrupted) => "Interrumpida",
            (None, _) => "Error de construcción",
        }
    }
}

fn merge_plan(id: &str, plan: &BossPlan, built: Vec<DelegatedBuild>) -> BossResult {
    let mut manifest = None;
    let mut routines: Vec<Routine> = Vec::new();
    let mut checks = Vec::new();
    let mut verified = 0;
    let mut failed = false;
    for (spec, child) in plan.functions.iter().zip(built) {
        let included = child.bundle.is_some();
        if let Some(mut bundle) = child.bundle {
            verified += usize::from(child.check.status == CheckStatus::Match);
            routines.push(bundle.functions.remove(0));
            manifest.get_or_insert(bundle);
        } else {
            failed |= child.check.status != CheckStatus::Blocked;
        }
        checks.push(json!({"name":spec.name,"included":included,"check":child.check,
            "model":child.metadata["model"],"duration_ms":child.metadata["duration_ms"],"trials":child.metadata["trials"]}));
    }
    let included = routines.len();
    let total = plan.functions.len();
    let status = if included == 0 && failed {
        "build_failed"
    } else if included == 0 {
        "blocked"
    } else if included < total {
        "partial"
    } else if verified == total {
        "match"
    } else {
        "inconclusive"
    };
    let detail = format!(
        "{included} de {total} funciones incluidas. {verified} con comprobación que coincide con el análisis."
    );
    let bundle = manifest.map(|mut bundle| {
        bundle.id = id.to_owned();
        bundle.description = plan.summary.clone();
        bundle.functions = routines;
        bundle
    });
    BossResult {
        bundle,
        checks,
        status,
        detail,
        generation: Value::Null,
    }
}

fn finish_job(
    c: &SqliteConnection,
    job: i64,
    status: &str,
    detail: &str,
    generation: Option<&Value>,
) -> Result<()> {
    let changed = c.execute(
        "UPDATE plugin_boss_jobs SET status=?2,detail=?3,generation=?4 WHERE id=?1 AND status='running'",
        params![job, status, detail, generation.map(serde_json::to_string).transpose()?],
    )?;
    if changed != 1 {
        return Err("El trabajo de Ca2Web Boss cambió".into());
    }
    Ok(())
}

pub(crate) fn worker(controller: Controller, wake: std::sync::mpsc::Receiver<()>) {
    while wake.recv().is_ok() {
        while !controller.0.stopping.load(Ordering::Acquire) {
            // Un aviso de arranque o duplicado no debe bloquear una creación manual.
            // La reserva atómica se mantiene después de obtener la exclusión.
            let pending = controller.0.store.0.with_connection(|c| {
                Ok(c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM plugin_boss_jobs WHERE status='queued')",
                    [],
                    |row| row.get::<_, bool>(0),
                )?)
            });
            if !matches!(pending, Ok(true)) {
                break;
            }
            let Ok(_execution) = controller.0.script_execution.lock() else {
                return;
            };
            if controller.0.stopping.load(Ordering::Acquire) {
                return;
            }
            let claimed = controller.0.store.0.with_connection(|c| {
                let mut query = c.prepare(
                    "UPDATE plugin_boss_jobs SET status='running' WHERE id=(
                         SELECT id FROM plugin_boss_jobs WHERE status='queued' ORDER BY id LIMIT 1
                     ) RETURNING id,assignment_id,instance_id,revision,source,origin,objective,plugin_id"
                )?;
                let mut rows = query.query([])?;
                let Some(row) = rows.next()? else { return Ok(None); };
                Ok(Some((row.get::<_,i64>(0)?, BossAssignment {
                    assignment_id:row.get(1)?,instance_id:row.get(2)?,revision:row.get(3)?,
                    source:row.get(4)?,origin:row.get(5)?,objective:row.get(6)?,
                },row.get::<_,String>(7)?)))
            });
            let Ok(Some((job, source, plugin))) = claimed else {
                break;
            };
            let outcome = (|| {
                controller.validate_boss_assignment(&source)?;
                let result =
                    controller.build_with_boss(&plugin, &source.objective, Some(&source))?;
                controller.validate_boss_assignment(&source)?;
                controller.persist_boss(&plugin, result, Some(job))
            })();
            if outcome.is_err() {
                let (status, detail) = if controller.0.stopping.load(Ordering::Acquire) {
                    ("interrupted", "La construcción se interrumpió.")
                } else if controller.validate_boss_assignment(&source).is_err() {
                    (
                        "blocked",
                        "El Encargo cambió, ya no autoriza esa fuente o está pausado.",
                    )
                } else {
                    (
                        "failed",
                        "No se completó la construcción. Consulta las trazas de Ca2Web Boss.",
                    )
                };
                let _ = controller
                    .0
                    .store
                    .0
                    .with_connection(|c| finish_job(c, job, status, detail, None));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn candidate(name: &str) -> Bundle {
        Bundle {
            format: routines::FORMAT.into(),
            id: "demo".into(),
            name: "Recordatorios".into(),
            description: "Consulta".into(),
            origin: "https://example.test".into(),
            functions: vec![Routine {
                name: name.into(),
                description: "Consulta".into(),
                parameters: json!({}),
                source: "return [];".into(),
            }],
        }
    }
    #[test]
    fn merges_only_the_expected_functions_and_retains_incomplete_checks() {
        let plan = BossPlan {
            status: gennie_ca2web::Status::Ready,
            summary: "Recordatorios".into(),
            origin: Some("https://example.test".into()),
            functions: vec![
                DelegatedFunction {
                    name: "listar".into(),
                    objective: "Lista".into(),
                },
                DelegatedFunction {
                    name: "buscar".into(),
                    objective: "Busca".into(),
                },
            ],
        };
        let reported =
            |name, result| DelegatedBuild::from_result("https://example.test", name, result, false);
        let result = merge_plan(
            "demo",
            &plan,
            vec![
                reported(
                    "listar",
                    Ok((
                        Some(candidate("listar")),
                        json!({"check":{"status":"match", "detail":"Coincide"},"trials":[{"id":1,"status":"mismatch","selected":false},{"id":2,"status":"match","selected":true}]}),
                    )),
                ),
                reported(
                    "buscar",
                    Ok((
                        Some(candidate("editar")),
                        json!({"check":{"status":"match","detail":"Coincide"}}),
                    )),
                ),
            ],
        );
        assert_eq!(result.status, "partial");
        assert_eq!(result.bundle.unwrap().functions[0].name, "listar");
        assert_eq!(result.checks[0]["trials"][1]["selected"], true);
        assert_eq!(result.checks[1]["included"], false);
        assert_eq!(result.checks[1]["check"]["status"], "build_failed");
        let failed = merge_plan(
            "demo",
            &plan,
            vec![
                reported(
                    "listar",
                    Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "Codex superó el límite de 5 minutos",
                    )
                    .into()),
                ),
                reported(
                    "buscar",
                    Ok((
                        None,
                        json!({"check":{"status":"blocked","detail":"No se confirmó la vista"}}),
                    )),
                ),
            ],
        );
        assert_eq!(failed.status, "build_failed");
        assert_eq!(failed.checks[0]["check"]["status"], "timed_out");
        assert_eq!(failed.checks[1]["check"]["status"], "blocked");
        assert_eq!(
            failed.checks[1]["check"]["detail"],
            "No se confirmó la vista"
        );
        assert!(failed.bundle.is_none());
    }
}
