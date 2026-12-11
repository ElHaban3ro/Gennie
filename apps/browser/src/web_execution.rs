//! Un solo paso con reserva durable para todos los consumidores de recetas web.
use super::*;
impl Controller {
    pub fn recent_candidate_failures(&self, plugin: &str, job: i64) -> Result<Vec<Value>> {
        self.attempt_store()?
            .candidate_failures(plugin, &format!("job_{job}"))
    }

    /// Inspecciona el recibo exacto y solo reconcilia efectos con evidencia verificable.
    pub fn inspect_web_attempt(
        &self,
        plugin: &str,
        id: i64,
        revision: i64,
        candidate_scope: Option<&str>,
        context: gennie_mcp::CallContext,
    ) -> Result<Value> {
        context.check()?;
        if !self.inner.automation_allowed.load(Ordering::Acquire) {
            return Err(AutomationPermissionRequired.into());
        }
        let store = self.attempt_store()?;
        let Some(attempt) = store.get(plugin, id, revision)?.filter(|attempt| {
            candidate_scope.is_none_or(|candidate| attempt["candidate_id"] == candidate)
        }) else {
            return Ok(json!({"status":"attempt_not_found","executed":false}));
        };
        if attempt["state"] != "uncertain" {
            return Ok(json!({"status":attempt["state"],"attempt":attempt,"executed":false}));
        }
        if store.gmail_evidence(id)?.is_some() {
            let mut result = self.automate_with_context(
                json!({"method":"gmail_reconcile","attempt_id":id}),
                context,
            )?;
            result["attempt"] = store.get(plugin, id, revision)?.unwrap_or(attempt);
            return Ok(result);
        }
        let mut request = json!({"method":"plugins","action":"get","plugin_id":plugin});
        if let Some(candidate) = attempt["candidate_id"].as_str() {
            request["method"] = json!("candidate");
            request["candidate_id"] = json!(candidate);
        }
        let record = self.automate_with_context(request, context)?;
        let recipe = if record["plugin"]["revision"] == revision
            && record["plugin"]["manifest"]["id"] == plugin
        {
            record["plugin"]["manifest"]["functions"]
                .as_array()
                .and_then(|functions| functions.iter().find(|f| f["name"] == attempt["tool"]))
                .map(|function| {
                    let workflow = &function["workflow"];
                    json!({
                        "transport":function["transport"],
                        "declared_read_only":function["read_only"] == true,
                        "browser_startup":workflow["startup"] == "browser",
                        "declares_interaction_post":workflow["requests"].as_array().is_some_and(|rules| {
                            rules.iter().any(|rule| rule["phase"] == "interaction")
                        })
                    })
                })
        } else {
            None
        };
        let attempt = store.get(plugin, id, revision)?.unwrap_or(attempt);
        let status = if attempt["state"] == "uncertain" {
            "effect_unconfirmed"
        } else {
            attempt["state"].as_str().unwrap_or("attempt_not_found")
        };
        Ok(
            json!({"status":status,"attempt":attempt,"recipe":recipe,"executed":false,
            "automatic_evidence":false,
            "instruction":"La configuración describe lo que la receta permitía. No acredita qué solicitudes salieron ni qué ocurrió. Usa observaciones independientes autorizadas. Si el usuario pide expresamente continuar pese a la incertidumbre, el bot puede cerrar como desconocido desde el chat; no repitas la operación."}),
        )
    }

    pub(super) fn review_gmail_attempt(
        &self,
        id: i64,
        session: &process::Session,
        context: &gennie_mcp::CallContext,
    ) -> Result<Value> {
        let store = self.attempt_store()?;
        let Some(evidence) = store.gmail_evidence(id)? else {
            return Ok(
                json!({"status":"review_required","message":"No hay evidencia previa suficiente para comprobar este intento automáticamente."}),
            );
        };
        let mut request = json!({"method":if evidence["candidate_id"].is_string() {"candidate"} else {"plugin_run"}, "action":"gmail_review", "plugin_id":evidence["plugin_id"], "function_name":evidence["function_name"], "expected_revision":evidence["revision"], "arguments":{"id":evidence["thread_id"]}, "gmail_evidence":evidence});
        if evidence["candidate_id"].is_string() {
            request["candidate_id"] = evidence["candidate_id"].clone();
        }
        let observation = decode_response(session.request_with_context(&request, context)?)?;
        if observation["status"] == "applied" {
            store.reconcile_gmail(id, "applied")?;
            self.execution_changed();
            Ok(
                json!({"status":"reviewed","resolution":"applied","method":"automatic","attempt_id":id,"executed":false}),
            )
        } else {
            Ok(
                json!({"status":"review_required","attempt_id":id,"executed":false,"message":"No se pudo confirmar el efecto completo en la misma cuenta; el intento sigue bloqueado."}),
            )
        }
    }
    pub(super) fn attempt_store(&self) -> Result<attempts::Store> {
        self.inner
            .attempts
            .lock()
            .map_err(|_| "Diario web inválido")?
            .clone()
            .ok_or_else(|| "El diario de ejecución web no está disponible".into())
    }
    pub fn execution_revision(&self) -> u64 {
        self.inner.execution_revision.load(Ordering::Acquire)
    }
    pub(super) fn execution_changed(&self) {
        self.inner.execution_revision.fetch_add(1, Ordering::AcqRel);
    }
    fn web_attempt_active(&self, attempt: &Value) -> bool {
        attempt["state"] == "running"
            && attempt["id"].as_i64() == Some(self.inner.active_web.load(Ordering::Acquire))
    }
    pub fn web_attempts(&self, plugin: &str, after: Option<i64>) -> Result<Value> {
        let mut page = self.attempt_store()?.page(plugin, after)?;
        for attempt in page["attempts"].as_array_mut().unwrap() {
            attempt["active"] = json!(self.web_attempt_active(attempt));
            if attempt["state"] == "running" && attempt["active"] != true {
                attempt["state"] = json!("uncertain");
                attempt["reason"] = json!("completion_unrecorded");
            }
        }
        page["status"] = json!("ready");
        page["recent_reviews"] = json!(self.attempt_store()?.reviews(plugin)?);
        Ok(page)
    }
    /// Revalida la receta publicada sin abrir su sitio. Una consulta siguiente
    /// conserva el diario del intento anterior aunque su resultado se haya perdido.
    pub fn recover_web_observation(
        &self,
        plugin: &str,
        function: &str,
        revision: i64,
        arguments: &Value,
        attempt: Option<i64>,
    ) -> Result<bool> {
        let prepared = self.automate(json!({
            "method":"plugin_run", "action":"inspect_read", "plugin_id":plugin,
            "function_name":function, "expected_revision":revision, "arguments":arguments
        }))?;
        if prepared["status"] != "ready"
            || prepared["executed"] != false
            || prepared["plugin_id"] != plugin
            || prepared["function_name"] != function
            || prepared["revision"] != revision
            || !is_controlled_read_preflight(&prepared)
        {
            return Ok(false);
        }
        let Ok(_execution) = self.inner.web_execution_gate.try_lock() else {
            return Ok(false);
        };
        let store = self.attempt_store()?;
        if let Some(id) = attempt {
            if !store.close_interrupted_observation(plugin, function, revision, id)? {
                return Ok(false);
            }
            self.execution_changed();
        }
        Ok(store
            .pending_with_activity(plugin, Some(function), |_| false)?
            .is_none())
    }
    /// Operación humana local; no la publica ningún inventario de herramientas.
    pub fn reconcile_web(
        &self,
        plugin: &str,
        id: i64,
        revision: i64,
        resolution: &str,
    ) -> Result<Value> {
        let _guard = self
            .inner
            .session
            .try_lock()
            .map_err(|_| "El navegador sigue trabajando; espera antes de revisar")?;
        if !self.inner.enabled.load(Ordering::Acquire) {
            return Err("El módulo de navegador está desactivado".into());
        }
        let _execution = self
            .inner
            .web_execution_gate
            .try_lock()
            .map_err(|_| "El navegador sigue trabajando; espera antes de revisar")?;
        self.attempt_store()?
            .reconcile(plugin, id, revision, resolution)?;
        self.execution_changed();
        Ok(json!({"status":"reviewed","executed":false}))
    }
    /// Cierre local explícito sin atribuir el efecto; mantiene en cuarentena el programa antiguo.
    pub fn close_unconfirmed_web(&self, plugin: &str, id: i64, revision: i64) -> Result<Value> {
        let _guard = self
            .inner
            .session
            .try_lock()
            .map_err(|_| "El navegador sigue trabajando; espera antes de revisar")?;
        if !self.inner.enabled.load(Ordering::Acquire) {
            return Err("El módulo de navegador está desactivado".into());
        }
        let _execution = self
            .inner
            .web_execution_gate
            .try_lock()
            .map_err(|_| "El navegador sigue trabajando; espera antes de revisar")?;
        self.attempt_store()?
            .close_unconfirmed(plugin, id, revision)?;
        self.execution_changed();
        Ok(json!({"status":"closed_unconfirmed","executed":false}))
    }
    pub(super) fn web_gate(&self, request: &Value) -> Result<Option<Value>> {
        let guarded = matches!(
            request["method"].as_str(),
            Some("plugin_run" | "candidate" | "plugins")
        ) && matches!(
            request["action"].as_str(),
            Some("run" | "verify" | "prepare" | "save" | "delete" | "promote" | "import")
        );
        if !guarded {
            return Ok(None);
        }
        let plugin = if request["action"] == "import" {
            request["new_id"].as_str().or_else(|| {
                request
                    .pointer("/package/manifest/id")
                    .and_then(Value::as_str)
            })
        } else {
            request["plugin_id"]
                .as_str()
                .or_else(|| request.pointer("/manifest/id").and_then(Value::as_str))
        };
        let Some(plugin) = plugin else {
            return Ok(None);
        };
        let store = self.attempt_store()?;
        let executing = matches!(
            request["action"].as_str(),
            Some("run" | "verify" | "prepare")
        );
        let function = if executing {
            request["function_name"].as_str()
        } else {
            None
        };
        if executing && function.is_none() {
            return Ok(None);
        }
        let pending = store
            .pending_with_activity(plugin, function, |attempt| self.web_attempt_active(attempt))?;
        if let Some(attempt) = pending {
            let message = if attempt["active"] == true {
                "La función ya se está ejecutando. Espera a que termine el intento en curso."
            } else {
                "Comprueba el efecto y revisa el intento en Plugins antes de repetir esa función o modificar el plugin."
            };
            return Ok(Some(
                json!({"status":"review_required","executed":false,"review_required":true,"plugin_id":plugin,"plugin_name":attempt["server_name"],"function_name":request["function_name"],"attempt":attempt,"message":message}),
            ));
        }
        Ok(None)
    }
    pub(super) fn web_metadata(&self, mut value: Value) -> Result<Value> {
        if let Some(records) = value["plugins"].as_array_mut() {
            for record in records {
                self.record_metadata(record)?;
            }
        }
        if let Some(record) = value.get_mut("plugin") {
            self.record_metadata(record)?;
        }
        Ok(value)
    }
    fn record_metadata(&self, record: &mut Value) -> Result<()> {
        let Some(id) = record
            .pointer("/manifest/id")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return Ok(());
        };
        let page = self.web_attempts(&id, None)?;
        record["web_recent_reviews"] = page["recent_reviews"].clone();
        record["web_pending"] = page;
        Ok(())
    }
    pub(super) fn execute_web(
        &self,
        request: &Value,
        session: &process::Session,
        context: &gennie_mcp::CallContext,
    ) -> Result<(Value, bool)> {
        let mut preflight = request.clone();
        preflight["operation"] = request["action"].clone();
        preflight["action"] = json!("preflight");
        let mut prepared = decode_response(session.request_with_context(&preflight, context)?)?;
        if prepared["status"] != "ready" {
            return Ok((prepared, false));
        }
        if prepared["plugin_id"] != request["plugin_id"]
            || prepared["function_name"] != request["function_name"]
            || prepared["revision"] != request["expected_revision"]
            || prepared["executed"] != false
        {
            return Err("La comprobación previa no corresponde a esta función web".into());
        }
        let store = self.attempt_store()?;
        if store.quarantined(
            prepared["plugin_id"].as_str().unwrap_or_default(),
            prepared["function_name"].as_str().unwrap_or_default(),
        )? && !is_controlled_read_preflight(&prepared)
        {
            return Ok((
                json!({"status":"quarantined_recipe","executed":false,"message":"El resultado anterior sigue sin confirmarse. No repitas ese programa; usa una lectura controlada o una revisión humana con evidencia."}),
                false,
            ));
        }
        if prepared["transport"] == "program" {
            return Ok((
                json!({"status":"migration_required","executed":false,"message":"Esta función anterior debe convertirse a pasos controlados antes de ejecutarse."}),
                false,
            ));
        }
        if prepared["transport"] == "gmail_archive" {
            let mut observation = request.clone();
            observation["action"] = json!("gmail_evidence");
            if let Some(fields) = observation.as_object_mut() {
                fields.remove("observed_body_hash");
            }
            let evidence = decode_response(session.request_with_context(&observation, context)?)?;
            if evidence["status"] == "ready" {
                prepared["gmail_evidence"] = evidence;
            } else if request["observed_body_hash"].is_string() {
                return Ok((
                    json!({"status":"archive_not_started","executed":false,
                    "message":"No se pudo corroborar que la conversación siga en Recibidos."}),
                    false,
                ));
            }
        }
        context.check()?;
        let reserved = store.reserve_and_publish(
            &prepared,
            request["action"].as_str().ok_or("Falta operación web")?,
            request["candidate_id"].as_str(),
            |id| self.inner.active_web.store(id, Ordering::Release),
        )?;
        struct Active<'a>(&'a AtomicI64);
        impl Drop for Active<'_> {
            fn drop(&mut self) {
                self.0.store(0, Ordering::Release);
            }
        }
        let _active = Active(&self.inner.active_web);
        self.execution_changed();
        // Vincula la ejecución al tipo comprobado antes de crear la reserva.
        let mut execution_request = request.clone();
        execution_request["debug_attempt"] = reserved["id"].clone();
        execution_request["checked_transport"] = prepared["transport"].clone();
        if prepared["observation_only"].is_boolean() {
            execution_request["checked_observation_only"] = prepared["observation_only"].clone();
        }
        if prepared["guarded_workflow_steps"].is_boolean() {
            execution_request["checked_guarded_workflow_steps"] =
                prepared["guarded_workflow_steps"].clone();
        }
        if prepared["gmail_evidence"].is_object() {
            execution_request["gmail_evidence"] = prepared["gmail_evidence"].clone();
        }
        let started = std::time::Instant::now();
        let result = session
            .request_with_context(&execution_request, context)
            .and_then(decode_response);
        let discard = result.is_err();
        let reason = match &result {
            _ if context.is_cancelled() => "transport_error",
            Ok(v) if v["status"] == "ok" => "reported_success",
            Ok(_) => "reported_failure",
            Err(_) => "transport_error",
        };
        let mut diagnostic = result
            .as_ref()
            .ok()
            .and_then(|value| value["diagnostic"].as_object())
            .cloned()
            .unwrap_or_default();
        if reason != "reported_success" {
            diagnostic.insert(
                "elapsed_ms".into(),
                json!(started.elapsed().as_millis() as u64),
            );
            if let Some(status) = result.as_ref().ok().and_then(|value| value.get("status")) {
                diagnostic.entry("cause").or_insert_with(|| status.clone());
            } else if result
                .as_ref()
                .is_err_and(|error| error.is::<process::BrowserResponseTimeout>())
            {
                diagnostic.insert("cause".into(), json!("browser_response_timeout"));
            }
            if let Some(status) = result
                .as_ref()
                .ok()
                .and_then(|value| value.get("screenshot_status"))
            {
                diagnostic.insert("screenshot_status".into(), status.clone());
            }
            if let Some(stage) = diagnostic.get("stage").cloned() {
                diagnostic.entry("step_stage").or_insert(stage);
            }
        }
        let not_started = !context.is_cancelled()
            && result.as_ref().is_ok_and(|v| {
                (v["executed"] == false
                    && v["diagnostic"]["phase"] == "prepare"
                    && prepared["transport"] != "program")
                    || (prepared["transport"] == "sequence" && v["input_started"] == false)
            });
        // Una respuesta confirmada tras la carga autenticada puede acreditar un fallo
        // dentro de los pasos protegidos. Una pérdida de transporte sigue siendo incierta.
        let guarded_failure = !context.is_cancelled()
            && matches!(
                prepared["transport"].as_str(),
                Some("sequence" | "read_flow")
            )
            && prepared["guarded_workflow_steps"] == true
            && result.as_ref().is_ok_and(|value| {
                value["guarded_steps_failure"] == true
                    && matches!(
                        value["diagnostic"]["phase"].as_str(),
                        Some("action" | "read")
                    )
            });
        let saved = store.finish_with_outcome(
            reserved["id"].as_i64().unwrap(),
            reason,
            Some(&Value::Object(diagnostic)),
            not_started || guarded_failure,
        );
        self.execution_changed();
        let observation = is_controlled_read_preflight(&prepared);
        let mut uncertain =
            (reason != "reported_success" && !observation && !not_started && !guarded_failure)
                || saved.is_err();
        let mut value=result.unwrap_or_else(|_| if observation { json!({"status":"observation_failed","message":"No se pudo leer la página abierta; el resultado no está disponible."}) } else { json!({"status":"result_uncertain","message":"El navegador dejó de confirmar la operación; comprueba su efecto antes de repetirla."}) });
        let mut attempt = saved.unwrap_or(reserved);
        if uncertain
            && !context.is_cancelled()
            && attempt["state"] == "uncertain"
            && let Some(evidence) = store.gmail_evidence(attempt["id"].as_i64().unwrap())?
        {
            let mut review = request.clone();
            review["action"] = json!("gmail_review");
            review["gmail_evidence"] = evidence;
            if let Ok(response) = session
                .request_with_context(&review, context)
                .and_then(decode_response)
            {
                // Un efecto visible se confirma; la ausencia puede ser un efecto demorado.
                if response["status"] == "applied"
                    && store
                        .reconcile_gmail(attempt["id"].as_i64().unwrap(), "applied")
                        .is_ok()
                {
                    attempt["state"] = json!("reviewed");
                    attempt["resolution"] = json!("applied");
                    value["status"] = if request["action"] == "run" {
                        json!("ok")
                    } else {
                        json!("auto_reviewed")
                    };
                    value["automatic_review"] = json!("applied");
                    value["message"] = json!(
                        "Se comprobó que la conversación está archivada y conserva su estado de lectura."
                    );
                    uncertain = false;
                    self.execution_changed();
                }
            }
        }
        if observation && !uncertain && value["status"] == "result_uncertain" {
            value["status"] = json!("observation_failed");
            value["message"] = json!(
                "La consulta no terminó. Revisa la causa y corrige la lectura antes de verificarla otra vez."
            );
        }
        attempt["active"] = json!(false);
        if attempt["state"] == "running" {
            attempt["state"] = json!("uncertain");
            value["status"] = json!("result_uncertain");
        }
        if guarded_failure && !uncertain {
            value["guarded_steps_failure"] = json!(true);
        } else if let Some(result) = value.as_object_mut() {
            result.remove("guarded_steps_failure");
        }
        value["executed"] = json!(!not_started);
        value["review_required"] = json!(uncertain);
        value["web_attempt_id"] = attempt["id"].clone();
        value["attempt"] = attempt;
        value["plugin_id"] = prepared["plugin_id"].clone();
        value["plugin_name"] = prepared["plugin_name"].clone();
        value["function_name"] = prepared["function_name"].clone();
        value["revision"] = prepared["revision"].clone();
        Ok((value, discard))
    }
}
