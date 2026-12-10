use super::*;
use gennie_llm::codex::builder::BuilderSession;
use gennie_mcp::{Registry, Server};
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

#[derive(Debug)]
struct TurnBudgetExhausted;
impl std::fmt::Display for TurnBudgetExhausted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Se agotó solo el presupuesto de herramientas de este turno. Termina el turno; el host continuará con presupuesto nuevo.")
    }
}
impl std::error::Error for TurnBudgetExhausted {}

pub(crate) fn run(controller: Controller) {
    controller.notify();
    let mut next_reconciliation = Instant::now();
    while !controller.0.stopping.load(Ordering::Acquire) {
        if Instant::now() >= next_reconciliation {
            next_reconciliation = Instant::now() + Duration::from_secs(5);
            if controller.permitted().is_ok() {
                let _ = reconcile_reviewed_builds(&controller);
            }
            let source = controller.0.assignments.lock().ok().and_then(|s| s.clone());
            if let Some(source) = source
                && let Ok((assignments, Some(chat))) = source()
            {
                let pending = reconcile_pending(&controller, assignments, |assignment| {
                    controller
                        .prepare_assignment_inner(assignment, Some(chat), true)
                        .map(|_| ())
                });
                if !pending && let Ok(mut source) = controller.0.assignments.lock() {
                    *source = None;
                }
            }
        }
        let next = controller.claim();
        match next {
            Ok(Some(mut job)) => {
                let result = (|| -> Result<()> {
                    if job.refresh_base {
                        let current = controller.0.browser.call(
                            json!({"method":"plugins","action":"get","plugin_id":job.plugin_id}),
                        )?;
                        let revision = current["plugin"]["revision"]
                            .as_u64()
                            .or_else(|| current["revision"].as_u64())
                            .ok_or("Revisión de plugin no disponible")?;
                        controller.0.store.set_initial_base(job.id, revision)?;
                        job = controller.0.store.get(job.id)?;
                    }
                    build(&controller, &job)
                })();
                if controller
                    .0
                    .store
                    .has_uncertain_messages(job.id)
                    .unwrap_or(true)
                {
                    let _ = controller.0.store.finish_messages(job.id, false);
                    if controller
                        .0
                        .store
                        .get(job.id)
                        .is_ok_and(|j| j.state == "running")
                    {
                        let _ = controller.transition(job.id, "interrupted", "No pude confirmar la recepción de tu instrucción. Conservé el trabajo sin reenviarla; revisa el estado antes de continuar.");
                    }
                }
                controller
                    .0
                    .feedback_inflight
                    .store(false, Ordering::Release);
                if let Err(error) = result
                    && controller
                        .0
                        .store
                        .get(job.id)
                        .is_ok_and(|j| j.state == "running")
                {
                    if error.is::<gennie_browser::BusyError>() {
                        let _ = controller.0.store.schedule_browser_retry(job.id);
                    } else {
                        let _ = controller.transition(
                            job.id,
                            "interrupted",
                            interruption_message(error.as_ref()),
                        );
                    }
                }
                if let Ok(mut active) = controller.0.active.lock() {
                    active.take();
                }
                controller.notify();
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(_) => std::thread::sleep(Duration::from_millis(500)),
        }
        if controller
            .0
            .delivery_error
            .lock()
            .is_ok_and(|e| e.is_some())
        {
            controller.notify();
        }
    }
    let _ = controller.0.store.recover();
    controller.notify();
}
fn interruption_message(error: &(dyn std::error::Error + 'static)) -> &'static str {
    // Solo causas locales conocidas; no publicar mensajes libres del proveedor o herramientas.
    match error.to_string().as_str() {
        "Mensaje del proveedor demasiado grande" => {
            "No pude continuar porque Codex devolvió un mensaje mayor que el admitido por Gennie. El candidato se conserva; este error no demuestra un problema de acceso a tu cuenta."
        }
        "El objetivo guardado del constructor no coincide con este trabajo" => {
            "El objetivo guardado en el hilo técnico no coincide con el trabajo. Conservé el candidato y detuve la reanudación para no construir con otro objetivo."
        }
        _ => {
            "La construcción se interrumpió por un fallo técnico. El candidato se conserva; puedes volver a continuar. No se ha comprobado que sea un problema de acceso a Codex."
        }
    }
}
pub(crate) fn reconcile_pending(
    controller: &Controller,
    assignments: Vec<Value>,
    mut prepare: impl FnMut(&Value) -> Result<()>,
) -> bool {
    let mut pending = false;
    for assignment in assignments {
        if controller.0.stopping.load(Ordering::Acquire) {
            break;
        }
        if assignment["document"]["status"] != "active" {
            continue;
        }
        if controller
            .assignment_sources(&assignment)
            .is_ok_and(|sources| sources.iter().any(|s| s["status"] == "not_investigated"))
        {
            pending = true;
            let _ = prepare(&assignment);
        }
    }
    pending
}
struct TaskPage {
    browser: gennie_browser::Controller,
    id: String,
    generation: u64,
}
impl Drop for TaskPage {
    fn drop(&mut self) {
        let _ = self
            .browser
            .close_owned_task_page(&self.id, self.generation);
    }
}
fn copy_retry_candidate(
    job: &Job,
    source_id: i64,
    mut call: impl FnMut(Value) -> Result<Value>,
) -> Result<bool> {
    let source = call(
        json!({"method":"candidate","action":"get","candidate_id":format!("job_{source_id}"),"plugin_id":job.plugin_id}),
    )?;
    let Some(manifest) = source["plugin"]["manifest"].as_object() else {
        return Ok(false);
    };
    if manifest.get("id") != Some(&json!(job.plugin_id))
        || manifest.get("origin") != Some(&json!(job.origin))
    {
        return Err("El candidato anterior no corresponde al plugin o al origen".into());
    }
    let result = call(
        json!({"method":"candidate","action":"save","candidate_id":format!("job_{}",job.id),"manifest":manifest,"expected_revision":0}),
    )?;
    if result["status"] != "saved" {
        return Err("No se pudo copiar el candidato anterior".into());
    }
    Ok(true)
}

fn report_block(
    store: &store::Store,
    job_id: i64,
    args: &Value,
    strategy: &mut strategy::BuildStrategy,
    turn_budget_exhausted: bool,
) -> Result<Value> {
    if store.get(job_id)?.state != "running" {
        return Err("El trabajo no está en ejecución".into());
    }
    if args["state"] == "waiting_user"
        && !matches!(
            args["blocker"]["kind"].as_str(),
            Some("user_action_required" | "permission_required")
        )
    {
        return Ok(
            json!({"status":"continue","instruction":"La espera necesita una intervención humana concreta: acceso, permiso o decisión del usuario. El trabajo técnico pendiente debe continuar."}),
        );
    }
    match strategy.assess(&args["blocker"], turn_budget_exhausted) {
        strategy::BlockDecision::Continue(instruction) => {
            Ok(json!({"status":"continue","instruction":instruction}))
        }
        strategy::BlockDecision::Review => {
            // No publicar como bloqueo una propuesta que todavía se está revisando.
            Ok(
                json!({"status":"review_required","instruction":"No se ha detenido el trabajo. Termina este turno para que el host abra una revisión con presupuesto nuevo. Reconsidera el impedimento, haz una comprobación nueva y continúa si queda una alternativa viable."}),
            )
        }
        strategy::BlockDecision::Stop => {
            let state = if args["state"] == "waiting_user" {
                "waiting_user"
            } else {
                "blocked"
            };
            store.transition_with_route(
                job_id,
                state,
                args["message"].as_str().ok_or("Falta el avance")?,
                args["recommended_route"].as_str(),
            )?;
            Ok(json!({"status":"recorded","job_id":job_id}))
        }
    }
}
fn tool_transport_available(store: &store::Store, job_id: i64, server: &Server) -> Result<bool> {
    if server.has_clients() {
        return Ok(true);
    }
    store.schedule_tool_retry(job_id)?;
    Ok(false)
}
#[derive(Default)]
struct IdleTurns(u8);
#[derive(Default)]
struct RepeatedFailures {
    last: Option<u64>,
    count: u8,
}
impl RepeatedFailures {
    fn record(&mut self, name: &str, args: &Value, category: Option<&str>) -> bool {
        let Some(category) = category else {
            self.last = None;
            self.count = 0;
            return false;
        };
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        name.hash(&mut hash);
        args.to_string().hash(&mut hash);
        category.hash(&mut hash);
        let key = hash.finish();
        self.count = if self.last == Some(key) {
            self.count.saturating_add(1)
        } else {
            1
        };
        self.last = Some(key);
        self.count >= 3
    }
}
impl IdleTurns {
    fn recover(&mut self, store: &store::Store, job_id: i64, calls: u64) -> Result<bool> {
        self.0 = if calls == 0 {
            self.0.saturating_add(1)
        } else {
            0
        };
        if self.0 < 3 {
            return Ok(false);
        }
        store.schedule_idle_retry(job_id)
    }
}
fn build(controller: &Controller, job: &Job) -> Result<()> {
    let control = BuilderControl::with_credentials(controller.0.credentials.clone());
    *controller
        .0
        .active
        .lock()
        .map_err(|_| "Constructor inválido")? = Some((job.id, control.clone()));
    if controller.0.store.get(job.id)?.state != "running" {
        return Ok(());
    }
    let settings = controller.permitted()?;
    if controller.0.store.checkpoint(job.id)?.is_none() {
        controller.0.store.save_checkpoint(
            job.id,
            "Iniciar la exploración y guardar el candidato antes de verificar.",
        )?;
    }
    controller
        .0
        .browser
        .recover_deleted_web_attempts(&job.plugin_id)?;
    controller.0.store.report(job.id,"Estoy explorando la web y preparando funciones reutilizables; conservaré la versión publicada hasta verificar el candidato.")?;
    controller.notify();
    let candidate_id = format!("job_{}", job.id);
    let page = controller
        .0
        .browser
        .automate(json!({"method":"task_page","action":"create","visible":true,
            "candidate_id":candidate_id,"plugin_id":job.plugin_id,"debug_scope":build_debug_scope(controller, job)}))?;
    let task = TaskPage {
        browser: controller.0.browser.clone(),
        id: page["page_id"]
            .as_str()
            .ok_or("No se pudo crear la pestaña de trabajo")?
            .into(),
        generation: page["session_generation"]
            .as_u64()
            .ok_or("Falta la sesión de la pestaña de trabajo")?,
    };
    let candidate=controller.0.browser.automate(json!({"method":"candidate","action":"get","plugin_id":job.plugin_id,"candidate_id":candidate_id}))?;
    if candidate["plugin"].is_null() && job.base_revision > 0 {
        let published = controller
            .0
            .browser
            .call(json!({"method":"plugins","action":"get","plugin_id":job.plugin_id}))?;
        if published["plugin"].is_object() {
            if published["plugin"]["revision"] != job.base_revision {
                return controller.transition(
                    job.id,
                    "interrupted",
                    "El plugin cambió antes de empezar; conservé la nueva versión.",
                );
            }
            if job.retry_of.is_none() {
                controller.0.browser.automate(json!({"method":"candidate","action":"save","candidate_id":candidate_id,"manifest":published["plugin"]["manifest"],"expected_revision":0}))?;
            }
        } else if published["revision"] != job.base_revision {
            return controller.transition(job.id,"interrupted","La identidad del plugin cambió antes de empezar. Conservé el candidato sin recrear una versión eliminada.");
        }
    }
    if candidate["plugin"].is_null()
        && let Some(source_id) = job.retry_of
    {
        if copy_retry_candidate(job, source_id, |request| {
            controller.0.browser.automate(request)
        })? {
            controller.0.store.report(job.id, "Retomé el candidato anterior; volveré a comprobar sus funciones antes de publicar cualquier cambio.")?;
        } else {
            controller.0.store.report(
                job.id,
                "El trabajo anterior no tenía un candidato guardado; investigaré desde el inicio.",
            )?;
        }
        controller.notify();
    }

    let calls = Arc::new(AtomicU64::new(0));
    let ready = Arc::new(AtomicBool::new(false));
    let strategy = Arc::new(Mutex::new(strategy::BuildStrategy::default()));
    let mut registry = Registry::default();
    registry.register(scoped_tools(
        controller,
        job,
        &task.id,
        calls.clone(),
        ready.clone(),
        strategy.clone(),
    ))?;
    let mut server = Server::start(registry, &controller.0.helper)?;
    let base = controller.0.root.join(&candidate_id);
    let mut session: Option<BuilderSession> = None;
    let mut idle_turns = IdleTurns::default();
    let mut busy_reported = false;
    let mut publication_feedback = Value::Null;
    let mut review_cache = std::collections::HashMap::new();
    loop {
        let current = controller.0.store.get(job.id)?;
        if current.state != "running" || controller.0.stopping.load(Ordering::Acquire) {
            break;
        }
        if session.is_some() && !tool_transport_available(&controller.0.store, job.id, &server)? {
            controller.notify();
            break;
        }
        if controller.0.browser.is_busy() {
            if !busy_reported {
                controller.0.store.report(job.id, "El navegador está ocupado con otra operación. Esperaré a que termine para continuar sin interrumpirla.")?;
                controller.notify();
                busy_reported = true;
            }
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        if busy_reported {
            controller.0.store.report(
                job.id,
                "El navegador vuelve a estar disponible; continuaré la construcción.",
            )?;
            controller.notify();
            busy_reported = false;
        }
        if !controller.0.store.begin_attempt(job.id)? {
            break;
        }
        controller.permitted()?;
        calls.store(0, Ordering::Release);
        ready.store(false, Ordering::Release);
        strategy
            .lock()
            .map_err(|_| "Estrategia de construcción inválida")?
            .begin_turn();
        if session.is_none() {
            match BuilderSession::connect(
                base.clone(),
                &settings,
                server.launch(),
                format!(
                    "{}\n\n{}",
                    settings.agent_instructions(),
                    include_str!("workflow-instructions.md")
                ),
                current.thread_id.clone(),
                control.clone(),
            ) {
                Ok(mut connected) => {
                    controller
                        .0
                        .store
                        .account(job.id, 0, Some(connected.thread_id()))?;
                    let goal = format!(
                        "Prepara y verifica una integración web para este objetivo autorizado: {}. Solo declara completo el objetivo cuando la cobertura esté comprobada; conserva los permisos y comunica bloqueos reales.",
                        current.objective
                    );
                    if let Err(error) = connected.set_goal(&goal) {
                        if gennie_llm::codex::builder::is_retryable(error.as_ref()) {
                            controller.0.store.schedule_provider_retry(job.id)?;
                            controller.notify();
                            break;
                        }
                        return Err(error);
                    }
                    session = Some(connected);
                }
                Err(error) => {
                    if gennie_llm::codex::builder::is_retryable(error.as_ref()) {
                        controller.0.store.schedule_provider_retry(job.id)?;
                        controller.notify();
                        break;
                    }
                    return Err(error);
                }
            }
        }
        let instruction = if current.attempts > 0 {
            "Retoma el candidato y el registro de lo probado: qué aprendiste, qué sigue pendiente y qué experimento útil ejecutarás ahora. Contrasta las conclusiones anteriores con la petición; no las conviertas en requisitos nuevos. Tras una interrupción, comprueba los efectos antes de actuar y no repitas escrituras inciertas. Aplica el ciclo de recuperación y el criterio de finalización de tus instrucciones."
        } else {
            "Contrasta la petición, el resultado acordado y los hallazgos previos; elige la primera incertidumbre útil y ejecuta el ciclo de implementación y comprobación desde el candidato guardado."
        };
        let mut review = strategy
            .lock()
            .map_err(|_| "Estrategia de construcción inválida")?
            .review_context();
        if let Some(key) = review
            .pointer("/proposed_blocker/capability")
            .and_then(Value::as_str)
            .map(str::to_owned)
        {
            let advice =
                review_cache.entry(key).or_insert_with(|| {
                    control.review(&settings, &json!({
                    "objective": current.objective,
                    "evidence": review,
                    "checkpoint": controller.0.store.checkpoint(job.id).unwrap_or_default(),
                })).unwrap_or(Value::Null)
                });
            if advice.is_object() {
                review["independent_review"] = advice.clone();
                if advice["decision"] == "continue" {
                    let instruction = advice["next_step"].as_str().unwrap_or_default();
                    strategy
                        .lock()
                        .map_err(|_| "Estrategia de construcción inválida")?
                        .require_review_experiment(instruction);
                    review["experiment_hypothesis"] = json!("revision_independiente");
                }
            }
        }
        let checkpoint = controller.0.store.checkpoint(job.id)?;
        let messages = controller.0.store.reserve_messages(job.id)?;
        let web_status = controller
            .0
            .browser
            .web_attempts(&current.plugin_id, None)
            .ok();
        let recent_web_failures = controller
            .0
            .browser
            .recent_candidate_failures(&current.plugin_id, current.id)
            .ok();
        let prompt=json!({"plugin_id":current.plugin_id,"origin":current.origin,"objective":current.objective,"base_revision":current.base_revision,"execution_state":"running","user_corrections":messages.iter().map(|(_,message)|message).collect::<Vec<_>>(),"corrections_instruction":"Las correcciones proceden del usuario a través de su bot: incorpóralas antes de continuar; prevalecen sobre instrucciones anteriores incompatibles, sin ampliar permisos.","web_attempt_status":web_status,"recent_web_failures":recent_web_failures,"web_attempt_instruction":"Este estado viene del diario actual y prevalece sobre mensajes antiguos. Si hay intentos inciertos, no repitas ni cambies la operación afectada: el host protege las interacciones con posibles efectos. Investiga otras capacidades con observaciones independientes autorizadas; no declares listo el candidato con intentos pendientes. Solo después de agotar alternativas útiles presenta un bloqueo con evidencia y explica la intervención indispensable. Una revisión unknown ya cerrada conserva el efecto desconocido: no pidas otra revisión del mismo intento.","continuation":"El host autoriza continuar este trabajo ahora. El Goal nativo permanece paused exclusivamente para impedir turnos automáticos de Codex; no representa una pausa solicitada por el usuario. Esta petición reanuda el trabajo frente a mensajes anteriores de pausa. Consulta el candidato y la interfaz con tus herramientas y ejecuta el siguiente experimento autorizado; no respondas únicamente que el trabajo sigue pausado.","construction_scope":"Construye y verifica capacidades reutilizables. Para seguir cambios, workflow.tracking permite a Encargos guardar la primera lectura y compararla con las siguientes. La falta de historial previo del sitio o de ejemplos actuales no impide verificar la fuente del estado actual e iniciar el seguimiento autorizado. Describe los límites de la lectura y de la identidad. No declares verificadas funciones que aún falten.","publication_feedback":publication_feedback.take(),"checkpoint":checkpoint,"instruction":instruction,"stop_review":review}).to_string();
        let mut steering_disabled = !messages.is_empty();
        let mut feedback = |event| -> Result<Option<String>> {
            use gennie_llm::codex::builder::FeedbackEvent;
            match event {
                FeedbackEvent::Poll if !steering_disabled => {
                    if !controller.0.store.has_pending_messages(job.id)? {
                        return Ok(None);
                    }
                    controller
                        .0
                        .feedback_inflight
                        .store(true, Ordering::Release);
                    let notes = controller.0.store.reserve_messages(job.id);
                    if !notes.as_ref().is_ok_and(|notes| !notes.is_empty()) {
                        controller
                            .0
                            .feedback_inflight
                            .store(false, Ordering::Release);
                    }
                    let notes = notes?;
                    if notes.is_empty() {
                        return Ok(None);
                    }
                    Ok(Some(json!({"user_corrections":notes.iter().map(|(_, message)| message).collect::<Vec<_>>(),"instruction":"Incorpora las correcciones del usuario antes de continuar; prevalecen sobre instrucciones anteriores incompatibles sin ampliar permisos."}).to_string()))
                }
                FeedbackEvent::Poll => Ok(None),
                FeedbackEvent::Accepted => {
                    controller.0.store.finish_messages(job.id, true)?;
                    controller
                        .0
                        .feedback_inflight
                        .store(false, Ordering::Release);
                    Ok(None)
                }
                FeedbackEvent::Rejected => {
                    controller.0.store.return_messages(job.id)?;
                    controller
                        .0
                        .feedback_inflight
                        .store(false, Ordering::Release);
                    steering_disabled = true;
                    Ok(None)
                }
                FeedbackEvent::Uncertain => {
                    controller.0.store.finish_messages(job.id, false)?;
                    controller
                        .0
                        .feedback_inflight
                        .store(false, Ordering::Release);
                    Ok(None)
                }
            }
        };
        let turn = session
            .as_mut()
            .expect("sesión creada")
            .turn_with_feedback(&prompt, &mut feedback);
        if messages.is_empty() && controller.0.store.has_uncertain_messages(job.id)? {
            controller.transition(job.id, "interrupted", "No pude confirmar la recepción de tu instrucción. Conservé el trabajo sin reenviarla; revisa el estado antes de continuar.")?;
            break;
        }
        if !messages.is_empty() {
            controller.0.store.finish_messages(job.id, turn.is_ok())?;
            if turn.is_err() {
                controller.transition(job.id,"interrupted","No pude confirmar la recepción de tu instrucción. Conservé el trabajo sin reenviarla; revisa el estado antes de continuar.")?;
                break;
            }
        }
        let after_turn = controller.0.store.get(job.id)?;
        if after_turn.state == "waiting_user"
            && controller.0.store.has_unconsumed_messages(job.id)?
            && !controller.0.store.has_uncertain_messages(job.id)?
        {
            controller.transition(
                job.id,
                "queued",
                "La respuesta está guardada y el trabajo se retomará.",
            )?;
            break;
        }
        if after_turn.state != "running" || controller.0.stopping.load(Ordering::Acquire) {
            break;
        }
        if !tool_transport_available(&controller.0.store, job.id, &server)? {
            controller.notify();
            break;
        }
        if let Err(error) = turn {
            if gennie_llm::codex::builder::is_retryable(error.as_ref()) {
                controller.0.store.schedule_provider_retry(job.id)?;
                controller.notify();
                break;
            }
            return Err(error);
        }
        if idle_turns.recover(&controller.0.store, job.id, calls.load(Ordering::Acquire))? {
            controller.notify();
            break;
        }
        if ready.load(Ordering::Acquire) {
            let _guard = controller
                .0
                .commit
                .lock()
                .map_err(|_| "Estado de promoción inválido")?;
            if controller.0.store.get(job.id)?.state != "running" {
                break;
            }
            if controller.0.store.has_unconsumed_messages(job.id)? {
                continue;
            }
            let result=controller.0.browser.automate(json!({"method":"plugins","action":"promote","plugin_id":job.plugin_id,"candidate_id":candidate_id,"expected_revision":job.base_revision}))?;
            if result["status"] == "promoted" {
                controller.transition(job.id,"completed","El plugin quedó disponible: se verificaron las funciones nuevas o modificadas y se conservaron las ya publicadas sin cambios.")?;
                break;
            }
            if result["status"] == "revision_conflict" {
                controller.transition(job.id,"interrupted","El plugin cambió durante la construcción. Conservé el candidato sin sobrescribir la nueva revisión.")?;
                break;
            }
            publication_feedback = json!({"status":result["status"],"instruction":"La promoción fue rechazada y el trabajo continúa. Consulta el candidato y el diario, corrige la causa indicada y verifica las funciones pendientes antes de volver a informar ready. No repitas operaciones inciertas."});
        }
    }
    if let Some(session) = session.as_mut() {
        let state = controller.0.store.get(job.id)?.state;
        let status = if state == "completed" {
            "complete"
        } else {
            "paused"
        };
        let _ = session.set_goal_status(status);
    }
    drop(session);
    server.stop()?;
    Ok(())
}

fn candidate_readiness(candidate: &Value) -> Value {
    let plugin = &candidate["plugin"];
    let Some(functions) = plugin["manifest"]["functions"].as_array() else {
        return json!({"status":"candidate_not_found","instruction":"Guarda y verifica el candidato antes de solicitar la publicación."});
    };
    let unverified: Vec<_> = functions
        .iter()
        .filter(|function| {
            plugin["verified"][function["name"].as_str().unwrap_or("")]["revision"]
                != plugin["revision"]
        })
        .map(|function| function["name"].clone())
        .collect();
    let legacy: Vec<_> = functions
        .iter()
        .filter(|function| function["transport"] == "program")
        .map(|function| function["name"].clone())
        .collect();
    let status = if !legacy.is_empty() {
        "migration_required"
    } else if !unverified.is_empty() {
        "verification_required"
    } else {
        "ready_for_promotion"
    };
    json!({"status":status,"candidate_revision":plugin["revision"],"unverified_functions":unverified,
        "legacy_functions":legacy,"instruction":"Usa el contrato técnico actual de las herramientas. Migra las funciones program a transportes controlados. Verifica las funciones indicadas dentro de la autorización; ready_for_promotion solo acredita las verificaciones, la cobertura del objetivo debe comprobarse por separado."})
}
pub(super) fn web_failure_description(attempt: &Value) -> String {
    let detail = &attempt["failure_detail"];
    let explanation = match (
        attempt["failure_code"].as_str(),
        attempt["failure_phase"].as_str(),
        detail["cause"].as_str(),
    ) {
        (_, _, Some("browser_response_timeout")) => {
            "Gennie agotó el plazo para recibir la respuesta del navegador."
        }
        (Some("timeout"), Some("read"), _) => {
            "La prueba agotó el tiempo de espera durante una lectura."
        }
        (Some("timeout"), _, _) | (_, _, Some("timeout")) => "La prueba agotó el tiempo de espera.",
        (_, _, Some("target_ambiguous")) => "La receta encontró más de un control que coincidía.",
        (_, _, Some("target_missing")) => "La receta no encontró el control esperado.",
        (_, _, Some("authentication_required")) => "El sitio pidió iniciar sesión.",
        (_, _, Some("access_denied")) => "El sitio denegó el acceso.",
        (_, _, Some("redirect_blocked")) => "La navegación salió del origen permitido.",
        (_, _, Some("site_changed")) => "La vista no devolvió los datos esperados.",
        (Some("page_unavailable"), _, _) => {
            "La consulta no encontró una página siguiente disponible."
        }
        (Some("connection_failed"), _, _) => "La prueba perdió la conexión.",
        (Some("postcondition_failed"), _, _) => {
            "La prueba no pudo comprobar el resultado de una acción."
        }
        (Some("result_type_mismatch"), _, _) => {
            "La función devolvió un tipo distinto del declarado."
        }
        (Some("type_error" | "reference_error" | "program_error"), _, _) => {
            "La función encontró un error al ejecutarse."
        }
        _ if attempt["reason"] == "transport_error" => "El navegador no devolvió la respuesta.",
        _ if attempt["reason"] == "interrupted" => {
            "La ejecución se interrumpió antes de devolver su resultado."
        }
        _ => "No se conservó una causa específica para este intento.",
    };
    let function = attempt["tool"].as_str().unwrap_or("función desconocida");
    let mut description = format!("Función: {function}. {explanation}");
    if let Some(index) = detail["flow_step"].as_u64() {
        description.push_str(&format!(" Lectura {index} de la composición."));
    }
    if let Some(index) = detail["item_index"].as_u64() {
        description.push_str(&format!(" Elemento {index} de esa lectura."));
    }
    if let Some(index) = detail["step_index"].as_u64() {
        description.push_str(&format!(" Paso {index}."));
    }
    let stage = match (
        detail["step_stage"].as_str(),
        detail["step_action"].as_str(),
    ) {
        (Some("resolve_target"), _) => Some("Buscaba el control de la interfaz."),
        (Some("wait_condition"), _) if attempt["failure_phase"] == "verify" => {
            Some("Esperaba la confirmación del resultado.")
        }
        (Some("wait_condition" | "ready"), _)
        | (_, Some("wait" | "wait_visible" | "expect_text")) => {
            Some("Esperaba que se cumpliera una condición de la página.")
        }
        (Some("navigate"), _) | (_, Some("navigate" | "open_tab" | "follow")) => {
            Some("Estaba abriendo la página.")
        }
        (Some("search"), _) => Some("Estaba preparando la búsqueda de correo."),
        (Some("rows"), _) => Some("Esperaba las filas de conversaciones."),
        (Some("pagination"), _) => Some("Intentaba pasar a la siguiente página de conversaciones."),
        (_, Some("click")) => Some("Estaba intentando pulsar un control."),
        (Some("extract"), _) | (_, Some("read")) => Some("Estaba extrayendo datos de la vista."),
        (_, Some("fill" | "press" | "check" | "select")) => {
            Some("Estaba interactuando con un control.")
        }
        _ => None,
    };
    if let Some(stage) = stage {
        description.push(' ');
        description.push_str(stage);
    }
    if let Some(timeout) = detail["timeout_ms"].as_u64() {
        description.push_str(&format!(" Plazo del paso {timeout} ms."));
    }
    if let Some(count) = detail["blocked_since_action"].as_u64() {
        description.push_str(&format!(
            " El filtro bloqueó {count} solicitudes desde la última navegación o interacción."
        ));
    }
    let observed = match detail["actionability"].as_str() {
        Some("pointer_intercepted") => Some("Otro elemento interceptaba el clic."),
        Some("not_visible") => Some("El control estaba oculto."),
        Some("outside_viewport") => Some("El control estaba fuera de la vista."),
        Some("not_stable") => Some("El control seguía moviéndose."),
        Some("detached") => Some("El control desapareció del documento."),
        Some("not_found") => Some("Playwright esperaba un control que no encontró."),
        _ => None,
    };
    if let Some(observed) = observed {
        description.push(' ');
        description.push_str(observed);
    }
    if let Some(elapsed) = detail["elapsed_ms"].as_u64() {
        description.push_str(&format!(" Duración total de la prueba {elapsed} ms."));
    }
    if detail["screenshot_status"] == "captured" {
        description.push_str(" El navegador obtuvo una captura de la prueba.");
    }
    description
}

fn pause_for_web_review(controller: &Controller, job: &Job) -> Result<bool> {
    let attempts = controller.0.browser.web_attempts(&job.plugin_id, None)?;
    let Some(attempt) = attempts["attempts"]
        .as_array()
        .and_then(|items| items.iter().find(|attempt| attempt["state"] == "uncertain"))
    else {
        return Ok(false);
    };
    let explanation = web_failure_description(attempt);
    let summary = format!(
        "Una prueba web quedó sin resultado confirmado. {explanation} El bot puede comprobar el intento desde el chat. Si sigue sin confirmarse, puedes pedirle que continúe conservando el resultado como desconocido. La operación queda protegida contra reenvíos."
    );
    controller.transition(job.id, "waiting_user", &summary)?;
    Ok(true)
}

pub(super) fn reconcile_reviewed_builds(controller: &Controller) -> Result<bool> {
    let mut changed = false;
    for job in controller.0.store.list()?.into_iter().filter(|job| {
        job.state == "waiting_user"
            && job
                .summary
                .starts_with("Una prueba web quedó sin resultado confirmado.")
    }) {
        let _ = recover_controlled_read_timeout(controller, &job);
        changed |= controller.0.store.resume_after_web_review(job.id)?;
    }
    if changed {
        controller.notify();
    }
    Ok(changed)
}
fn recoverable_read_timeout(job: &Job, attempt: &Value, candidate: &Value) -> bool {
    if attempt["state"] != "uncertain"
        || attempt["operation"] != "verify"
        || attempt["reason"] != "reported_failure"
        || attempt["failure_code"] != "timeout"
        || attempt["failure_phase"] != "read"
        || attempt["active"] == true
        || attempt["candidate_id"] != format!("job_{}", job.id)
        || candidate["plugin"]["revision"] != attempt["source_revision"]
        || candidate["plugin"]["manifest"]["id"] != job.plugin_id
        || candidate["plugin"]["manifest"]["origin"] != job.origin
    {
        return false;
    }
    candidate["plugin"]["manifest"]["functions"]
        .as_array()
        .is_some_and(|functions| {
            functions.iter().any(|f| {
                f["name"] == attempt["tool"]
                    && matches!(f["transport"].as_str(), Some("page" | "http"))
            })
        })
}
fn recover_controlled_read_timeout(controller: &Controller, job: &Job) -> Result<Vec<i64>> {
    let pending = controller.0.browser.web_attempts(&job.plugin_id, None)?;
    let Some(rows) = pending["attempts"].as_array() else {
        return Ok(Vec::new());
    };
    let mut closed = Vec::new();
    for attempt in rows {
        if attempt["failure_code"] != "timeout"
            || attempt["failure_phase"] != "read"
            || attempt["candidate_id"] != format!("job_{}", job.id)
        {
            continue;
        }
        let candidate=controller.0.browser.call(json!({"method":"candidate","action":"get","candidate_id":format!("job_{}",job.id),"plugin_id":job.plugin_id}))?;
        if !recoverable_read_timeout(job, attempt, &candidate) {
            continue;
        }
        let id = attempt["id"].as_i64().ok_or("Falta intento web")?;
        controller.0.browser.close_unconfirmed_web(
            &job.plugin_id,
            id,
            attempt["source_revision"]
                .as_i64()
                .ok_or("Falta revisión web")?,
        )?;
        closed.push(id);
    }
    Ok(closed)
}
fn prior_candidate(
    job: &Job,
    source: &Job,
    mut fetch: impl FnMut(Value) -> Result<Value>,
) -> Result<Value> {
    if source.id >= job.id
        || source.plugin_id != job.plugin_id
        || source.origin != job.origin
        || source.trigger_conversation_id != job.trigger_conversation_id
    {
        return Err(
            "Los hallazgos anteriores deben corresponder al mismo plugin, origen y chat".into(),
        );
    }
    let mut candidate = fetch(
        json!({"method":"candidate","action":"get","candidate_id":format!("job_{}",source.id),"plugin_id":job.plugin_id}),
    )?;
    if let Some(plugin) = candidate["plugin"].as_object_mut() {
        plugin.remove("verified");
    }
    Ok(
        json!({"job_id":source.id,"candidate":candidate,"verification_current":false,"instruction":"Son hallazgos de referencia, no evidencia vigente ni autorización de efectos. Copia solo lo pertinente al candidato actual y vuelve a verificarlo dentro del objetivo y autorización actuales."}),
    )
}
fn build_debug_scope(controller: &Controller, job: &Job) -> Option<String> {
    controller
        .0
        .store
        .presentation_origin(job.id)
        .ok()
        .flatten()
        .filter(|(_, legacy)| !legacy)
        .and_then(|(origin, _)| origin.provider_thread)
        .map(|thread| format!("chat:{thread}"))
}

fn scoped_tools(
    controller: &Controller,
    job: &Job,
    page: &str,
    calls: Arc<AtomicU64>,
    ready: Arc<AtomicBool>,
    strategy: Arc<Mutex<strategy::BuildStrategy>>,
) -> Vec<gennie_mcp::ContextTool> {
    use gennie_mcp::ContextTool as Tool;
    let debug_scope = build_debug_scope(controller, job);
    let mut result = Vec::new();
    for tool in gennie_browser::tools(controller.0.browser.clone()) {
        let name = tool.definition["name"].as_str().unwrap_or("");
        if !matches!(
            name,
            "browser_snapshot"
                | "browser_screenshot"
                | "browser_navigate"
                | "browser_find"
                | "browser_read"
                | "browser_wait_for"
                | "browser_click"
                | "browser_fill"
                | "browser_press"
                | "browser_hover"
                | "browser_scroll"
                | "browser_select_option"
                | "browser_check"
                | "browser_dialog"
                | "browser_request"
                | "browser_network"
        ) {
            continue;
        }
        let controller = controller.clone();
        let job = job.clone();
        let strategy = strategy.clone();
        let page = page.to_owned();
        let debug_scope = debug_scope.clone();
        let calls = calls.clone();
        let mut definition = tool.definition;
        let name = definition["name"].as_str().unwrap().to_owned();
        if name == "browser_screenshot" {
            definition["description"] = json!(
                "Observa en cualquier momento la interfaz de la pestaña propia del constructor. Usa la imagen al explorar un flujo nuevo, comprobar un cambio visual o investigar un fallo, junto con el DOM para identificar controles. La imagen es transitoria. Para un paso anterior registrado, usa plugin_build_screenshots. Si orquestas mediante exec, emite el bloque content de type=image con image(bloque), no lo imprimas como JSON/base64. full_page y target/selector son excluyentes."
            );
        }
        if name == "browser_request" {
            definition["description"] = json!(
                "Consulta GET/HEAD con la sesión existente. En el origen delegado usa url/http_method. Para una API o servicio auxiliar documentado necesario para el mismo encargo, añade service_purpose (relación y necesidad concretas) y documentation_url (fuente pública realmente consultada). Solo HTTPS sin credenciales en URLs auxiliares; no amplía la autorización ni da acceso OAuth. No sustituye navegación ni permite consultar cuentas o servicios ajenos al encargo. Un 401/403 real se distingue de una restricción de esta herramienta."
            );
            definition["inputSchema"]["properties"]["service_purpose"] =
                json!({"type":"string","minLength":1,"maxLength":600});
            definition["inputSchema"]["properties"]["documentation_url"] =
                json!({"type":"string","minLength":1,"maxLength":4000});
        }
        let schema = definition["inputSchema"].clone();
        result.push(Tool {
            definition,
            call: Box::new(move |mut args, _context| {
                _context.check()?;
                gate(&controller, &job, &calls)?;
                gennie_browser::validate_arguments(&schema, &args)?;
                if name == "browser_screenshot"
                    && args["full_page"] == true
                    && (args.get("target").is_some() || args.get("selector").is_some())
                {
                    return Err("La captura completa no acepta target o selector".into());
                }
                validate_task_url(&name, &job.origin, &args)?;
                if let Some(object) = args.as_object_mut() {
                    object.remove("service_purpose");
                    object.remove("documentation_url");
                }
                if name == "browser_network" && args["action"] == "start" {
                    args["origin"] = json!(job.origin);
                }
                args["page_id"] = json!(page);
                args["background_scope"] = json!(true);
                args["debug_scope"] = json!(debug_scope);
                args["debug_candidate"] = json!(format!("job_{}", job.id));
                args["debug_plugin"] = json!(job.plugin_id);
                args["method"] = json!(name.strip_prefix("browser_").unwrap());
                let observation_args = args.clone();
                let result = controller
                    .0
                    .browser
                    .automate_with_context(args, _context.clone());
                if result
                    .as_ref()
                    .is_err_and(|e| e.is::<gennie_browser::ClosedPageError>())
                {
                    controller.0.store.schedule_page_retry(job.id)?;
                    controller.notify();
                }
                let busy = result
                    .as_ref()
                    .is_err_and(|e| e.is::<gennie_browser::BusyError>());
                let output = result.and_then(|mut value| {
                    if let Some(object) = value.as_object_mut() {
                        object.remove("tabs");
                    }
                    gennie_browser::tool_output(name.strip_prefix("browser_").unwrap(), value)
                });
                let observation = if busy {
                    None
                } else {
                    strategy
                        .lock()
                        .map_err(|_| "Estrategia de construcción inválida")?
                        .observe(&name, &observation_args, output.as_ref().ok())
                };
                match output {
                    Ok(mut value) => {
                        if let Some(observation) = observation {
                            let data = if value.get("__gennie_mcp_output_v1").is_some() {
                                &mut value["__gennie_mcp_output_v1"]["data"]
                            } else {
                                &mut value
                            };
                            if let Some(object) = data.as_object_mut() {
                                object.insert("build_observation".into(), observation);
                            }
                        }
                        Ok(value)
                    }
                    Err(error) => {
                        if let Some(observation) = observation {
                            return Err(format!(
                                "{error}; observación fallida {}",
                                observation["id"].as_str().unwrap_or_default()
                            )
                            .into());
                        }
                        Err(error)
                    }
                }
            }),
        });
    }
    let source = gennie_browser::tools(controller.0.browser.clone());
    for (name, original) in [
        ("plugin_candidate", "browser_plugins"),
        ("plugin_candidate_test", "browser_plugin_run"),
    ] {
        let mut definition = source
            .iter()
            .find(|t| t.definition["name"] == original)
            .unwrap()
            .definition
            .clone();
        definition["name"] = json!(name);
        definition["description"] = json!(if name == "plugin_candidate" {
            "Lee/guarda únicamente el candidato de este trabajo (action get/save). Incluye cobertura en description, capacidades en capabilities y límites en limitations. No modifica el plugin publicado; expected_revision=0 si no existe candidato. El transporte http exige una respuesta JSON y extrae con JSON Pointer; no sirve para HTML o texto sin JSON. Para una página HTML utiliza transport page con selector CSS observado y result_type string o array. Para leer la bandeja de Gmail, usa gmail_inbox (origin https://mail.google.com, path /mail/u/0/, parameters pagina entero 1..100, result_type object); busca in:inbox por defecto y pagina sin editar mensajes; puede declarar el parámetro consulta string para representar una búsqueda nativa, sin código ni selectores; un vacío requiere evidencia explícita de la vista; cada conversación indica no_leida true/false o null si no se conoce, y sus fallos no requieren revisión. Si ya hay una pestaña abierta con URL exacta y basta extraer texto, usa observe: no navega ni hace clic, y los fallos no necesitan revisión humana. Usa sequence para pasos fijos controlados. Las funciones antiguas program pueden guardarse durante la migración, pero no ejecutarse ni publicarse: sustitúyelas por transportes controlados compatibles con el objetivo; si ninguno lo cubre, explica la limitación. Comprueba el tipo real de respuesta antes de guardar y verificar."
        } else {
            "Ejecuta y verifica una función del candidato (action verify/run). Solo verify satisfactorio deja evidencia. Usa plugin_id y revisión del candidato. Usa los transportes controlados del esquema vigente; el código programable anterior no se ejecuta. Respeta las restricciones acordadas con el usuario: abrir conversaciones puede marcarlas como leídas. Si pidió conservar ese estado, usa una vía comprobada que lo preserve o informa la limitación; si autorizó la lectura normal, no impongas esa restricción adicional. La autorización de lectura no autoriza envíos ni cambios de etiquetas. authentication_required necesita acceso humano; no lo confundas con 403 o fallo de transporte."
        });
        if name == "plugin_candidate" {
            // El adaptador restringe el alcance, pero conserva el contrato técnico vivo.
            let properties = &definition["inputSchema"]["properties"]["manifest"]["properties"]["functions"]
                ["items"]["properties"];
            let details = properties
                .as_object()
                .into_iter()
                .flat_map(|properties| properties.values())
                .filter_map(|property| property["description"].as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let shared = source
                .iter()
                .find(|tool| tool.definition["name"] == original)
                .unwrap();
            definition["description"] = json!(format!(
                "{} Contrato técnico vigente (las operaciones siguen restringidas a get/save del candidato): {} {}",
                definition["description"].as_str().unwrap_or_default(),
                shared.definition["description"]
                    .as_str()
                    .unwrap_or_default(),
                details
            ));
            if job.origin == "https://www.linkedin.com" {
                definition["description"] = json!(format!(
                    "{} Para el detalle de una conversación de LinkedIn ya abierta, usa observe con la ruta e identidad observadas y el selector comprobado del panel de mensajes. La receta page con /messaging/thread/{{id}}/ y main agotó el tiempo al abrir una pestaña nueva. Si el intento figura como unknown, la lectura sobre una pestaña abierta evita repetir esa navegación. Describe el alcance comprobado: lectura de hilos abiertos. Ni el listado ni el detalle verifican el envío de respuestas.",
                    definition["description"].as_str().unwrap_or_default()
                ));
            }
            definition["description"] = json!(format!(
                "{} Para recorridos fijos usa sequence con steps declarados: navigate primero y luego click, fill, press, scroll, move o expect_text. expect_text exige un elemento único con el texto del argumento indicado; comprueba así el destinatario antes de escribir. Para confirmar un envío de texto usa postcondition con selector del mensaje propio confirmado, argument del contenido y empty_selector del editor: exige una coincidencia adicional respecto a antes de escribir y editor vacío. Usa selectores que distingan la identidad y el estado confirmado, no borradores ni texto anterior. completed sin confirmed solo cuenta pasos.",
                definition["description"].as_str().unwrap_or_default()
            ));
            definition["description"] = json!(format!(
                "{} Para el detalle de Gmail usa gmail_print: origin https://mail.google.com, path /mail/u/0/, parameters {{id:\"string\"}}, result_type object, sin code ni selectores. Para comprobar si una conversación en Recibidos es importante usa gmail_importance con el mismo origin, path y parámetros; devuelve importante y no_leida sin abrirla. Para archivar usa gmail_archive con el mismo origin, path y parámetros: selecciona por identidad sin abrir, pulsa Archivar una vez y verifica el estado de lectura. Para mover a Papelera usa gmail_trash con el mismo origin, path y parámetros. Comprueba la misma cuenta, el ID en el destino y el estado de lectura. No repitas un clic incierto ni vacíes Papelera. Solo verifica una escritura sobre la conversación autorizada; ya_archivada no prueba una acción nueva. Para comprobar paginación bastan dos páginas cuando existen; no recorras toda la bandeja durante la preparación salvo petición expresa. Una revisión unknown conserva un resultado anterior desconocido: no repitas aquel programa; sustitúyelo por una lectura controlada. quarantined_recipe significa que el host rechazó la ejecución antes de empezar, sin necesitar otra revisión del usuario.",
                definition["description"].as_str().unwrap_or_default()
            ));
            definition["description"] = json!(format!(
                "{} Investiga si la cuenta o perfil activo importa para las funciones solicitadas. Si corresponde y el servicio lo permite, implementa y verifica una función reutilizable de lectura que identifique el perfil activo mediante la interfaz oficial; documenta su identidad, evidencia y límites. No uses la posición de la cuenta ni el nombre visible como identidad estable. Si no puedes comprobarla, indícalo en limitations sin inventarla. Si no corresponde, documenta ese hecho y su motivo. No guardes credenciales, cookies ni tokens.",
                definition["description"].as_str().unwrap_or_default()
            ));
        }
        if name == "plugin_candidate_test" {
            definition["inputSchema"]["properties"]["screenshot"] = json!({
                "type":"string","enum":["on_failure","on_result","off"],"default":"on_failure",
                "description":"Por defecto la prueba devuelve una captura transitoria solo al fallar si hay una vista disponible. on_result permite verla también después de un éxito. off desactiva la captura de esta llamada. La imagen procede de la última pestaña propia de la prueba antes de cerrarla."
            });
        }
        let schema = definition["inputSchema"].clone();
        let controller = controller.clone();
        let job = job.clone();
        let calls = calls.clone();
        let strategy = strategy.clone();
        let candidate_ready = ready.clone();
        let debug_scope = debug_scope.clone();
        result.push(Tool{definition,call:Box::new(move|mut args, context|{
            context.check()?;
            gate(&controller,&job,&calls)?;
            gennie_browser::validate_arguments(&schema,&args)?;
            let settings = controller.permitted()?;
            if name == "plugin_candidate_test" && (!settings.read_files || !settings.write_files) {
                let candidate = controller.0.browser.call_with_context(json!({"method":"candidate","action":"get","candidate_id":format!("job_{}",job.id),"plugin_id":job.plugin_id}),context.clone())?;
                candidate_permissions(&settings, &candidate["plugin"]["manifest"])?;
            }
            if name=="plugin_candidate" {
                if args["action"] == "save" { candidate_permissions(&settings, &args["manifest"])?; }
                if !matches!(args["action"].as_str(),Some("get"|"save")){return Err("Solo se permite leer/guardar el candidato".into());}
                if args["action"]=="save" && (args["manifest"]["id"]!=job.plugin_id||args["manifest"]["origin"]!=job.origin){return Err("El candidato debe conservar plugin_id y origin del trabajo".into());}
            }
            args["method"]=json!("candidate");args["candidate_id"]=json!(format!("job_{}",job.id));args["plugin_id"]=json!(job.plugin_id);
            args["debug_scope"]=json!(debug_scope);
            let saving = name == "plugin_candidate" && args["action"] == "save";
            let mut response=controller.0.browser.automate_with_context(args,context.clone())?;
            if response["review_required"] == true {
                let id=response["web_attempt_id"].as_i64();
                let recovered=recover_controlled_read_timeout(&controller,&job).unwrap_or_default();
                if id.is_some_and(|id| recovered.contains(&id)) {
                    response["review_required"]=json!(false);
                    response["attempt"]["state"]=json!("completed");
                    response["attempt"]["resolution"]=json!("unknown");
                    response["instruction"]=json!("La consulta agotó el tiempo y su resultado queda desconocido. El bloqueo histórico quedó cerrado. Diagnostica y corrige la lectura mediante los transportes controlados antes de verificarla otra vez; esta prueba no acredita contenido ni éxito.");
                } else {
                    response["instruction"] = json!("El resultado anterior sigue incierto y la función afectada permanece bloqueada. Investiga primero las capacidades independientes mediante observaciones controladas; no repitas la operación ni uses navegación, clics o consultas para sortear el bloqueo. Si después de agotar las alternativas aún necesitas una decisión humana, informa un bloqueo con la evidencia disponible.");
                }
            }
            if saving && response["status"] == "saved" {
                strategy.lock().map_err(|_| "Estrategia de construcción inválida")?.candidate_changed();
                candidate_ready.store(false, Ordering::Release);
            }
            if response["status"]=="authentication_required" {
                response["instruction"] = json!("Esta vía necesita acceso, pero no pausa por sí sola la construcción. Comprueba si la interfaz oficial existente ofrece otra vía autorizada. Si el acceso del usuario es indispensable para el objetivo, propone waiting_user con la evidencia observada y la instrucción de abrir Gennie Web, iniciar sesión y continuar desde el mismo mensaje. No pidas credenciales ni confundas OAuth de una API opcional con acceso a la interfaz.");
            }
            if name=="plugin_candidate_test" && response["image"].is_object() {
                return gennie_browser::tool_output("screenshot", response);
            }
            Ok(response)
        })});
    }
    let visual_controller = controller.clone();
    let visual_job = job.clone();
    let visual_calls = calls.clone();
    let visual_schema = json!({"type":"object","properties":{
        "action":{"type":"string","enum":["list","view"]},
        "id":{"type":"string","minLength":50,"maxLength":50},
        "attempt_id":{"type":"integer","minimum":1},
        "failures":{"type":"boolean"}
    },"required":["action"],"additionalProperties":false});
    result.push(Tool {
        definition: json!({"name":"plugin_build_screenshots","description":"Consulta capturas guardadas de tu propia construcción cuando estés explorando, verificando o diagnosticando. action=list devuelve pasos recientes y el ID de cada captura, con filtros opcionales attempt_id y failures. action=view devuelve los píxeles como imagen MCP de un ID obtenido en list. Los fallos de recetas guardan evidencia aunque la traza continua esté apagada. previous_image indica que la captura procede de un paso anterior. Para la vista actual usa browser_screenshot. Esta herramienta no navega ni repite acciones. Si orquestas mediante exec, emite content de type=image con image(bloque).","inputSchema":visual_schema,"annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":false}}),
        call: Box::new(move |args, context| {
            use base64::{Engine as _, engine::general_purpose::STANDARD};
            context.check()?;
            gate(&visual_controller, &visual_job, &visual_calls)?;
            gennie_browser::validate_arguments(&visual_schema, &args)?;
            let browser = &visual_controller.0.browser;
            let mut steps = browser.debug_steps(
                None,
                args["failures"] == true,
                Some(&visual_job.plugin_id),
                Some(visual_job.id),
            )?;
            if let Some(attempt) = args["attempt_id"].as_i64() {
                steps.retain(|step| step["attempt"] == attempt);
            }
            if args["action"] == "list" {
                steps.truncate(20);
                return Ok(json!({"status":"ready","steps":steps}));
            }
            let id = args["id"].as_str().ok_or("Falta el identificador de captura")?;
            let Some(step) = steps.into_iter().find(|step| step["id"] == id) else {
                return Ok(json!({"status":"step_not_found"}));
            };
            if step["image"] != true {
                return Ok(json!({"status":"image_unavailable","step":step}));
            }
            let Ok(bytes) = browser.debug_image(id) else {
                return Ok(json!({"status":"image_unavailable","step":step}));
            };
            context.check()?;
            gennie_mcp::with_image(json!({"status":"ready","step":step}), STANDARD.encode(bytes), "image/jpeg")
        }),
    });
    let review_controller = controller.clone();
    let review_job = job.clone();
    let review_calls = calls.clone();
    let review_schema = json!({"type":"object","properties":{
        "attempt_id":{"type":"integer","minimum":1},
        "expected_revision":{"type":"integer","minimum":1}
    },"required":["attempt_id","expected_revision"],"additionalProperties":false});
    result.push(Tool {
        definition: json!({"name":"plugin_candidate_review","description":"Comprueba el intento exacto del candidato actual antes de pedir intervención. Usa el ID y la revisión del diario del trabajo. Devuelve evidencia del fallo y comprueba con una lectura independiente el efecto de archivo de Gmail si hay evidencia previa. Nunca repite la operación original ni permite declarar un efecto sin prueba.","inputSchema":review_schema}),
        call: Box::new(move |args, context| {
            context.check()?;
            gate(&review_controller, &review_job, &review_calls)?;
            gennie_browser::validate_arguments(&review_schema, &args)?;
            review_controller.0.browser.inspect_web_attempt(
                &review_job.plugin_id,
                args["attempt_id"].as_i64().ok_or("Falta intento web")?,
                args["expected_revision"].as_i64().ok_or("Falta revisión web")?,
                Some(&format!("job_{}", review_job.id)),
                context,
            )
        }),
    });
    let investigation_controller = controller.clone();
    let investigation_job = job.clone();
    let investigation_calls = calls.clone();
    let investigation_strategy = strategy.clone();
    result.push(Tool {
        definition:json!({"name":"plugin_build_investigate","description":"Antes de explorar una capacidad, fija su identificador estable y una hipótesis técnica. Las herramientas UI devolverán build_observation con IDs del host ligados a ese criterio y candidato. Cambia la hipótesis cuando pruebes otra vía; no cambies el ID de capacidad por una paráfrasis ni incluyas datos personales.","inputSchema":{"type":"object","properties":{"capability":{"type":"string","minLength":1,"maxLength":120},"hypothesis":{"type":"string","minLength":1,"maxLength":120}},"required":["capability","hypothesis"],"additionalProperties":false}}),
        call:Box::new(move |args,_context| {
_context.check()?;
            gate(&investigation_controller,&investigation_job,&investigation_calls)?;
            investigation_strategy.lock().map_err(|_| "Estrategia de construcción inválida")?
                .investigate(args["capability"].as_str().ok_or("Falta la capacidad")?,args["hypothesis"].as_str().ok_or("Falta la hipótesis")?)?;
            Ok(json!({"status":"investigating","instruction":"Explora la UI de esa capacidad y conserva los build_observation.id reales. La API alternativa no genera evidencia de UI. Un fallo no equivale a una observación entregada."}))
        })
    });
    let findings_controller = controller.clone();
    let findings_job = job.clone();
    let findings_calls = calls.clone();
    result.push(Tool {
        definition:json!({"name":"plugin_build_findings","description":"Recupera avances y candidatos anteriores del mismo plugin, origen y chat para aprovechar descubrimientos de la interfaz sin repetir la investigación. action=list enumera trabajos previos; action=get requiere job_id y devuelve su candidato sin verificaciones heredadas. Solo lectura de metadatos/código; no ejecuta sus funciones ni amplía la autorización actual.","inputSchema":{"type":"object","properties":{"action":{"type":"string","enum":["list","get"]},"job_id":{"type":"integer","minimum":1}},"required":["action"],"additionalProperties":false}}),
        call:Box::new(move |args,_context| {
_context.check()?;
            gate(&findings_controller,&findings_job,&findings_calls)?;
            match args["action"].as_str() {
                Some("list") => {
                    let jobs:Vec<_> = findings_controller.0.store.list()?.into_iter().filter(|j| j.id < findings_job.id && j.plugin_id == findings_job.plugin_id && j.origin == findings_job.origin && j.trigger_conversation_id == findings_job.trigger_conversation_id)
                        .map(|j| json!({"job_id":j.id,"state":j.state,"summary":j.summary,"updated_at":j.updated_at})).collect();
                    Ok(json!({"jobs":jobs,"verification_current":false}))
                }
                Some("get") => {
                    let source = findings_controller.0.store.get(args["job_id"].as_i64().ok_or("Falta el trabajo anterior")?)?;
                    prior_candidate(&findings_job,&source,|request|findings_controller.0.browser.call_with_context(request,_context.clone()))
                }
                _ => Err("Operación de hallazgos no válida".into())
            }
        })
    });
    let scope_controller = controller.clone();
    let scope_job_id = job.id;
    let scope_plugin_id = job.plugin_id.clone();
    let repeated = Arc::new(Mutex::new(RepeatedFailures::default()));
    let controller = controller.clone();
    let job = job.clone();
    result.push(Tool {
        definition: strategy::report_definition(),
        call:Box::new(move|args,_context|{
_context.check()?;
            let message=args["message"].as_str().ok_or("Falta el avance")?;
            if message.trim().is_empty()||message.len()>1200||message.contains('\0') {return Err("Avance no válido".into());}
            if args.get("recommended_route").is_some() && args["state"] != "blocked" { return Err("La vía propuesta solo se admite al comunicar un bloqueo".into()); }
            if args.get("recommended_route").is_some() && !matches!(args["recommended_route"].as_str(),Some("http"|"web"|"computer_use")) { return Err("Vía propuesta inválida".into()); }
            match args["state"].as_str() {
                Some("ready")=>{
                    if controller.0.browser.web_attempts(&job.plugin_id,None)?["total"].as_i64().unwrap_or(0)>0 {
                        return Ok(json!({"status":"pending_effect","instruction":"El resultado anterior sigue incierto. No se puede publicar todavía; continúa investigando alternativas independientes o presenta un bloqueo con evidencia."}));
                    }
                    let candidate=controller.0.browser.call(json!({"method":"candidate","action":"get","plugin_id":job.plugin_id,"candidate_id":format!("job_{}",job.id)}))?;
                    let readiness=candidate_readiness(&candidate);
                    if readiness["status"]!="ready_for_promotion" {return Ok(readiness);}
                    ready.store(true,Ordering::Release);controller.0.store.report(job.id,"El constructor terminó el candidato; comprobaré las verificaciones antes de publicarlo.")?;controller.notify();}
                Some("progress")=>{
                    if let Some(checkpoint) = args["checkpoint"].as_str() {
                        if checkpoint.trim().is_empty() || checkpoint.len() > 1200 || checkpoint.contains('\0') { return Err("Punto de continuación no válido".into()); }
                        controller.0.store.save_checkpoint(job.id,checkpoint)?;
                    }
                    controller.0.store.report(job.id,message)?;controller.notify();}
                Some("blocked" | "waiting_user")=>{
                    let mut strategy = strategy.lock().map_err(|_| "Estrategia de construcción inválida")?;
                    let response = report_block(&controller.0.store,job.id,&args,&mut strategy,calls.load(Ordering::Acquire) >= 80)?;
                    drop(strategy);
                    if response["status"] == "recorded" {
                        pause_for_web_review(&controller, &job)?;
                    }
                    controller.notify();
                    return Ok(response);
                },
                _=>return Err("Estado de avance no válido".into()),
            }
            Ok(json!({"status":"recorded","job_id":job.id}))
        }),
    });
    result
        .into_iter()
        .map(|tool| {
            let name = tool.definition["name"].as_str().unwrap_or("");
            if !name.starts_with("browser_")
                && !matches!(
                    name,
                    "plugin_candidate" | "plugin_candidate_test" | "plugin_build_findings" | "plugin_build_screenshots"
                )
            {
                return tool;
            }
            let guarded_controller = scope_controller.clone();
            let guarded_job = scope_job_id;
            let guarded_name = name.to_owned();
            let guarded_plugin = scope_plugin_id.clone();
            let repeated = repeated.clone();
            Tool {
                definition: tool.definition,
                call: Box::new(move |args, context| {
                    let _guard = guarded_controller
                        .0
                        .builder_tool_calls
                        .lock()
                        .map_err(|_| "Estado de herramientas del constructor inválido")?;
                    context.check()?;
                    if guarded_controller.0.store.get(guarded_job)?.state != "running" {
                        return Err("La construcción ya no está activa".into());
                    }
                    if guarded_controller.0.feedback_inflight.load(Ordering::Acquire)
                        || guarded_controller.0.store.has_pending_messages(guarded_job)? {
                        return Err("Hay una nueva instrucción del usuario pendiente. Termina este turno para recibirla antes de continuar con las herramientas.".into());
                    }
                    let pending = guarded_controller.0.browser.web_attempts(&guarded_plugin, None)?;
                    if pending["total"].as_i64().unwrap_or(0) > 0 {
                        let allowed = if guarded_name == "plugin_candidate_test" {
                            let candidate = guarded_controller.0.browser.call_with_context(json!({"method":"candidate","action":"get","candidate_id":format!("job_{guarded_job}"),"plugin_id":guarded_plugin}),context.clone())?;
                            independent_candidate_allowed(&pending, &candidate, &args)
                        } else {
                            independent_observation_allowed(&guarded_name, &args)
                        };
                        if !allowed {
                            return Ok(json!({"status":"pending_effect","executed":false,"message":"Hay un resultado anterior incierto. Esta operación queda protegida; continúa con observaciones independientes y no repitas la acción."}));
                        }
                    }
                    let mut observed_args = args.clone();
                    if guarded_name == "plugin_candidate_test" && let Some(arguments) = observed_args.as_object_mut() {
                        arguments.remove("screenshot");
                    }
                    let result = (tool.call)(args, context);
                    let category = match &result {
                        Err(error) if error.is::<gennie_browser::BusyError>() || error.is::<TurnBudgetExhausted>() => None,
                        Err(_) => Some("tool_error"),
                        Ok(value) => match value.pointer("/__gennie_mcp_output_v1/data").unwrap_or(value)["status"].as_str() {
                            Some("authentication_required") => Some("authentication_required"),
                            Some("invalid_arguments" | "input_required" | "access_denied" | "site_changed" | "error" | "timeout" | "execution_failed" | "observation_failed") => Some("reported_failure"),
                            _ => None,
                        },
                    };
                    let stalled = repeated.lock().map_err(|_| "Estado de repeticiones inválido")?
                        .record(&guarded_name, &observed_args, category);
                    if stalled && guarded_controller.0.store.get(guarded_job)?.state == "running" {
                        let (state, message) = if category == Some("authentication_required") {
                            ("waiting_user", "Una vía de acceso sigue necesitando una sesión. Puedes abrir Gennie Web e iniciar sesión, o continuar la construcción para explorar otra alternativa autorizada.")
                        } else {
                            ("interrupted", "La misma operación falló repetidamente sin cambios. Detuve la construcción para evitar un bucle; el candidato se conserva y puedes continuar para probar otra alternativa.")
                        };
                        guarded_controller.transition(guarded_job, state, message)?;
                    }
                    result
                }),
            }
        })
        .map(|tool| Tool {
            definition:tool.definition,
            call:Box::new(move |args,context| match (tool.call)(args,context) {
                Err(error) if error.is::<TurnBudgetExhausted>() => Ok(json!({"status":"turn_budget_exhausted","executed":false,"instruction":"Esta respuesta es control de flujo, no datos ni fallo de la web. Termina el turno conservando candidato y próximo experimento; el host continuará automáticamente con presupuesto nuevo."})),
                result=>result,
            }),
        })
        .collect()
}
fn independent_observation_allowed(name: &str, args: &Value) -> bool {
    matches!(
        name,
        "browser_snapshot"
            | "browser_screenshot"
            | "browser_find"
            | "browser_read"
            | "plugin_build_findings"
            | "plugin_candidate_review"
            | "plugin_build_screenshots"
    ) || (name == "plugin_candidate" && args["action"] == "get")
}
fn independent_candidate_allowed(pending: &Value, candidate: &Value, args: &Value) -> bool {
    let Some(function) = args["function_name"].as_str() else {
        return false;
    };
    let Some(rows) = pending["attempts"].as_array() else {
        return false;
    };
    if pending["total"]
        .as_i64()
        .is_none_or(|total| total > rows.len() as i64)
        || rows.iter().any(|row| row["tool"] == function)
    {
        return false;
    }
    candidate["plugin"]["manifest"]["functions"]
        .as_array()
        .is_some_and(|rows| {
            rows.iter().any(|row| {
                row["name"] == function
                    && matches!(
                        row["transport"].as_str(),
                        Some("observe" | "gmail_inbox" | "gmail_print" | "gmail_importance")
                    )
            })
        })
}
fn validate_task_url(name: &str, origin: &str, args: &Value) -> Result<()> {
    let Some(raw) = args["url"].as_str() else {
        return Ok(());
    };
    let url = reqwest::Url::parse(raw).map_err(|_| "URL no válida")?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("No se admiten credenciales en la URL".into());
    }
    if url.origin().ascii_serialization() == origin {
        return Ok(());
    }
    if name != "browser_request" {
        return Err("La pestaña de construcción solo puede navegar al origen delegado; investiga documentación pública mediante búsqueda web y consulta servicios auxiliares documentados con browser_request".into());
    }
    if url.scheme() != "https" || url.host_str().is_none() {
        return Err("Las consultas a servicios auxiliares requieren HTTPS".into());
    }
    let purpose = args["service_purpose"]
        .as_str()
        .is_some_and(|s| !s.trim().is_empty());
    let documented = args["documentation_url"]
        .as_str()
        .and_then(|s| reqwest::Url::parse(s).ok())
        .is_some_and(|u| {
            u.scheme() == "https"
                && u.host_str().is_some()
                && u.username().is_empty()
                && u.password().is_none()
        });
    if !purpose || !documented {
        return Err("Para consultar un servicio auxiliar del mismo encargo, indica service_purpose y documentation_url de una fuente pública consultada. Este requisito de la herramienta no demuestra que falten permisos ni que la API sea inaccesible".into());
    }
    Ok(())
}
fn candidate_permissions(settings: &Settings, manifest: &Value) -> Result<()> {
    if (!settings.read_files || !settings.write_files)
        && manifest["functions"].as_array().is_some_and(|functions| {
            functions
                .iter()
                .any(|f| matches!(f["transport"].as_str(), Some("program" | "sequence")))
        })
    {
        return Err("Las funciones programables requieren lectura y escritura tanto en el helper como en el bot".into());
    }
    Ok(())
}
fn gate(controller: &Controller, job: &Job, calls: &AtomicU64) -> Result<()> {
    controller.permitted()?;
    if controller.0.store.get(job.id)?.state != "running" {
        return Err("El trabajo está pausado, cancelado o terminado".into());
    }
    if calls.fetch_add(1, Ordering::AcqRel) >= 80 {
        return Err(TurnBudgetExhausted.into());
    }
    Ok(())
}

#[cfg(test)]
mod retry_tests {
    use super::*;
    #[test]
    fn readiness_reports_missing_proofs_and_legacy_functions_before_publication() {
        let mut candidate = json!({"plugin":{"revision":3,"manifest":{"functions":[
            {"name":"list","transport":"page"},{"name":"reply","transport":"sequence"}]},
            "verified":{"list":{"revision":2},"reply":{"revision":3}}}});
        let missing = candidate_readiness(&candidate);
        assert_eq!(missing["status"], "verification_required");
        assert_eq!(missing["unverified_functions"], json!(["list"]));
        candidate["plugin"]["verified"]["list"]["revision"] = json!(3);
        assert_eq!(
            candidate_readiness(&candidate)["status"],
            "ready_for_promotion"
        );
        candidate["plugin"]["manifest"]["functions"][1]["transport"] = json!("program");
        assert_eq!(
            candidate_readiness(&candidate)["legacy_functions"],
            json!(["reply"])
        );
        assert_eq!(
            candidate_readiness(&candidate)["status"],
            "migration_required"
        );
        assert_eq!(
            candidate_readiness(&Value::Null)["status"],
            "candidate_not_found"
        );
    }
    #[test]
    fn repeated_identical_failures_stop_but_alternatives_reset_the_counter() {
        let mut tracker = RepeatedFailures::default();
        let a = json!({"function_name":"read"});
        let b = json!({"function_name":"other"});
        assert!(!tracker.record("plugin_candidate_test", &a, Some("authentication_required")));
        assert!(!tracker.record("plugin_candidate_test", &a, Some("authentication_required")));
        assert!(!tracker.record("plugin_candidate_test", &b, Some("authentication_required")));
        assert!(!tracker.record("plugin_candidate_test", &b, Some("authentication_required")));
        assert!(tracker.record("plugin_candidate_test", &b, Some("authentication_required")));
        assert!(!tracker.record("plugin_candidate_test", &b, None));
        assert!(!tracker.record("plugin_candidate_test", &b, Some("authentication_required")));
    }
    #[test]
    fn baseline_successful_reads_and_alternating_failures_are_not_interrupted() {
        let mut tracker = RepeatedFailures::default();
        let a = json!({"selector":"inbox"});
        let b = json!({"selector":"details"});
        // La observación actual solo recibe categoría de fallo, no el resultado de lectura.
        for _ in 0..6 {
            assert!(!tracker.record("browser_read", &a, None));
        }
        // Alternar dos fallos reinicia el contador, aunque no haya avance.
        for _ in 0..3 {
            assert!(!tracker.record("browser_read", &a, Some("tool_error")));
            assert!(!tracker.record("browser_read", &b, Some("tool_error")));
        }
    }
    #[test]
    fn repeated_real_scoped_tool_failures_interrupt_without_exposing_arguments() {
        let (store, _, job) = running_build();
        let root = std::env::temp_dir().join("gennie-repeated-failure-test");
        let browser =
            gennie_browser::BrowserModule::new(root.clone()).with_database(store.0.clone());
        store
            .0
            .migrate("browser", gennie_core::AppModule::migrations(&browser))
            .unwrap();
        let module = PluginsModule::new(
            store.0.clone(),
            browser.controller(),
            Arc::new(TestJournal),
            crate::AgentSettings::shared(Arc::new(|| Ok(Settings::default()))),
            root.join("unused"),
            root,
        );
        let controller = module.controller();
        controller.0.enabled.store(true, Ordering::Release);
        controller.0.mcp.start().unwrap();
        let tools = scoped_tools(
            &controller,
            &job,
            "unused",
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(strategy::BuildStrategy::default())),
        );
        let candidate = tools
            .iter()
            .find(|t| t.definition["name"] == "plugin_candidate")
            .unwrap();
        let description = candidate.definition["description"].as_str().unwrap();
        assert!(description.contains("http exige una respuesta JSON"));
        assert!(description.contains("página HTML utiliza transport page"));
        assert!(description.contains("Investiga si la cuenta o perfil activo"));
        assert!(description.contains("Si no corresponde"));
        assert!(description.contains("read_flow"));
        assert!(description.contains("/steps/nombre/data"));
        assert!(description.contains("max_items:1..100"));
        assert!(description.contains("read_only"));
        let run_description = tools
            .iter()
            .find(|t| t.definition["name"] == "plugin_candidate_test")
            .unwrap()
            .definition["description"]
            .as_str()
            .unwrap();
        assert!(run_description.contains("restricciones acordadas"));
        assert!(!run_description.contains("En Gmail conserva el estado de lectura"));

        let tool = tools
            .iter()
            .find(|t| t.definition["name"] == "browser_navigate")
            .unwrap();
        let args = json!({"url":"https://other.example/private-value"});
        for _ in 0..3 {
            assert!((tool.call)(args.clone(), gennie_mcp::CallContext::default()).is_err());
        }
        let saved = store.get(job.id).unwrap();
        assert_eq!(saved.state, "interrupted");
        assert!(saved.summary.contains("falló repetidamente"));
        assert!(!saved.summary.contains("private-value"));
        assert_eq!(saved.attempts, 1);
    }
    #[test]
    fn turn_budget_control_preserves_build_and_next_turn() {
        let (store, _, job) = running_build();
        let root = std::env::temp_dir().join("gennie-turn-budget-test");
        let browser =
            gennie_browser::BrowserModule::new(root.clone()).with_database(store.0.clone());
        store
            .0
            .migrate("browser", gennie_core::AppModule::migrations(&browser))
            .unwrap();
        let module = PluginsModule::new(
            store.0.clone(),
            browser.controller(),
            Arc::new(TestJournal),
            crate::AgentSettings::shared(Arc::new(|| Ok(Settings::default()))),
            root.join("unused"),
            root,
        );
        let controller = module.controller();
        controller.0.enabled.store(true, Ordering::Release);
        controller.0.mcp.start().unwrap();
        let calls = Arc::new(AtomicU64::new(80));
        let tools = scoped_tools(
            &controller,
            &job,
            "unused",
            calls.clone(),
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(strategy::BuildStrategy::default())),
        );
        let snapshot = tools
            .iter()
            .find(|t| t.definition["name"] == "browser_snapshot")
            .unwrap();
        for _ in 0..4 {
            let result = (snapshot.call)(json!({}), gennie_mcp::CallContext::default()).unwrap();
            assert_eq!(result["status"], "turn_budget_exhausted");
            assert_eq!(result["executed"], false);
        }
        assert_eq!(store.get(job.id).unwrap().state, "running");
        calls.store(0, Ordering::Release);
        let investigate = tools
            .iter()
            .find(|t| t.definition["name"] == "plugin_build_investigate")
            .unwrap();
        let result = (investigate.call)(
            json!({"capability":"read","hypothesis":"fresh_turn"}),
            gennie_mcp::CallContext::default(),
        )
        .unwrap();
        assert_eq!(result["status"], "investigating");
        assert_eq!(calls.load(Ordering::Acquire), 1);
        controller.0.mcp.stop().unwrap();
    }
    #[test]
    fn baseline_alternating_scoped_failures_leave_job_running() {
        let (store, _, job) = running_build();
        let root = std::env::temp_dir().join("gennie-alternating-failure-test");
        let browser = gennie_browser::BrowserModule::new(root.clone());
        let module = PluginsModule::new(
            store.0.clone(),
            browser.controller(),
            Arc::new(TestJournal),
            crate::AgentSettings::shared(Arc::new(|| Ok(Settings::default()))),
            root.join("unused"),
            root,
        );
        let controller = module.controller();
        controller.0.enabled.store(true, Ordering::Release);
        controller.0.mcp.start().unwrap();
        let tools = scoped_tools(
            &controller,
            &job,
            "unused",
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(strategy::BuildStrategy::default())),
        );
        let tool = tools
            .iter()
            .find(|t| t.definition["name"] == "browser_navigate")
            .unwrap();
        for index in 0..6 {
            let path = if index % 2 == 0 { "a" } else { "b" };
            let args = json!({"url":format!("https://other.example/{path}")});
            assert!((tool.call)(args, gennie_mcp::CallContext::default()).is_err());
        }
        assert_eq!(store.get(job.id).unwrap().state, "running");
    }
    #[test]
    fn helper_file_limits_gate_program_candidates_but_allow_web_recipes() {
        let settings = Settings {
            read_files: false,
            write_files: false,
            ..Default::default()
        };
        assert!(
            candidate_permissions(
                &settings,
                &json!({"functions":[{"transport":"http"},{"transport":"page"}]})
            )
            .is_ok()
        );
        assert!(
            candidate_permissions(&settings, &json!({"functions":[{"transport":"program"}]}))
                .is_err()
        );
        assert!(
            candidate_permissions(&settings, &json!({"functions":[{"transport":"sequence"}]}))
                .is_err()
        );
        assert!(
            candidate_permissions(
                &Settings::default(),
                &json!({"functions":[{"transport":"program"}]})
            )
            .is_ok()
        );
    }
    #[test]
    fn local_interruption_reports_do_not_expose_private_errors_or_infer_login_failure() {
        let oversized: Box<dyn std::error::Error + Send + Sync> =
            "Mensaje del proveedor demasiado grande".into();
        let message = interruption_message(oversized.as_ref());
        assert!(message.contains("mensaje mayor"));
        let private: Box<dyn std::error::Error + Send + Sync> = "private-provider-detail".into();
        let message = interruption_message(private.as_ref());
        assert!(!message.contains("private-provider-detail"));
        assert!(!message.contains("comprueba el acceso"));
    }
    #[test]
    fn tool_free_turns_retry_without_losing_work_or_overriding_cancellation() {
        let (store, _, job) = running_build();
        store.account(job.id, 0, Some("preserved-thread")).unwrap();
        let mut idle = IdleTurns::default();
        for _ in 0..20 {
            assert!(!idle.recover(&store, job.id, 0).unwrap());
            assert!(!idle.recover(&store, job.id, 0).unwrap());
            assert!(!idle.recover(&store, job.id, 1).unwrap());
        }
        assert!(!idle.recover(&store, job.id, 0).unwrap());
        assert!(!idle.recover(&store, job.id, 0).unwrap());
        assert!(idle.recover(&store, job.id, 0).unwrap());
        assert!(!idle.recover(&store, job.id, 0).unwrap());
        let saved = store.get(job.id).unwrap();
        assert_eq!(saved.state, "queued");
        assert_eq!(saved.thread_id.as_deref(), Some("preserved-thread"));
        assert_eq!(saved.attempts, 1);
        assert_eq!(
            saved
                .events
                .iter()
                .filter(|e| e.message.contains("sin utilizar sus herramientas"))
                .count(),
            1
        );
        assert!(store.claim().unwrap().is_none());
        store.recover().unwrap();
        assert_eq!(store.claim().unwrap().unwrap().id, job.id);
        store.transition(job.id, "cancelled", "Cancelado").unwrap();
        assert!(!idle.recover(&store, job.id, 0).unwrap());
        assert_eq!(store.get(job.id).unwrap().state, "cancelled");
    }
    #[test]
    fn closed_exploration_page_retries_with_a_single_notice_and_preserved_thread() {
        let (store, _, job) = running_build();
        store.account(job.id, 0, Some("preserved-thread")).unwrap();
        assert!(store.schedule_page_retry(job.id).unwrap());
        assert!(!store.schedule_page_retry(job.id).unwrap());
        let saved = store.get(job.id).unwrap();
        assert_eq!(saved.state, "queued");
        assert_eq!(saved.thread_id.as_deref(), Some("preserved-thread"));
        assert_eq!(
            saved
                .events
                .iter()
                .filter(|e| e.message.contains("pestaña de exploración se cerró"))
                .count(),
            1
        );
        assert!(store.claim().unwrap().is_none());
        store.recover().unwrap();
        assert_eq!(store.claim().unwrap().unwrap().id, job.id);
        store.transition(job.id, "cancelled", "Cancelado").unwrap();
        assert!(!store.schedule_page_retry(job.id).unwrap());
        assert_eq!(store.get(job.id).unwrap().state, "cancelled");
    }
    #[test]
    fn disconnected_tool_channel_schedules_recovery_instead_of_another_turn() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixStream;
        let (store, _, job) = running_build();
        store.account(job.id, 0, Some("preserved-thread")).unwrap();
        let mut server =
            Server::start(Registry::default(), &std::env::current_exe().unwrap()).unwrap();
        let mut stream = UnixStream::connect(server.launch().socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        stream
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n")
            .unwrap();
        BufReader::new(stream.try_clone().unwrap())
            .read_line(&mut String::new())
            .unwrap();
        assert!(tool_transport_available(&store, job.id, &server).unwrap());
        assert_eq!(store.get(job.id).unwrap().state, "running");
        drop(stream);
        let deadline = Instant::now() + Duration::from_secs(1);
        while server.has_clients() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!tool_transport_available(&store, job.id, &server).unwrap());
        assert!(!tool_transport_available(&store, job.id, &server).unwrap());
        let saved = store.get(job.id).unwrap();
        assert_eq!(saved.state, "queued");
        assert_eq!(saved.thread_id.as_deref(), Some("preserved-thread"));
        assert_eq!(saved.attempts, 1);
        assert!(!store.begin_attempt(job.id).unwrap());
        assert!(store.claim().unwrap().is_none());
        assert_eq!(
            saved
                .events
                .iter()
                .filter(|e| e.message.contains("conexión con las herramientas"))
                .count(),
            1
        );
        assert!(!saved.summary.contains("conexión con Codex"));
        store.recover().unwrap();
        assert_eq!(store.claim().unwrap().unwrap().id, job.id);
        server.stop().unwrap();
    }
    fn running_build() -> (store::Store, BuildRequest, Job) {
        let db = gennie_db::Database::memory().unwrap();
        db.migrate("plugins", crate::MIGRATIONS).unwrap();
        let store = store::Store(db);
        let request = BuildRequest {
            request_key: "review".into(),
            plugin_id: "mail".into(),
            origin: "https://example.com".into(),
            objective: "Revisar".into(),
            max_attempts: 4,
            max_seconds: 600,
            retry_of: None,
        };
        let job = store.create(&request, 7, 0).unwrap();
        store.claim().unwrap();
        assert!(store.begin_attempt(job.id).unwrap());
        (store, request, job)
    }
    #[test]
    fn query_timeout_recovery_requires_exact_candidate_and_a_controlled_query() {
        let (_, _, mut job) = running_build();
        job.origin = "https://example.com".into();
        let attempt = json!({"state":"uncertain","operation":"verify","reason":"reported_failure","failure_code":"timeout","failure_phase":"read","active":false,"candidate_id":format!("job_{}",job.id),"source_revision":3,"tool":"inbox"});
        let candidate = json!({"plugin":{"revision":3,"manifest":{"id":job.plugin_id,"origin":job.origin,"functions":[{"name":"inbox","transport":"page","path":"/messages/{id}","parameters":{"id":"string"},"query":{"filter":"unread"}}]}}});
        assert!(recoverable_read_timeout(&job, &attempt, &candidate));
        for (field, value) in [
            ("reason", json!("transport_error")),
            ("operation", json!("run")),
            ("failure_phase", json!("action")),
            ("failure_code", json!("program_error")),
            ("candidate_id", json!("job_99")),
            ("source_revision", json!(2)),
            ("active", json!(true)),
        ] {
            let mut changed = attempt.clone();
            changed[field] = value;
            assert!(
                !recoverable_read_timeout(&job, &changed, &candidate),
                "{field}"
            );
        }
        for transport in ["sequence", "program", "gmail_archive"] {
            let mut changed = candidate.clone();
            changed["plugin"]["manifest"]["functions"][0]["transport"] = json!(transport);
            assert!(
                !recoverable_read_timeout(&job, &attempt, &changed),
                "{transport}"
            );
        }
        let mut http = candidate.clone();
        http["plugin"]["manifest"]["functions"][0]["transport"] = json!("http");
        assert!(recoverable_read_timeout(&job, &attempt, &http));
        http["plugin"]["manifest"]["origin"] = json!("https://other.example.com");
        assert!(!recoverable_read_timeout(&job, &attempt, &http));
    }
    #[test]
    fn job_list_can_scope_same_site_to_exact_plugin() {
        let (store, mut request, job) = running_build();
        request.plugin_id = "another".into();
        request.request_key = "another".into();
        store.create(&request, 7, 0).unwrap();
        let root = std::env::temp_dir().join("gennie-job-filter-test");
        let browser = gennie_browser::BrowserModule::new(root.clone());
        let module = PluginsModule::new(
            store.0.clone(),
            browser.controller(),
            Arc::new(TestJournal),
            crate::AgentSettings::shared(Arc::new(|| Ok(Settings::default()))),
            root.join("helper"),
            root,
        );
        let controller = module.controller();
        controller.0.enabled.store(true, Ordering::Release);
        let tools = crate::tools::tools(controller);
        let list = tools
            .iter()
            .find(|tool| tool.definition["name"] == "plugin_build_jobs")
            .unwrap();
        let result = (list.call)(json!({"action":"list","plugin_id":"mail"})).unwrap();
        assert_eq!(result["jobs"].as_array().unwrap().len(), 1);
        assert_eq!(result["jobs"][0]["id"], job.id);
    }
    #[test]
    fn uncertain_attempt_allows_independent_findings_but_blocks_actions_and_ready() {
        let (store, _, job) = running_build();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "gennie-independent-uncertainty-{}-{stamp}",
            std::process::id()
        ));
        let browser =
            gennie_browser::BrowserModule::new(root.clone()).with_database(store.0.clone());
        browser.controller().set_automation_allowed(true);
        store
            .0
            .migrate("browser", gennie_core::AppModule::migrations(&browser))
            .unwrap();
        store.0.with_connection(|c| { c.execute("INSERT INTO browser_web_attempts(plugin_id,plugin_name,function_name,plugin_revision,candidate_id,operation,state,reason) VALUES('mail','Mail','read',1,'job_1','verify','uncertain','reported_failure')", [])?; Ok(()) }).unwrap();
        let navigating = "1796840000000-00000000-0000-4000-8000-000000000000";
        let failed = "1796840000001-00000000-0000-4000-8000-000000000000";
        let foreign = "1796840000002-00000000-0000-4000-8000-000000000000";
        for (id, candidate, status, attempt) in [
            (navigating, job.id, "ok", None),
            (failed, job.id, "failed", Some(1)),
            (foreign, job.id + 1, "failed", Some(1)),
        ] {
            let step = root.join("debug").join(id);
            std::fs::create_dir_all(&step).unwrap();
            std::fs::write(step.join("step.json"), json!({
                "plugin":"mail","candidate":format!("job_{candidate}"),"status":status,"attempt":attempt,
            }).to_string()).unwrap();
            std::fs::write(step.join("capture.jpg"), [0xff, 0xd8, 0xff, 0xd9]).unwrap();
        }
        let module = PluginsModule::new(
            store.0.clone(),
            browser.controller(),
            Arc::new(TestJournal),
            crate::AgentSettings::shared(Arc::new(|| Ok(Settings::default()))),
            root.join("helper"),
            root.clone(),
        );
        let controller = module.controller();
        controller.0.enabled.store(true, Ordering::Release);
        controller.0.mcp.start().unwrap();
        let tools = scoped_tools(
            &controller,
            &job,
            "page",
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(strategy::BuildStrategy::default())),
        );
        let find = |name: &str| tools.iter().find(|t| t.definition["name"] == name).unwrap();
        let ctx = gennie_mcp::CallContext::default();
        assert_eq!(
            (find("plugin_build_findings").call)(json!({"action":"list"}), ctx.clone()).unwrap()["jobs"],
            json!([])
        );
        assert_eq!(
            (find("plugin_candidate_review").call)(
                json!({"attempt_id":1,"expected_revision":2}),
                ctx.clone()
            )
            .unwrap()["status"],
            "attempt_not_found"
        );
        let screenshots = find("plugin_build_screenshots");
        let list = (screenshots.call)(json!({"action":"list"}), ctx.clone()).unwrap();
        assert_eq!(list["steps"].as_array().unwrap().len(), 2);
        let failures = (screenshots.call)(
            json!({"action":"list","failures":true,"attempt_id":1}),
            ctx.clone(),
        )
        .unwrap();
        assert_eq!(failures["steps"].as_array().unwrap().len(), 1);
        assert_eq!(failures["steps"][0]["id"], failed);
        assert_eq!(
            (screenshots.call)(json!({"action":"view","id":foreign}), ctx.clone()).unwrap()["status"],
            "step_not_found"
        );
        for id in [navigating, failed] {
            let capture =
                (screenshots.call)(json!({"action":"view","id":id}), ctx.clone()).unwrap();
            let content = &capture["__gennie_mcp_output_v1"];
            assert_eq!(content["image"]["type"], "image");
            assert_eq!(content["image"]["mimeType"], "image/jpeg");
            assert_eq!(content["image"]["data"], "/9j/2Q==");
            assert_eq!(content["data"]["step"]["id"], id);
            assert!(content["data"]["step"].get("artifact_path").is_none());
        }
        for (name, args) in [
            ("browser_navigate", json!({"url":"https://example.com/"})),
            ("browser_click", json!({"selector":"button"})),
            ("browser_request", json!({"url":"https://example.com/"})),
            ("plugin_candidate", json!({"action":"save"})),
        ] {
            let result = (find(name).call)(args, ctx.clone()).unwrap();
            assert_eq!(result["status"], "pending_effect");
            assert_eq!(result["executed"], false);
        }
        let result =
            (find("plugin_build_report").call)(json!({"state":"ready","message":"Listo"}), ctx)
                .unwrap();
        assert_eq!(result["status"], "pending_effect");
        assert_eq!(store.get(job.id).unwrap().state, "running");
        assert_eq!(
            browser.controller().web_attempts("mail", None).unwrap()["total"],
            1
        );
        controller.0.mcp.stop().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn independent_candidate_requires_known_distinct_observation_and_complete_pending_page() {
        let pending = json!({"total":1,"attempts":[{"tool":"write"}]});
        let candidate = json!({"plugin":{"manifest":{"functions":[{"name":"read","transport":"observe"},{"name":"write","transport":"gmail_archive"},{"name":"other","transport":"page"}]}}});
        assert!(independent_candidate_allowed(
            &pending,
            &candidate,
            &json!({"function_name":"read"})
        ));
        assert!(!independent_candidate_allowed(
            &pending,
            &candidate,
            &json!({"function_name":"write"})
        ));
        assert!(!independent_candidate_allowed(
            &pending,
            &candidate,
            &json!({"function_name":"other"})
        ));
        assert!(!independent_candidate_allowed(
            &json!({"total":2,"attempts":[{"tool":"write"}]}),
            &candidate,
            &json!({"function_name":"read"})
        ));
        assert!(!independent_candidate_allowed(
            &pending,
            &candidate,
            &json!({})
        ));
    }
    #[test]
    fn unresolved_web_attempt_can_pause_its_plugin_after_exhaustion() {
        use gennie_core::{AppModule, AppState};
        let (store, _, job) = running_build();
        let root = std::env::temp_dir().join("gennie-web-review-unit");
        let browser = gennie_browser::BrowserModule::new(root.clone());
        store.0.migrate("browser", browser.migrations()).unwrap();
        let state = AppState {
            config: Arc::new(gennie_config::Config {
                database_path: root.clone(),
                db_busy_timeout_ms: 500,
            }),
            db: store.0.clone(),
            shutdown: Default::default(),
        };
        browser.start(&state).unwrap();
        let module = PluginsModule::new(
            store.0.clone(),
            browser.controller(),
            Arc::new(TestJournal),
            crate::AgentSettings::shared(Arc::new(|| Ok(Settings::default()))),
            root.join("helper"),
            root,
        );
        let controller = module.controller();
        assert!(!pause_for_web_review(&controller, &job).unwrap());
        store.0.with_connection(|c| { c.execute("INSERT INTO browser_web_attempts(plugin_id,plugin_name,function_name,plugin_revision,candidate_id,operation,state,reason) VALUES('other','Other','read',1,'job_2','verify','uncertain','interrupted')", [])?; Ok(()) }).unwrap();
        assert!(!pause_for_web_review(&controller, &job).unwrap());
        let detail = json!({"step_index":4,"step_action":"wait","step_stage":"wait_condition","timeout_ms":3500});
        store.0.with_connection(|c| { c.execute("INSERT INTO browser_web_attempts(plugin_id,plugin_name,function_name,plugin_revision,candidate_id,operation,state,reason,failure_code,failure_phase,failure_detail) VALUES('mail','Mail','read',1,'job_1','verify','uncertain','reported_failure','timeout','read',?1)", [detail.to_string()])?; Ok(()) }).unwrap();
        assert!(pause_for_web_review(&controller, &job).unwrap());
        let saved = store.get(job.id).unwrap();
        assert_eq!(saved.state, "waiting_user");
        assert!(saved.summary.contains("Función: read"));
        assert!(
            saved
                .summary
                .contains("agotó el tiempo de espera durante una lectura")
        );
        assert!(saved.summary.contains("comprobar el intento desde el chat"));
        assert!(saved.summary.contains("Paso 4"));
        assert!(saved.summary.contains("Plazo del paso 3500 ms"));
        let tool = tools::tools(controller.clone())
            .into_iter()
            .find(|tool| tool.definition["name"] == "plugin_build_jobs")
            .unwrap();
        let presented = (tool.call)(json!({"action":"get","job_id":saved.id})).unwrap();
        assert_eq!(
            presented["recent_web_failures"].as_array().unwrap().len(),
            1
        );
        assert_eq!(
            presented["recent_web_failures"][0]["failure_detail"],
            detail
        );
        assert!(
            saved
                .summary
                .contains("conservando el resultado como desconocido")
        );
        assert!(!saved.summary.contains("Revisa su efecto en el servicio"));
        assert_eq!(saved.attempts, 1);
        assert!(!reconcile_reviewed_builds(&controller).unwrap());
        assert_eq!(store.get(job.id).unwrap().state, "waiting_user");
        store.0.with_connection(|c| { c.execute("INSERT INTO browser_web_attempts(plugin_id,plugin_name,function_name,plugin_revision,candidate_id,operation,state,reason) VALUES('mail','Mail','another',1,'job_1','verify','uncertain','interrupted')", [])?; Ok(()) }).unwrap();
        controller
            .0
            .browser
            .close_unconfirmed_web("mail", 2, 1)
            .unwrap();
        assert!(!reconcile_reviewed_builds(&controller).unwrap());
        assert_eq!(store.get(job.id).unwrap().state, "waiting_user");
        controller
            .0
            .browser
            .close_unconfirmed_web("mail", 3, 1)
            .unwrap();
        store.0.with_connection(|c| { c.execute("INSERT INTO plugin_builder_messages(job_id,request_key,origin,message,state) VALUES(?1,'uncertain-fixture','{}','instrucción','uncertain')", [job.id])?; Ok(()) }).unwrap();
        assert!(!reconcile_reviewed_builds(&controller).unwrap());
        assert_eq!(store.get(job.id).unwrap().state, "waiting_user");
        store
            .0
            .with_connection(|c| {
                c.execute(
                    "UPDATE plugin_builder_messages SET state='delivered' WHERE job_id=?1",
                    [job.id],
                )?;
                Ok(())
            })
            .unwrap();
        assert!(reconcile_reviewed_builds(&controller).unwrap());
        assert_eq!(store.get(job.id).unwrap().state, "queued");
        assert!(!reconcile_reviewed_builds(&controller).unwrap());
        let attempts = controller.0.browser.web_attempts("mail", None).unwrap();
        assert_eq!(attempts["total"], 0);
        assert_eq!(attempts["recent_reviews"][0]["resolution"], "unknown");
        browser.stop(&state).unwrap();
    }
    fn block_args(capability: &str) -> Value {
        json!({"state":"blocked","message":"Falta una capacidad comprobada", "blocker":{"kind":"exhausted_alternatives", "capability":capability, "required_outcome":"Resultado solicitado", "outcome_status":"unmet", "evidence":"Impedimento observado", "next_step":"Investigar otra vía", "attempted_approaches":["Controles de la vista", "Vista de detalle"], "research":{"sources":["https://example.com/docs"], "findings":"Ayuda de la interfaz consultada"},"observation_ids":[]}})
    }
    #[test]
    fn awaiting_runtime_observations_is_not_a_construction_blocker() {
        let mut args = block_args("observed_changes");
        args["blocker"]["outcome_status"] = json!("awaiting_observations");
        let mut strategy = strategy::BuildStrategy::default();
        assert!(matches!(
            strategy.assess(&args["blocker"], false),
            strategy::BlockDecision::Continue(_)
        ));
        assert!(strategy.review_context().is_null());
    }
    fn observation(
        strategy: &mut strategy::BuildStrategy,
        args: &mut Value,
        tool: &str,
        response: Option<&Value>,
    ) -> Option<Value> {
        let result = strategy.observe(tool, &json!({}), response);
        if let Some(record) = &result {
            args["blocker"]["observation_ids"]
                .as_array_mut()
                .unwrap()
                .push(record["id"].clone());
        }
        result
    }
    fn prepare_interface(strategy: &mut strategy::BuildStrategy, args: &mut Value) {
        let capability = args["blocker"]["capability"].as_str().unwrap().to_owned();
        strategy
            .investigate(&capability, "inspect_controls")
            .unwrap();
        args["blocker"]["observation_ids"] = json!([]);
        observation(
            strategy,
            args,
            "browser_snapshot",
            Some(&json!({"open":true,"snapshot":"Vista de prueba"})),
        );
        observation(
            strategy,
            args,
            "browser_screenshot",
            Some(&json!({"__gennie_mcp_output_v1":{"image":{"data":"fixture_pixels"}}})),
        );
        observation(
            strategy,
            args,
            "browser_find",
            Some(&json!({"targets":[{"label":"Filtro"}]})),
        );
    }
    fn review_probe(strategy: &mut strategy::BuildStrategy, args: &mut Value, result: &str) {
        strategy
            .investigate(
                args["blocker"]["capability"].as_str().unwrap(),
                "inspect_detail",
            )
            .unwrap();
        observation(
            strategy,
            args,
            "browser_read",
            Some(&json!({"text":result})),
        );
    }
    #[test]
    fn independent_review_requires_the_proposed_experiment_before_stopping() {
        let (store, _, job) = running_build();
        let mut strategy = strategy::BuildStrategy::default();
        let mut args = block_args("read_views");
        strategy.begin_turn();
        prepare_interface(&mut strategy, &mut args);
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "review_required"
        );
        strategy.begin_turn();
        strategy.require_review_experiment("Comprueba otra vista por su identidad");
        review_probe(
            &mut strategy,
            &mut args,
            "Una observación distinta que no prueba esa vía",
        );
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "continue"
        );
        strategy
            .investigate("read_views", "revision_independiente")
            .unwrap();
        observation(
            &mut strategy,
            &mut args,
            "browser_read",
            Some(&json!({"text":"La vista alternativa tampoco trae los datos"})),
        );
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "recorded"
        );
    }

    #[test]
    fn incomplete_candidate_keeps_the_build_running() {
        let (store, request, job) = running_build();
        let mut strategy = strategy::BuildStrategy::default();
        strategy.begin_turn();
        let mut args =
            json!({"state":"blocked","message":"Falta ampliar y comprobar la lectura completa"});
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "continue"
        );
        args = block_args("read_thread");
        for kind in ["work_remaining", "recoverable_failure"] {
            args["blocker"]["kind"] = json!(kind);
            assert_eq!(
                report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
                "continue"
            );
        }
        args["blocker"]["kind"] = json!("exhausted_alternatives");
        prepare_interface(&mut strategy, &mut args);
        let events = store.get(job.id).unwrap().events.len();
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "review_required"
        );
        review_probe(&mut strategy, &mut args, "Inspección del mismo turno");
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "review_required"
        );
        strategy.begin_turn();
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "continue"
        );
        assert_eq!(store.get(job.id).unwrap().events.len(), events);
        review_probe(
            &mut strategy,
            &mut args,
            "Comprobación distinta del turno nuevo",
        );
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, true).unwrap()["status"],
            "continue"
        );
        assert_eq!(store.get(job.id).unwrap().state, "running");
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "recorded"
        );
        assert_eq!(store.get(job.id).unwrap().events.len(), events + 1);
        let other = store
            .create(
                &BuildRequest {
                    request_key: "waiting".into(),
                    plugin_id: "other".into(),
                    ..request
                },
                7,
                0,
            )
            .unwrap();
        store.claim().unwrap();
        store
            .transition(other.id, "waiting_user", "Necesita acceso")
            .unwrap();
        assert!(report_block(&store, other.id, &args, &mut strategy, false).is_err());
    }
    #[test]
    fn changed_blocker_requires_its_own_review_but_paraphrases_keep_identity() {
        let (store, _, job) = running_build();
        let mut strategy = strategy::BuildStrategy::default();
        strategy.begin_turn();
        let mut args = block_args("paginate_results");
        prepare_interface(&mut strategy, &mut args);
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "review_required"
        );
        strategy.begin_turn();
        args = block_args("archive_message");
        prepare_interface(&mut strategy, &mut args);
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "review_required"
        );
        strategy.begin_turn();
        args["blocker"]["required_outcome"] = json!("Paráfrasis del mismo resultado solicitado");
        review_probe(
            &mut strategy,
            &mut args,
            "Otra comprobación del impedimento",
        );
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "recorded"
        );
    }
    #[test]
    fn candidate_change_invalidates_previous_block_review() {
        let (store, _, job) = running_build();
        let mut strategy = strategy::BuildStrategy::default();
        strategy.begin_turn();
        let mut args = block_args("archive_item");
        prepare_interface(&mut strategy, &mut args);
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "review_required"
        );
        strategy.begin_turn();
        strategy.candidate_changed();
        assert!(strategy.review_context().is_null());
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "continue"
        );
        prepare_interface(&mut strategy, &mut args);
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "review_required"
        );
        strategy.begin_turn();
        review_probe(&mut strategy, &mut args, "Candidato nuevo comprobado");
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "recorded"
        );
    }
    #[test]
    fn satisfied_unrequested_or_ambiguous_effect_does_not_exhaust_alternatives() {
        let (store, _, job) = running_build();
        let mut strategy = strategy::BuildStrategy::default();
        strategy.begin_turn();
        let mut args = block_args("archive_item");
        prepare_interface(&mut strategy, &mut args);
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "review_required"
        );
        strategy.begin_turn();
        for status in ["already_satisfied", "not_required", "unclear"] {
            args["blocker"]["outcome_status"] = json!(status);
            assert_eq!(
                report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
                "continue"
            );
            assert_eq!(store.get(job.id).unwrap().state, "running");
            assert!(strategy.review_context().is_null());
        }
    }
    #[test]
    fn unrequested_human_action_does_not_pause_other_work() {
        let (store, _, job) = running_build();
        let mut strategy = strategy::BuildStrategy::default();
        strategy.begin_turn();
        let mut args = block_args("send_message");
        args["state"] = json!("waiting_user");
        for kind in ["user_action_required", "permission_required"] {
            args["blocker"]["kind"] = json!(kind);
            for status in [
                Value::Null,
                json!("not_required"),
                json!("already_satisfied"),
            ] {
                args["blocker"]["outcome_status"] = status;
                assert_eq!(
                    report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
                    "continue"
                );
                assert_eq!(store.get(job.id).unwrap().state, "running");
            }
        }
    }
    #[test]
    fn api_failure_errors_and_other_capabilities_do_not_exhaust_the_interface() {
        let (store, _, job) = running_build();
        let mut strategy = strategy::BuildStrategy::default();
        strategy.begin_turn();
        let mut args = block_args("list_unread");
        strategy.investigate("list_unread", "try_api").unwrap();
        assert!(
            observation(
                &mut strategy,
                &mut args,
                "browser_request",
                Some(&json!({"status":401}))
            )
            .is_none()
        );
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "continue"
        );
        for tool in ["browser_snapshot", "browser_screenshot", "browser_find"] {
            observation(&mut strategy, &mut args, tool, None);
        }
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "continue"
        );
        strategy
            .investigate("other_capability", "inspect_controls")
            .unwrap();
        observation(
            &mut strategy,
            &mut args,
            "browser_snapshot",
            Some(&json!({"open":true,"snapshot":"Otra capacidad"})),
        );
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "continue"
        );
        prepare_interface(&mut strategy, &mut args);
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "review_required"
        );
        strategy.begin_turn();
        strategy
            .investigate("list_unread", "rename_same_hypothesis")
            .unwrap();
        let duplicate = observation(&mut strategy,&mut args,"browser_snapshot",Some(&json!({"open":true,"snapshot":"Vista de prueba","snapshot_id":999,"page_id":"different_ephemeral_id"}))).unwrap();
        assert_eq!(duplicate["novel"], false);
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "continue"
        );
        review_probe(
            &mut strategy,
            &mut args,
            "Resultado de otra lectura pertinente",
        );
        assert_eq!(
            report_block(&store, job.id, &args, &mut strategy, false).unwrap()["status"],
            "recorded"
        );
    }
    #[test]
    fn historical_findings_reuse_code_but_not_verification_or_other_chats() {
        let (store, request, source) = running_build();
        store
            .transition(source.id, "blocked", "Candidato parcial")
            .unwrap();
        let request = BuildRequest {
            request_key: "next-feature".into(),
            objective: "Añadir otra capacidad de lectura".into(),
            ..request
        };
        let job = store
            .create(
                &request,
                source.trigger_conversation_id,
                source.base_revision,
            )
            .unwrap();
        let result = prior_candidate(&job,&source,|args| {
            assert_eq!(args["action"],"get");
            assert_eq!(args["candidate_id"], format!("job_{}",source.id));
            Ok(json!({"plugin":{"manifest":{"id":source.plugin_id,"origin":source.origin,"functions":[]},"revision":7,"verified":{"old":{"revision":7}}}}))
        }).unwrap();
        assert_eq!(result["verification_current"], false);
        assert!(result["candidate"]["plugin"]["manifest"].is_object());
        assert!(result["candidate"]["plugin"]["verified"].is_null());
        for field in ["chat", "plugin", "origin", "future"] {
            let mut other = source.clone();
            match field {
                "chat" => other.trigger_conversation_id += 1,
                "plugin" => other.plugin_id = "another_plugin".into(),
                "origin" => other.origin = "https://other.example".into(),
                _ => other.id = job.id,
            }
            assert!(
                prior_candidate(&job, &other, |_| panic!(
                    "No debe consultar un candidato fuera de alcance"
                ))
                .is_err()
            );
        }
    }
    struct TestJournal;
    impl BuildJournal for TestJournal {
        fn origin(&self) -> Result<i64> {
            Ok(7)
        }
        fn exists(&self, _: i64) -> Result<bool> {
            Ok(true)
        }
        fn target(&self, conversation_id: i64) -> Result<gennie_llm::delegation::Origin> {
            Ok(gennie_llm::delegation::Origin {
                conversation_id,
                bot_id: "gennie".into(),
                epoch: 1,
                provider_thread: None,
            })
        }
        fn deliver(&self, _update: &gennie_llm::delegation::Update) -> Result<()> {
            Ok(())
        }
    }
    #[test]
    fn confirmed_deletion_waits_while_other_operation_remains_busy() {
        let attempts = std::cell::Cell::new(0);
        let result = wait_for_browser_delete(
            || {
                attempts.set(attempts.get() + 1);
                if attempts.get() <= 3 {
                    Err(Box::new(gennie_browser::BusyError))
                } else {
                    Ok(json!({"status":"deleted"}))
                }
            },
            || false,
        )
        .unwrap();
        assert_eq!(attempts.get(), 4);
        assert_eq!(result["status"], "deleted");
        attempts.set(0);
        let stopped = wait_for_browser_delete(
            || {
                attempts.set(attempts.get() + 1);
                Err(Box::new(gennie_browser::BusyError))
            },
            || attempts.get() >= 1,
        );
        assert!(stopped.is_err());
        assert_eq!(attempts.get(), 1);
    }
    #[test]
    fn deletion_does_not_retry_error_after_possible_send() {
        let mut calls = 0;
        assert!(
            wait_for_browser_delete(
                || {
                    calls += 1;
                    Err("error sin confirmar".into())
                },
                || false
            )
            .is_err()
        );
        assert_eq!(calls, 1);
    }
    #[test]
    fn deletion_stops_only_idle_owned_builder_without_waiting_for_browser() {
        let (store, template, job) = running_build();
        let other = store
            .create(
                &BuildRequest {
                    request_key: "other".into(),
                    plugin_id: "other_plugin".into(),
                    ..template
                },
                7,
                0,
            )
            .unwrap();
        let root = std::env::temp_dir().join("gennie-delete-owned-test");
        let browser = gennie_browser::BrowserModule::new(root.clone());
        let module = PluginsModule::new(
            store.0.clone(),
            browser.controller(),
            Arc::new(TestJournal),
            crate::AgentSettings::shared(Arc::new(|| Ok(Settings::default()))),
            root.join("unused"),
            root,
        );
        let controller = module.controller();
        controller.0.enabled.store(true, Ordering::Release);
        *controller.0.active.lock().unwrap() = Some((
            job.id,
            gennie_llm::codex::builder::BuilderControl::default(),
        ));
        let in_flight = controller.0.builder_tool_calls.lock().unwrap();
        controller
            .cancel_owned_builder_when_idle(&job.plugin_id)
            .unwrap();
        assert_eq!(store.get(job.id).unwrap().state, "running");
        drop(in_flight);
        controller
            .cancel_owned_builder_when_idle(&job.plugin_id)
            .unwrap();
        assert_eq!(store.get(job.id).unwrap().state, "cancelled");
        assert_eq!(store.get(other.id).unwrap().state, "queued");
        assert!(controller.has_active_builder_for(&job.plugin_id).unwrap());
        *controller.0.active.lock().unwrap() = None;
        assert!(!controller.has_active_builder_for(&job.plugin_id).unwrap());
    }
    #[test]
    fn deleting_a_plugin_retires_its_blocked_job_but_preserves_history() {
        let (store, request_template, job) = running_build();
        let other = store
            .create(
                &BuildRequest {
                    request_key: "other-job".into(),
                    plugin_id: "other_plugin".into(),
                    ..request_template
                },
                7,
                0,
            )
            .unwrap();
        store
            .transition(job.id, "blocked", "Revisión bloqueada")
            .unwrap();
        store
            .transition(other.id, "running", "Trabajo independiente")
            .unwrap();
        let root = std::env::temp_dir().join("gennie-delete-no-runtime");
        let browser = gennie_browser::BrowserModule::new(root.clone());
        let module = PluginsModule::new(
            store.0.clone(),
            browser.controller(),
            Arc::new(TestJournal),
            crate::AgentSettings::shared(Arc::new(|| Ok(Settings::default()))),
            root.join("unused-helper"),
            root,
        );
        let controller = module.controller();
        controller.0.mcp.start().unwrap();
        controller.0.enabled.store(true, Ordering::Release);
        *controller.0.active.lock().unwrap() = Some((
            other.id,
            gennie_llm::codex::builder::BuilderControl::default(),
        ));
        let request = json!({"plugin_id":job.plugin_id});
        controller
            .cancel_owned_builder_when_idle(&job.plugin_id)
            .unwrap();
        assert_eq!(store.get(other.id).unwrap().state, "running");
        assert_eq!(
            controller.0.active.lock().unwrap().as_ref().unwrap().0,
            other.id
        );
        controller
            .catalogue_changed(&request, &json!({"status":"revision_conflict"}))
            .unwrap();
        assert_eq!(store.get(job.id).unwrap().state, "blocked");
        controller
            .catalogue_changed(&request, &json!({"status":"deleted"}))
            .unwrap();
        let saved = store.get(job.id).unwrap();
        assert_eq!(saved.state, "cancelled");
        assert_eq!(store.get(other.id).unwrap().state, "running");
        assert_eq!(
            controller.0.active.lock().unwrap().as_ref().unwrap().0,
            other.id
        );
        assert!(
            saved
                .events
                .iter()
                .any(|event| event.message == "Revisión bloqueada")
        );
    }
    #[test]
    fn catalogue_keeps_jobs_when_browser_metadata_is_busy_or_unavailable() {
        let (store, _, job) = running_build();
        let root = std::env::temp_dir().join("gennie-catalogue-no-runtime");
        let browser = gennie_browser::BrowserModule::new(root.clone());
        let module = PluginsModule::new(
            store.0.clone(),
            browser.controller(),
            Arc::new(TestJournal),
            crate::AgentSettings::shared(Arc::new(|| Ok(Settings::default()))),
            root.join("unused-helper"),
            root,
        );
        let controller = module.controller();
        controller.0.mcp.start().unwrap();
        controller.0.enabled.store(true, Ordering::Release);
        let busy = controller
            .catalogue_with(|| Err(Box::new(gennie_browser::BusyError)))
            .unwrap();
        assert_eq!(busy["jobs"][0]["id"], job.id);
        assert_eq!(busy["jobs"][0]["state"], "running");
        assert_eq!(busy["catalogue_status"], "busy");
        assert!(busy["plugins"].is_null());
        let failed = controller
            .catalogue_with(|| Err("Falta preparar el navegador".into()))
            .unwrap();
        assert_eq!(failed["jobs"][0]["id"], job.id);
        assert_eq!(failed["catalogue_status"], "unavailable");
        assert!(failed["catalogue_error"].is_string());
        let recovered = controller
            .catalogue_with(|| Ok(json!({"plugins":[]})))
            .unwrap();
        assert_eq!(recovered["catalogue_status"], "ready");
        assert_eq!(recovered["plugins"], json!([]));
        assert!(recovered["catalogue_error"].is_null());
        store.0.with_connection(|c| {
            c.execute("INSERT INTO plugin_mcp_sources(id,document) VALUES('broken','{\"id\":\"broken\",\"name\":42}')",[])?;
            Ok(())
        }).unwrap();
        let partial = controller
            .catalogue_with(|| Ok(json!({"plugins":[]})))
            .unwrap();
        assert_eq!(partial["jobs"][0]["id"], job.id);
        assert_eq!(partial["catalogue_status"], "ready");
        assert_eq!(partial["mcp_catalogue_status"], "unavailable");
        assert!(partial["mcp_sources"].is_null());
        assert!(partial["mcp_catalogue_error"].is_string());
    }
    #[test]
    fn scoped_service_request_reaches_browser_without_expanding_page_navigation() {
        let (store, _, job) = running_build();
        let root = std::env::temp_dir().join("gennie-service-no-runtime");
        let browser =
            gennie_browser::BrowserModule::new(root.clone()).with_database(store.0.clone());
        store
            .0
            .migrate("browser", gennie_core::AppModule::migrations(&browser))
            .unwrap();
        browser.controller().set_automation_allowed(true);
        let module = PluginsModule::new(
            store.0.clone(),
            browser.controller(),
            Arc::new(TestJournal),
            crate::AgentSettings::shared(Arc::new(|| Ok(Settings::default()))),
            root.join("unused-helper"),
            root,
        );
        let controller = module.controller();
        controller.0.mcp.start().unwrap();
        controller.0.enabled.store(true, Ordering::Release);
        let tools = scoped_tools(
            &controller,
            &job,
            "unused-page",
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(strategy::BuildStrategy::default())),
        );
        assert!(
            tools
                .iter()
                .any(|t| t.definition["name"] == "browser_screenshot"),
            "El constructor necesita capturas visuales de su propia pestaña"
        );
        assert!(
            tools
                .iter()
                .any(|t| t.definition["name"] == "plugin_build_findings"),
            "El constructor debe poder recuperar hallazgos de candidatos anteriores"
        );
        let findings = tools
            .iter()
            .find(|t| t.definition["name"] == "plugin_build_findings")
            .unwrap();
        assert_eq!(
            (findings.call)(json!({"action":"list"}), gennie_mcp::CallContext::default()).unwrap()
                ["jobs"],
            json!([])
        );
        assert!(
            (findings.call)(
                json!({"action":"get","job_id":job.id}),
                gennie_mcp::CallContext::default()
            )
            .is_err()
        );
        let request = tools
            .iter()
            .find(|t| t.definition["name"] == "browser_request")
            .unwrap();
        let mut args = json!({"url":"https://api.example.com/items", "http_method":"GET"});
        assert!(
            (request.call)(args.clone(), gennie_mcp::CallContext::default())
                .unwrap_err()
                .to_string()
                .contains("service_purpose")
        );
        args["service_purpose"] =
            json!("Consultar la API documentada para el mismo objetivo de example.com");
        args["documentation_url"] = json!("https://docs.example.com/items");
        gennie_browser::validate_arguments(&request.definition["inputSchema"], &args).unwrap();
        // Se supera la política del constructor y llega al navegador desactivado de este fixture.
        // No se inicia Node, no hay red y no se presupone autenticación real en la API.
        assert!(
            (request.call)(args.clone(), gennie_mcp::CallContext::default())
                .unwrap_err()
                .to_string()
                .contains("módulo de navegador está desactivado")
        );
        let navigate = tools
            .iter()
            .find(|t| t.definition["name"] == "browser_navigate")
            .unwrap();
        assert!(
            (navigate.call)(
                json!({"url":"https://api.example.com/items"}),
                gennie_mcp::CallContext::default()
            )
            .unwrap_err()
            .to_string()
            .contains("solo puede navegar")
        );
        args["http_method"] = json!("POST");
        assert!((request.call)(args.clone(), gennie_mcp::CallContext::default()).is_err());
        args["http_method"] = json!("GET");
        for url in [
            "http://api.example.com/items",
            "https://user:secret@api.example.com/items",
        ] {
            args["url"] = json!(url);
            assert!((request.call)(args.clone(), gennie_mcp::CallContext::default()).is_err());
        }
        assert_eq!(store.get(job.id).unwrap().state, "running");
    }
    #[test]
    fn report_tool_reviews_human_intervention_and_does_not_pause_for_pending_work() {
        let (store, _, job) = running_build();
        let root = std::env::temp_dir().join("gennie-report-no-runtime");
        let browser =
            gennie_browser::BrowserModule::new(root.clone()).with_database(store.0.clone());
        store
            .0
            .migrate("browser", gennie_core::AppModule::migrations(&browser))
            .unwrap();
        let module = PluginsModule::new(
            store.0.clone(),
            browser.controller(),
            Arc::new(TestJournal),
            crate::AgentSettings::shared(Arc::new(|| Ok(Settings::default()))),
            root.join("unused-helper"),
            root,
        );
        let controller = module.controller();
        let calls = Arc::new(AtomicU64::new(0));
        let strategy = Arc::new(Mutex::new(strategy::BuildStrategy::default()));
        strategy.lock().unwrap().begin_turn();
        let tools = scoped_tools(
            &controller,
            &job,
            "unused-page",
            calls.clone(),
            Arc::new(AtomicBool::new(false)),
            strategy.clone(),
        );
        let report = tools
            .iter()
            .find(|t| t.definition["name"] == "plugin_build_report")
            .unwrap();
        for _ in 0..205 {
            store.report(job.id, "Avance histórico").unwrap();
        }
        assert_eq!(
            (report.call)(
                json!({"state":"progress","message":"Avance nuevo"}),
                gennie_mcp::CallContext::default()
            )
            .unwrap()["status"],
            "recorded"
        );
        assert_eq!(store.get(job.id).unwrap().summary, "Avance nuevo");
        let mut args = json!({"state":"waiting_user","message":"Necesito intervención"});
        assert_eq!(
            (report.call)(args.clone(), gennie_mcp::CallContext::default()).unwrap()["status"],
            "continue"
        );
        args["blocker"] = json!({"kind":"work_remaining","capability":"read_thread","evidence":"Hay casos sin probar","next_step":"Ampliar el código"});
        assert_eq!(
            (report.call)(args.clone(), gennie_mcp::CallContext::default()).unwrap()["status"],
            "continue"
        );
        assert_eq!(store.get(job.id).unwrap().state, "running");
        prepare_interface(&mut strategy.lock().unwrap(), &mut args);
        args["blocker"]["required_outcome"] = json!("Resultado solicitado");
        args["blocker"]["outcome_status"] = json!("unmet");
        for kind in ["permission_required", "user_action_required"] {
            args["blocker"]["kind"] = json!(kind);
            gennie_browser::validate_arguments(&report.definition["inputSchema"], &args).unwrap();
            assert_eq!(
                (report.call)(args.clone(), gennie_mcp::CallContext::default()).unwrap()["status"],
                "review_required"
            );
        }
        {
            let mut review = strategy.lock().unwrap();
            review.begin_turn();
            review_probe(
                &mut review,
                &mut args,
                "Confirmación nueva del acceso requerido",
            );
        }
        calls.store(80, Ordering::Release);
        assert_eq!(
            (report.call)(args.clone(), gennie_mcp::CallContext::default()).unwrap()["status"],
            "continue"
        );
        assert_eq!(store.get(job.id).unwrap().state, "running");
        calls.store(0, Ordering::Release);
        assert_eq!(
            (report.call)(args, gennie_mcp::CallContext::default()).unwrap()["status"],
            "recorded"
        );
        assert_eq!(store.get(job.id).unwrap().state, "waiting_user");
        // Un reporte tardío nunca reactiva una cancelación.
        store.transition(job.id, "cancelled", "Cancelado").unwrap();
        assert!(
            (report.call)(
                json!({"state":"blocked","message":"Tardío"}),
                gennie_mcp::CallContext::default()
            )
            .is_err()
        );
        assert_eq!(store.get(job.id).unwrap().state, "cancelled");
    }
    #[test]
    fn copies_only_manifest_to_new_candidate_and_rejects_other_origins() {
        let job: Job = serde_json::from_value(json!({
            "id": 8, "plugin_id":"mail", "origin":"https://example.com", "objective":"Leer", "trigger_conversation_id":7,
            "base_revision":0, "refresh_base":false, "retry_of":3, "state":"running", "attempts":0, "max_attempts":4,
            "max_seconds":600, "spent_seconds":0, "thread_id":null, "summary":"", "created_at":"", "updated_at":"", "events":[]
        })).unwrap();
        let mut requests = Vec::new();
        assert!(copy_retry_candidate(&job, 3, |request| {
            requests.push(request.clone());
            Ok(if request["action"] == "get" { json!({"plugin":{"manifest":{"id":"mail","origin":"https://example.com"},"verified":{"list":{"revision":1}}}}) } else { json!({"status":"saved"}) })
        }).unwrap());
        assert_eq!(requests[0]["candidate_id"], "job_3");
        assert_eq!(requests[1]["candidate_id"], "job_8");
        assert_eq!(requests[1]["expected_revision"], 0);
        assert!(requests[1].get("verified").is_none());
        assert!(
            copy_retry_candidate(&job, 3, |_| Ok(
                json!({"plugin":{"manifest":{"id":"mail","origin":"https://other.example"}}})
            ))
            .is_err()
        );
        assert!(
            !copy_retry_candidate(&job, 3, |_| Ok(json!({"status":"plugin_not_found"}))).unwrap()
        );
    }
}
