mod grids;
mod parameters;

use crate::{
    ActivityLog, Artifact, Codex, Generation, Method, Result,
    browser::{CapturedAnalysis, VisualEvidence},
    bundle,
    codex::{BrowserMode, ca2web_prompt},
    runner,
};
use gennie_ca2web::{
    Analysis, CHECK_INSTRUCTIONS, Check, CheckStatus, ListCheck, ListRowType, Status,
};
use gennie_mcp::{CallContext, ContextTool};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::Instant,
};

pub(crate) struct Review {
    pub artifact: Option<Artifact>,
    pub check: Check,
    pub trials: Vec<TrialSummary>,
    pub interaction_attempted: bool,
    pub monitoring_replayed: bool,
}

#[derive(Serialize)]
pub(crate) struct TrialSummary {
    id: usize,
    status: CheckStatus,
    selected: bool,
}

const BASE_TESTS: usize = 3;

#[derive(Default)]
struct Tests {
    attempts: Vec<(Vec<u8>, Review)>,
    interaction_attempted: bool,
    coverage: parameters::Coverage,
    parameter_count: usize,
    repair_allowance: usize,
}

impl Tests {
    fn assess(
        &mut self,
        mut artifact: Artifact,
        mut check: Check,
        parameters: &[gennie_ca2web::Parameter],
        arguments: &Value,
        output: &Value,
    ) -> Review {
        if check.status == CheckStatus::Match && !parameters.is_empty() {
            self.coverage
                .compare(&artifact, parameters, arguments, output, &mut check);
        }
        artifact.functions[0].verified = check.status == CheckStatus::Match;
        review(Some(artifact), check.status, check.detail)
    }

    fn limit(&self) -> usize {
        BASE_TESTS + self.parameter_count + self.repair_allowance
    }

    fn record(&mut self, analysis: Vec<u8>, checked: Review) {
        // Tras una contradicción, otra lectura aislada no debe heredar toda
        // la cobertura que permitió dar la rutina por buena anteriormente.
        if let Some(candidate) = &checked.artifact
            && matches!(
                checked.check.status,
                CheckStatus::Mismatch | CheckStatus::ExecutionFailed | CheckStatus::Inconclusive
            )
        {
            self.coverage.invalidate_success(candidate);
        }
        // Una corrección de código necesita volver a acreditar todos los
        // parámetros, además de la lectura inicial y la de control.
        if self.repair_allowance == 0
            && self.attempts.len() + 1 == self.limit()
            && !self.interaction_attempted
            && checked.artifact.is_some()
            && matches!(
                checked.check.status,
                CheckStatus::ExecutionFailed | CheckStatus::Mismatch | CheckStatus::Inconclusive
            )
        {
            self.repair_allowance = self.parameter_count + 2;
        }
        self.attempts.push((analysis, checked));
    }

    fn can_check_final(&self, delegated: bool, arguments: &Value) -> bool {
        delegated && arguments.is_object() && self.can_test().is_ok()
    }

    fn can_test(&self) -> Result<()> {
        if self.interaction_attempted {
            return Err("La prueba anterior intentó una interacción. Continúa el diagnóstico sin volver a ejecutarla automáticamente.".into());
        }
        if self.attempts.len() >= self.limit() {
            return Err("Ca2Web agotó las pruebas de este intento".into());
        }
        Ok(())
    }

    fn select(&mut self, test_id: usize) -> Result<(Vec<u8>, Review)> {
        let index = test_id
            .checked_sub(1)
            .filter(|index| *index < self.attempts.len())
            .ok_or("La entrega no identifica una prueba de este intento")?;
        let conflict = self.later_conflict(index);
        let last_id = self.attempts.len();
        if test_id < last_id && self.attempts[index].1.check.status == CheckStatus::Inconclusive {
            let last = &self.attempts[last_id - 1].1.check;
            if matches!(
                last.status,
                CheckStatus::ExecutionFailed | CheckStatus::BuildFailed | CheckStatus::Mismatch
            ) {
                // El último intento puede pertenecer a otra versión. No atribuirle
                // ese error al código elegido ni copiar datos del sitio al resumen.
                let detail = format!(
                    "Prueba {test_id} seleccionada sin verificar. Prueba {last_id} · {}. {}",
                    last.status.label(),
                    self.attempts[index].1.check.detail
                );
                self.attempts[index].1.check.detail = detail.chars().take(1200).collect();
            }
        }
        let (analysis, mut selected) = self.attempts.swap_remove(index);
        if let Some(id) = conflict {
            selected.check = Check {
                status: CheckStatus::Inconclusive,
                detail: format!(
                    "La prueba {id} no confirmó la misma rutina después del éxito de la prueba {test_id}. Hay que revisar la discrepancia antes de verificarla."
                ),
            };
            if let Some(artifact) = selected.artifact.as_mut() {
                artifact.functions[0].verified = false;
            }
        }
        Ok((analysis, selected))
    }

    // Cada prueba conserva su resultado histórico. La entrega se decide con
    // toda la evidencia posterior sobre el mismo manifiesto y JavaScript.
    fn later_conflict(&self, index: usize) -> Option<usize> {
        let selected = &self.attempts[index].1;
        if selected.check.status != CheckStatus::Match {
            return None;
        }
        let original = selected.artifact.as_ref()?;
        self.attempts
            .iter()
            .enumerate()
            .skip(index + 1)
            .find_map(|(i, (_, trial))| {
                let other = trial.artifact.as_ref()?;
                (matches!(
                    trial.check.status,
                    CheckStatus::Mismatch
                        | CheckStatus::ExecutionFailed
                        | CheckStatus::Inconclusive
                ) && original.source == other.source
                    && original.functions[0].implementation == other.functions[0].implementation)
                    .then_some(i + 1)
            })
    }

    fn recoverable(&self) -> Option<usize> {
        self.last_match().or_else(|| self.pending_for_retry())
    }

    fn reuse_bundle(&self, submission: &mut Submission) -> Result<()> {
        if submission.bundle.is_object() {
            return Ok(());
        }
        let artifact = submission.bundle.as_u64()
            .and_then(|id| usize::try_from(id).ok())
            .and_then(|id| id.checked_sub(1))
            .and_then(|index| self.attempts.get(index))
            .and_then(|(_, trial)| trial.artifact.as_ref())
            .ok_or("Usa el manifiesto completo o el test_id de una candidata disponible en este intento")?;
        submission.bundle = serde_json::to_value(artifact.script_bundle()?)?;
        Ok(())
    }

    fn pending_for_retry(&self) -> Option<usize> {
        let (_, last) = self.attempts.last()?;
        (!self.interaction_attempted
            && last.check.status == CheckStatus::Inconclusive
            && last.artifact.is_some())
        .then_some(self.attempts.len())
    }

    fn last_match(&self) -> Option<usize> {
        self.attempts
            .iter()
            .enumerate()
            .rposition(|(i, (_, review))| {
                review.check.status == CheckStatus::Match && self.later_conflict(i).is_none()
            })
            .map(|index| index + 1)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TestReceipt {
    test_id: usize,
    blocked_reason: Option<String>,
}

type Delivery = ((Vec<u8>, Review), Option<usize>);

impl TestReceipt {
    fn resolve(self, tests: &mut Tests) -> Result<Delivery> {
        match (self.test_id, self.blocked_reason) {
            (0, Some(reason)) if !reason.trim().is_empty() && reason.chars().count() <= 1200 => {
                let bytes = serde_json::to_vec(&json!({
                    "format":"ca2web-analysis-v1","status":"blocked","analysis":reason,
                    "context":[],"navigation":[],"uncertainties":[],"function":null
                }))?;
                let analysis = gennie_ca2web::decode(&bytes)?;
                Ok(((bytes, blocked_review(&analysis)), None))
            }
            (id, None) if id > 0 => Ok((tests.select(id)?, Some(id))),
            _ => Err(
                "Indica un test_id de este intento o un impedimento concreto con test_id 0".into(),
            ),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    analysis: Value,
    #[serde(default)]
    bundle: Value,
    #[serde(default)]
    arguments: Value,
}

pub(crate) fn generate(
    codex: &Codex,
    common: &str,
    request: &str,
    cancelled: Arc<AtomicBool>,
    activity: &ActivityLog,
) -> Generation {
    let flow = Flow {
        codex: codex.clone(),
        request: request.into(),
        cancelled,
        activity: activity.clone(),
        start: Instant::now(),
        progress: Arc::new(Mutex::new(Instant::now())),
    };
    let common = if let Some((origin, name)) = codex.delegation() {
        format!(
            "{common}\n\nDelegación de Ca2Web Boss. Construye exactamente una función llamada {name} para {origin}. En la prueba solo puedes usar navigate, read, snapshot, find, wait_for, scroll, tabs, history, follow, inspect_popup y select_treeitem. Para cambiar de vista usa una ruta observada o select_treeitem sobre un árbol de selección simple. Si el alcance lo permite, prueba una lista distinta de la inicial y confirma el encabezado antes de leer. Si el sitio requiere una interacción diferente, conserva su implementación para el uso autorizado y declara qué parte queda sin probar. No conviertas la restricción de la prueba en un error permanente del JavaScript. Para una edición ofrece vista previa por defecto y confirmación expresa. Si faltan argumentos autorizados usa arguments: null."
        )
    } else {
        common.to_owned()
    };
    let full_prompt = ca2web_prompt(&common, request);
    activity.operational(
        "Ca2Web",
        "Analizando la vista y generando el JavaScript en la misma sesión",
    );
    let mut selected_review = None;
    let tests = Arc::new(Mutex::new(Tests::default()));
    let outcome = (|| -> Result<_> {
        codex.browser().check_runtime()?;
        let web = codex.browser().serve_analysis(
            activity,
            codex.delegation().map(|(origin, _)| origin),
            |capture| trial_tool(flow.clone(), capture, tests.clone()),
        )?;
        let output = flow.invoke(BrowserMode::Analysis(web, &flow.progress), &full_prompt);
        let mut tests = tests
            .lock()
            .map_err(|_| "Estado de pruebas de Ca2Web inválido")?;
        let (analysis_bytes, selected) = flow.finish(output, &mut tests)?;
        selected_review = Some(selected);
        Ok(analysis_bytes)
    })()
    .map_err(|error| error.to_string());
    Generation {
        method: Method::Ca2Web,
        model: codex.model().into(),
        duration_ms: i64::try_from(flow.start.elapsed().as_millis()).unwrap_or(i64::MAX),
        full_prompt,
        outcome,
        ca2web: selected_review,
    }
}

#[derive(Clone)]
struct Flow {
    codex: Codex,
    request: String,
    cancelled: Arc<AtomicBool>,
    activity: ActivityLog,
    start: Instant,
    progress: Arc<Mutex<Instant>>,
}

fn trial_tool(
    flow: Flow,
    evidence: Arc<Mutex<VisualEvidence>>,
    tests: Arc<Mutex<Tests>>,
) -> ContextTool {
    ContextTool {
        definition: json!({
            "name":"ca2web_test",
            "description":"Prueba la candidata en una pestaña nueva. Para comprobar cada parámetro usa el test_id como bundle y cambia solo ese argumento. Devuelve test_id, veredicto, evidencia y pruebas restantes.",
            "inputSchema":{
                "type":"object",
                "properties":{
                    "analysis":{"type":"object"},
                    "bundle":{"anyOf":[{"type":"object"},{"type":"integer","minimum":1}],"description":"Manifiesto completo o test_id de esta sesión para repetir exactamente el código guardado."},
                    "arguments":{"anyOf":[{"type":"object"},{"type":"null"}]}
                },
                "required":["analysis","bundle","arguments"],
                "additionalProperties":false
            }
        }),
        call: Box::new(move |payload, context| {
            context.check()?;
            let (mut submission, analysis_bytes, analysis) =
                flow.decode_candidate(&serde_json::to_vec(&payload)?)?;
            let mut tests = tests
                .lock()
                .map_err(|_| "Estado de pruebas de Ca2Web inválido")?;
            tests.can_test()?;
            tests.reuse_bundle(&mut submission)?;
            let capture = evidence
                .lock()
                .map_err(|_| "Estado de captura inválido")?
                .capture()
                .ok_or("Captura la vista de destino antes de probar")?;
            let trace = flow.activity.child();
            let number = tests.attempts.len() + 1;
            flow.activity
                .operational("Ca2Web", format!("Prueba {number}"));
            *flow
                .progress
                .lock()
                .map_err(|_| "Reloj de prueba inválido")? = Instant::now();
            let checked =
                flow.complete(submission, &analysis, &capture, context, &trace, &mut tests);
            tests.interaction_attempted = interaction_was_attempted(&trace);
            if let Ok(mut evidence) = evidence.lock() {
                evidence.renew_inspection_budget();
            }
            let label = format!("Prueba {number} · {}", checked.check.status.label());
            flow.activity
                .detail("Ca2Web", &label, &checked.check.detail);
            flow.activity.record("Ca2Web", label);
            let before = tests.repair_allowance;
            tests.record(analysis_bytes, checked);
            *flow
                .progress
                .lock()
                .map_err(|_| "Reloj de prueba inválido")? = Instant::now();
            if tests.repair_allowance > before {
                flow.activity.operational(
                    "Ca2Web",
                    format!(
                        "Se habilitaron {} pruebas para corregir y volver a verificar la función",
                        tests.repair_allowance
                    ),
                );
            }
            let checked = &tests.attempts[number - 1].1;
            let remaining = if tests.interaction_attempted {
                0
            } else {
                tests.limit() - number
            };
            let can_retry = remaining > 0;
            if checked.check.status != CheckStatus::Match {
                let next = if can_retry {
                    "Puede corregir la rutina o reunir más evidencia y volver a probar en esta sesión"
                } else if tests.interaction_attempted {
                    "Reintentos automáticos detenidos tras una interacción"
                } else {
                    "Se agotaron las pruebas de esta función"
                };
                flow.activity.operational("Ca2Web", next);
            }
            let feedback = json!({
                "test_id": number, "check": checked.check, "plugin_available":checked.artifact.is_some(),
                "receipt":{"test_id":number,"blocked_reason":null},
                "operations":trace.snapshot(), "can_retry":can_retry, "tests_remaining":remaining,
                "interaction_attempted":tests.interaction_attempted
            });
            Ok(feedback)
        }),
    }
}

fn interaction_was_attempted(trace: &ActivityLog) -> bool {
    trace.snapshot().iter().any(|entry| {
        entry.source == "Navegador"
            && !entry
                .message
                .split(" · ")
                .next()
                .and_then(|operation| operation.strip_prefix("browser."))
                .is_some_and(gennie_browser::routines::read_only_method)
    })
}

fn prepare_trial(
    submission: Submission,
    analysis: &Analysis,
    capture: &CapturedAnalysis,
) -> std::result::Result<(Artifact, Option<Map<String, Value>>), Check> {
    if analysis.status == Status::Blocked {
        return Err(Check {
            status: CheckStatus::Blocked,
            detail: analysis.analysis.clone(),
        });
    }
    if !capture.inspected {
        return Err(Check {
            status: CheckStatus::NotRun,
            detail: "La vista se capturó, pero el análisis no confirmó ningún elemento del DOM."
                .into(),
        });
    }
    decode_draft(submission, analysis, &capture.origin).map_err(|error| Check {
        status: CheckStatus::BuildFailed,
        detail: error.to_string(),
    })
}

fn blocked_review(analysis: &Analysis) -> Review {
    review(None, CheckStatus::Blocked, &analysis.analysis)
}

impl Flow {
    fn decode_candidate(&self, data: &[u8]) -> Result<(Submission, Vec<u8>, Analysis)> {
        let name = self
            .codex
            .delegation()
            .map(|(_, name)| name)
            .or_else(|| crate::codex::requested_name(&self.request));
        decode_named_submission(data, name)
    }

    fn finish(
        &self,
        output: Result<crate::codex::CodexOutput>,
        tests: &mut Tests,
    ) -> Result<(Vec<u8>, Review)> {
        if self.cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Err("Construcción cancelada".into());
        }
        let output = match output {
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_none_or(|e| e.kind() != std::io::ErrorKind::TimedOut) =>
            {
                return Err(error);
            }
            other => other,
        };
        let activity = &self.activity;
        let timed_out = output.is_err();
        let mut trials = tests
            .attempts
            .iter()
            .enumerate()
            .map(|(index, (_, trial))| TrialSummary {
                id: index + 1,
                status: trial.check.status,
                selected: false,
            })
            .collect::<Vec<_>>();
        let final_delivery = output.and_then(|output| -> Result<_> {
            if let Ok(receipt) = serde_json::from_slice::<TestReceipt>(&output.data) {
                receipt.resolve(tests)
            } else {
                let (submission, analysis_bytes, analysis) = self.decode_candidate(&output.data)
                    .map_err(|_| "El cierre de Ca2Web no contiene un recibo válido. Selecciona una prueba registrada mediante test_id.")?;
                if analysis.status == Status::Blocked {
                    return Ok(((analysis_bytes, blocked_review(&analysis)), None));
                }
                let capture = output.capture.ok_or("Falta la captura de Ca2Web")?;
                if tests.can_check_final(self.codex.delegation().is_some(), &submission.arguments) {
                    let id = trials.len() + 1;
                    activity.operational(
                        "Ca2Web",
                        format!("Prueba {id} de la entrega final en modo de lectura"),
                    );
                    let trace = activity.child();
                    let checked = self.complete(
                        submission,
                        &analysis,
                        &capture,
                        CallContext::default(),
                        &trace,
                        tests,
                    );
                    activity.detail(
                        "Ca2Web",
                        "Prueba de la entrega final",
                        &checked.check.detail,
                    );
                    trials.push(TrialSummary {
                        id,
                        status: checked.check.status,
                        selected: false,
                    });
                    return Ok(((analysis_bytes, checked), Some(id)));
                }
                let selected = (
                    analysis_bytes,
                    match prepare_trial(submission, &analysis, &capture) {
                        Ok((artifact, _)) => review(
                            Some(artifact),
                            CheckStatus::NotRun,
                            "La candidata final no se probó durante la sesión.",
                        ),
                        Err(check) => review(None, check.status, check.detail),
                    },
                );
                if selected.1.check.status == CheckStatus::NotRun {
                    activity.operational("Ca2Web", "Cierre con candidata sin prueba");
                }
                Ok((selected, None))
            }
        });
        let ((analysis_bytes, mut selected), test_id) = final_delivery.or_else(|error| {
            if self.cancelled.load(std::sync::atomic::Ordering::Acquire) {
                return Err(error);
            }
            let Some(test_id) = tests.recoverable() else {
                return Err(error);
            };
            if tests.attempts[test_id - 1].1.check.status == CheckStatus::Match {
                activity.operational(
                    "Ca2Web",
                    if timed_out {
                        "Codex agotó el tiempo de entrega. Se recuperó una prueba que coincidió"
                    } else {
                        "La entrega final no era válida. Se recuperó una prueba que coincidió"
                    },
                );
                return Ok((tests.select(test_id)?, Some(test_id)));
            }
            let (analysis, mut pending) = tests.select(test_id)?;
            let reason = if timed_out {
                "Se agotó el tiempo de entrega"
            } else {
                "La entrega final no era válida"
            };
            activity.operational(
                "Ca2Web",
                format!("{reason}. Se conservó la prueba {test_id} sin verificar"),
            );
            pending.check.detail = format!("{reason}. Prueba {test_id} · {}", pending.check.detail);
            Ok(((analysis, pending), Some(test_id)))
        })?;
        if let Some(test_id) = test_id {
            trials[test_id - 1].selected = true;
            activity.operational(
                "Ca2Web",
                format!(
                    "Cierre con prueba {test_id} · {}",
                    selected.check.status.label()
                ),
            );
        }
        selected.interaction_attempted = tests.interaction_attempted;
        if test_id.is_none()
            && selected.check.status == CheckStatus::NotRun
            && let Some((_, last)) = tests.attempts.last()
        {
            selected.check.detail.push_str(&format!(
                " Última prueba de una candidata anterior · {}",
                last.check.detail
            ));
        }
        selected.trials = trials;
        Ok((analysis_bytes, selected))
    }

    fn invoke(&self, mode: BrowserMode<'_>, prompt: &str) -> Result<crate::codex::CodexOutput> {
        Ok(self.codex.invoke(
            mode,
            prompt,
            &self.cancelled,
            Instant::now(),
            &self.activity,
        )?)
    }

    fn complete(
        &self,
        submission: Submission,
        analysis: &Analysis,
        capture: &CapturedAnalysis,
        context: CallContext,
        trace: &ActivityLog,
        tests: &mut Tests,
    ) -> Review {
        let (artifact, arguments) = match prepare_trial(submission, analysis, capture) {
            Ok(candidate) => candidate,
            Err(check) => return review(None, check.status, check.detail),
        };
        let origin = &capture.origin;
        if let Some((expected_origin, name)) = self.codex.delegation()
            && (origin != expected_origin
                || artifact.functions.len() != 1
                || artifact.functions[0].name != name)
        {
            return review(
                None,
                CheckStatus::BuildFailed,
                "La candidata debe entregar únicamente la función y el origen delegados.",
            );
        }
        let Some(arguments) = arguments else {
            return review(
                Some(artifact),
                CheckStatus::NotRun,
                "La generación no entregó argumentos aptos para una prueba.",
            );
        };
        if let Err(error) = validate_arguments(&artifact, &arguments) {
            return review(Some(artifact), CheckStatus::NotRun, error.to_string());
        }
        let parameters = &analysis
            .function
            .as_ref()
            .expect("Función validada")
            .parameters;
        tests.parameter_count = tests.parameter_count.max(parameters.len());
        self.activity
            .operational("Ca2Web", "Ejecutando la rutina con el navegador del banco");
        let monitoring = if artifact.format == crate::ArtifactFormat::LabJavascript {
            match artifact.script_bundle() {
                Ok(bundle) => bundle
                    .functions
                    .into_iter()
                    .next()
                    .and_then(|f| f.monitoring),
                Err(error) => return review(None, CheckStatus::BuildFailed, error.to_string()),
            }
        } else {
            None
        };
        let source = artifact.functions[0]
            .implementation
            .as_deref()
            .expect("Implementación validada");
        let arguments = Value::Object(arguments);
        let execute = || {
            runner::execute(
                self.codex.browser(),
                origin,
                source,
                arguments.clone(),
                context.clone().with_shutdown(self.cancelled.clone()),
                runner::ExecutionOptions {
                    collect_evidence: true,
                    read_only: monitoring.is_some() || self.codex.delegation().is_some(),
                },
                Some(trace),
            )
        };
        let result = match execute() {
            Ok(result) => result,
            Err(error) => {
                return review(
                    Some(artifact),
                    CheckStatus::ExecutionFailed,
                    error.to_string(),
                );
            }
        };
        let actual = &result.result["data"];
        if let Ok(preview) = serde_json::to_string_pretty(actual)
            && preview.len() <= 4096
        {
            trace.report("Resultado de prueba", preview.clone());
            self.activity.report("Resultado real de la prueba", preview);
        }
        if let Err(error) = check_dialog_coverage(&result.observations) {
            return review(Some(artifact), CheckStatus::Inconclusive, error.to_string());
        }
        let grid_reference = monitoring
            .as_ref()
            .filter(|_| analysis.list_check.is_none())
            .and_then(|contract| {
                grids::matches(actual, &result.observations, &contract.identity_field)
            });
        if let Some(contract) = &monitoring
            && let Err(error) = verify_monitoring(contract, actual, || {
                self.activity.operational(
                    "Ca2Web",
                    "Repitiendo la lectura para comprobar las identidades",
                );
                let replay = execute()?;
                check_dialog_coverage(&replay.observations)?;
                if replay.observations.is_empty() || result.observations.is_empty() {
                    return Err(
                        "Faltan observaciones del navegador en una lectura de seguimiento.".into(),
                    );
                }
                if grid_reference.is_some()
                    && grids::matches(
                        &replay.result["data"],
                        &replay.observations,
                        &contract.identity_field,
                    ) != grid_reference
                {
                    return Err("La segunda lectura no acredita las mismas listas y filas.".into());
                }
                Ok(replay.result)
            })
        {
            return review(Some(artifact), CheckStatus::Inconclusive, error.to_string());
        }
        let mut matched_reference_rows = None;
        if let Some(plan) = &analysis.list_check {
            self.activity.operational(
                "Ca2Web",
                "Comparando las filas con la referencia del análisis",
            );
            let reference = reference_rows(plan, &capture.reads);
            if let Err(detail) = &reference {
                self.activity.record("Ca2Web", detail.clone());
            }
            let check = check_list(plan, reference.as_deref().map_err(String::as_str), actual);
            if check.status != CheckStatus::Match {
                return review(Some(artifact), check.status, check.detail);
            }
            if let Some(selector) = &plan.empty_selector
                && !observed_empty_state(selector, &capture.reads[selector], &result.observations)
            {
                return review(
                    Some(artifact),
                    CheckStatus::Inconclusive,
                    "La ejecución no volvió a leer el aviso de lista vacía observado en el análisis.",
                );
            }
            matched_reference_rows = Some(plan.rows.len());
        }
        if result.observations.is_empty() && matched_reference_rows.is_none() {
            return review(
                Some(artifact),
                CheckStatus::Inconclusive,
                "La rutina devolvió datos sin una observación confirmada del navegador.",
            );
        }
        if unverified_tree_scope(&arguments, &result.observations) {
            return review(
                Some(artifact),
                CheckStatus::Inconclusive,
                "La prueba solo acreditó la selección inicial. Si el alcance lo permite, comprueba el cambio a otra opción del árbol con select_treeitem y verifica allí el encabezado y las filas.",
            );
        }
        let evidence = json!({
            "request":self.request, "analysis":analysis, "arguments":arguments, "result":actual,
            "browser_observations":result.observations, "matched_reference_rows":matched_reference_rows, "matched_grid_rows":grid_reference, "stable_monitoring_fields":monitoring.as_ref().map(|contract| &contract.fields)
        }).to_string();
        let limit = if monitoring.is_some() {
            160 * 1024
        } else {
            64 * 1024
        };
        if evidence.len() > limit {
            return review(
                Some(artifact),
                CheckStatus::Inconclusive,
                "El resultado excede el tamaño disponible para compararlo completo.",
            );
        }
        self.activity
            .operational("Ca2Web", "Comparando la respuesta real con el análisis");
        let check_prompt = format!(
            "{}\n\nEvidencia de la prueba (JSON)\n{evidence}",
            CHECK_INSTRUCTIONS.trim()
        );
        match self
            .invoke(BrowserMode::Disabled, &check_prompt)
            .and_then(|output| gennie_ca2web::decode_check(&output.data))
        {
            Ok(check)
                if check.status == CheckStatus::Match
                    && matched_reference_rows.is_none()
                    && grid_reference.is_none()
                    && looks_like_list(actual) =>
            {
                review(
                    Some(artifact),
                    CheckStatus::Inconclusive,
                    "Faltó una referencia completa de filas observadas para acreditar la lista.",
                )
            }
            Ok(check) => {
                // Un eco de los argumentos junto a la colección no acredita un filtro.
                let output = analysis
                    .list_check
                    .as_ref()
                    .and_then(|plan| actual.pointer(&plan.result_pointer))
                    .unwrap_or(actual);
                let mut reviewed = tests.assess(artifact, check, parameters, &arguments, output);
                reviewed.monitoring_replayed =
                    monitoring.is_some() && reviewed.check.status == CheckStatus::Match;
                reviewed
            }
            Err(error) => review(Some(artifact), CheckStatus::Inconclusive, error.to_string()),
        }
    }
}

fn check_dialog_coverage(events: &[Value]) -> Result<()> {
    if let Some(count) = events
        .iter()
        .find(|e| e["method"] == "evidence_limit")
        .and_then(|e| e["omitted_dialogs"].as_u64())
    {
        return Err(format!("Se leyeron fichas pero {count} quedaron fuera del límite de evidencia. Evita abrir la misma ficha varias veces y agrupa los campos requeridos en una sola consulta por fila.").into());
    }
    Ok(())
}

fn verify_monitoring(
    contract: &gennie_browser::routines::Monitoring,
    actual: &Value,
    replay: impl FnOnce() -> Result<Value>,
) -> Result<()> {
    let ids = contract.collection_ids(actual)?;
    let second = replay()?;
    if ids != contract.collection_ids(&second["data"])? {
        return Err("Las dos lecturas no devolvieron las mismas identidades. Comprueba la carga de cada lista y usa identificadores independientes del orden.".into());
    }
    let fields = |data: &Value| {
        data["items"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| {
                (
                    row[&contract.identity_field].to_string(),
                    contract
                        .fields
                        .iter()
                        .map(|field| row[field].clone())
                        .collect::<Vec<_>>(),
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    if fields(actual) != fields(&second["data"]) {
        return Err("Los campos de seguimiento cambiaron entre lecturas. Verifica la correspondencia de cada fila con su identidad.".into());
    }
    Ok(())
}

// Un nombre que ya estaba seleccionado no demuestra que el argumento cambie de vista.
// Solo se contrasta dentro de la prueba. El recibo no guarda los nombres de las listas.
fn unverified_tree_scope(arguments: &Value, observations: &[Value]) -> bool {
    let Some(arguments) = arguments.as_object() else {
        return false;
    };
    arguments
        .values()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .any(|name| {
            let mut offered = false;
            for event in observations {
                let response = &event["response"];
                if event["method"] == "read"
                    && response["tree_items"].as_u64().is_some_and(|n| n > 1)
                    && response["data"]
                        .as_str()
                        .is_some_and(|data| data.lines().any(|line| line.trim() == name))
                {
                    offered = true;
                }
                if event["method"] == "select_treeitem"
                    && event["arguments"]["label"].as_str().map(str::trim) == Some(name)
                {
                    if response["changed"] == true {
                        return false;
                    }
                    offered |= response
                        .get("option_count")
                        .unwrap_or(&response["count"])
                        .as_u64()
                        .is_some_and(|n| n > 1);
                }
            }
            offered
        })
}

fn observed_empty_state(selector: &str, expected: &str, observations: &[Value]) -> bool {
    observations.iter().any(|observation| {
        observation["method"] == "read"
            && observation["arguments"]["selector"] == selector
            && observation["response"]["data"]
                .as_str()
                .is_some_and(|text| text.split_whitespace().eq(expected.split_whitespace()))
    })
}

fn reference_rows(
    plan: &ListCheck,
    reads: &BTreeMap<String, String>,
) -> std::result::Result<Vec<BTreeMap<String, String>>, String> {
    if let Some(selector) = &plan.empty_selector {
        return reads
            .get(selector)
            .filter(|text| !text.trim().is_empty())
            .map(|_| Vec::new())
            .ok_or_else(|| "Falta una lectura registrada del aviso de lista vacía.".into());
    }
    let mut used = HashSet::new();
    let mut missing = 0;
    let mut repeated = 0;
    let rows: Vec<BTreeMap<String, String>> = plan
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .filter_map(|(field, selector)| {
                    if !used.insert(selector) {
                        repeated += 1;
                        return None;
                    }
                    let Some(value) = reads.get(selector) else {
                        missing += 1;
                        return None;
                    };
                    Some((field.clone(), value.clone()))
                })
                .collect()
        })
        .collect();
    if missing == 0 && repeated == 0 {
        return Ok(rows);
    }
    let confirmed = rows.iter().map(BTreeMap::len).sum::<usize>();
    let required = confirmed + missing + repeated;
    Err(format!(
        "La rutina devolvió un resultado. La referencia DOM acredita {confirmed} de {required} campos del plan. Sin lectura registrada: {missing}. Selectores repetidos: {repeated}."
    ))
}

fn check_list(
    plan: &ListCheck,
    reference: std::result::Result<&[BTreeMap<String, String>], &str>,
    actual: &Value,
) -> Check {
    let (status, detail) = match reference {
        Err(detail) => (CheckStatus::Inconclusive, detail),
        Ok(expected) => {
            let rows = actual
                .pointer(&plan.result_pointer)
                .and_then(Value::as_array);
            let coincides = rows.is_some_and(|rows| {
                rows.len() == expected.len()
                    && rows.iter().zip(expected).all(|(row, fields)| {
                        fields.iter().all(|(name, expected)| {
                            let value = match plan.row_type {
                                Some(ListRowType::Text) => row.as_str(),
                                _ => row[name].as_str(),
                            };
                            value.is_some_and(|value| {
                                value.split_whitespace().eq(expected.split_whitespace())
                            })
                        })
                    })
            });
            if !coincides {
                (
                    CheckStatus::Mismatch,
                    "La cantidad, el orden o los campos de la lista difieren de la referencia DOM.",
                )
            } else if expected.is_empty() {
                if plan
                    .continuation_pointer
                    .as_ref()
                    .is_some_and(|pointer| actual.pointer(pointer) != Some(&Value::Null))
                {
                    (
                        CheckStatus::Mismatch,
                        "La lista vacía debe devolver nulo en el campo de continuación declarado.",
                    )
                } else {
                    (
                        CheckStatus::Match,
                        "La salida vacía coincide con el aviso de la vista observada.",
                    )
                }
            } else if let Some(pointer) = &plan.continuation_pointer {
                if actual.pointer(pointer).is_none() {
                    (
                        CheckStatus::Mismatch,
                        "Las filas coinciden, pero falta el campo de continuación declarado.",
                    )
                } else {
                    (
                        CheckStatus::Inconclusive,
                        "Las filas coinciden en orden. La continuidad de la lista no se ejercitó.",
                    )
                }
            } else {
                (
                    CheckStatus::Match,
                    "La cantidad, el orden y los campos de todas las filas coinciden con la referencia DOM.",
                )
            }
        }
    };
    Check {
        status,
        detail: detail.into(),
    }
}

fn looks_like_list(actual: &Value) -> bool {
    actual.is_array()
        || actual
            .as_object()
            .is_some_and(|fields| fields.values().any(looks_like_list))
}

fn review(artifact: Option<Artifact>, status: CheckStatus, detail: impl Into<String>) -> Review {
    Review {
        artifact,
        trials: Vec::new(),
        interaction_attempted: false,
        monitoring_replayed: false,
        check: Check {
            status,
            detail: detail.into(),
        },
    }
}

#[cfg(test)]
fn decode_submission(data: &[u8]) -> Result<(Submission, Vec<u8>, Analysis)> {
    decode_named_submission(data, None)
}

fn decode_named_submission(
    data: &[u8],
    name: Option<&str>,
) -> Result<(Submission, Vec<u8>, Analysis)> {
    if data.len() > bundle::OUTPUT_LIMIT {
        return Err("La entrega de Ca2Web supera el límite del banco".into());
    }
    let mut submission: Submission = serde_json::from_slice(data)
        .map_err(|_| "Ca2Web debe entregar analysis, bundle y arguments en un solo objeto")?;
    if let Some(name) = name
        && submission.analysis["function"]["name"].is_string()
    {
        submission.analysis["function"]["name"] = json!(name);
        if let Some(functions) = submission
            .bundle
            .get_mut("functions")
            .and_then(Value::as_array_mut)
            && let [entry] = functions.as_mut_slice()
            && entry["name"].is_string()
        {
            entry["name"] = json!(name);
        }
    }
    let analysis_bytes = serde_json::to_vec(&submission.analysis)?;
    let analysis = gennie_ca2web::decode(&analysis_bytes)?;
    Ok((submission, analysis_bytes, analysis))
}

fn decode_draft(
    mut draft: Submission,
    analysis: &Analysis,
    origin: &str,
) -> Result<(Artifact, Option<Map<String, Value>>)> {
    if draft.bundle.is_null() {
        return Err("Falta el manifiesto de la función propuesta por Ca2Web".into());
    }
    if draft.bundle["origin"].as_str() != Some(origin) {
        return Err("El manifiesto usa un origen distinto al observado durante el análisis".into());
    }

    let function = analysis
        .function
        .as_ref()
        .ok_or("Falta la función del análisis")?;
    // Completar solo metadatos ausentes. Las contradicciones siguen pasando
    // por la validación estricta antes de ejecutar la rutina.
    if let Some(parameters) = draft
        .bundle
        .pointer_mut("/functions/0/parameters")
        .and_then(Value::as_object_mut)
    {
        for spec in &function.parameters {
            if let Some(def) = parameters
                .get_mut(&spec.name)
                .and_then(Value::as_object_mut)
            {
                def.entry("required")
                    .or_insert_with(|| json!(spec.required));
                def.entry("type").or_insert_with(|| json!(spec.r#type));
            }
        }
    }
    let artifact = bundle::decode(&serde_json::to_vec(&draft.bundle)?)?;
    let [routine] = artifact.functions.as_slice() else {
        return Err("Ca2Web debe generar una sola función, la propuesta en su análisis".into());
    };
    if routine.name != function.name {
        return Err("La función generada tiene un nombre distinto al propuesto".into());
    }
    let entry: Value = serde_json::from_str(&routine.source)?;
    let Some(parameters) = entry["parameters"].as_object() else {
        return Err("Faltan los parámetros de la función generada".into());
    };
    let mut names = HashSet::new();
    if parameters.len() != function.parameters.len()
        || function.parameters.iter().any(|parameter| {
            !names.insert(&parameter.name)
                || !gennie_browser::routines::identifier(&parameter.name)
                || !matches!(
                    parameter.r#type.as_str(),
                    "string" | "integer" | "number" | "boolean"
                )
                || parameters.get(&parameter.name).is_none_or(|definition| {
                    definition["type"].as_str() != Some(parameter.r#type.as_str())
                        || definition
                            .get("required")
                            .is_some_and(|required| !required.is_boolean())
                        || (definition["required"] != false) != parameter.required
                })
        })
    {
        return Err(
            "Los parámetros del manifiesto difieren de los planteados en el análisis".into(),
        );
    }
    let arguments = serde_json::from_value(draft.arguments)
        .map_err(|_| "Los argumentos de prueba de Ca2Web deben ser un objeto o null")?;
    Ok((artifact, arguments))
}

fn validate_arguments(artifact: &Artifact, arguments: &Map<String, Value>) -> Result<()> {
    let entry: Value = serde_json::from_str(&artifact.functions[0].source)?;
    gennie_browser::routines::validate_arguments(&entry["parameters"], arguments)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(
        tests: &mut Tests,
        source: &str,
        args: Value,
        output: Value,
        status: CheckStatus,
    ) -> Review {
        let definitions = json!({
            "lista":{"type":"string","required":false},
            "busqueda":{"type":"string","required":false}
        });
        let artifact = bundle::decode(
            &serde_json::to_vec(&json!({
                "format":"lab-js-v1","id":"rows","name":"Filas","description":"Lee filas",
                "origin":"https://fixture.test",
                "functions":[{"name":"list_rows","description":"Lee filas","parameters":definitions,
                    "source":source}]
            }))
            .unwrap(),
        )
        .unwrap();
        let parameters = ["lista", "busqueda"].map(|name| gennie_ca2web::Parameter {
            name: name.into(),
            r#type: "string".into(),
            required: false,
        });
        tests.assess(
            artifact,
            Check {
                status,
                detail: "Muestra".into(),
            },
            &parameters,
            &args,
            &output,
        )
    }

    #[test]
    fn early_pending_receipt_reports_later_execution_failure() -> Result<()> {
        let mut tests = Tests::default();
        for status in [CheckStatus::Inconclusive, CheckStatus::ExecutionFailed] {
            let result = sample(&mut tests, "return rows;", json!({}), json!([]), status);
            tests.record(vec![], result);
        }
        let (_, selected) = tests.select(1)?;
        assert_eq!(selected.check.status, CheckStatus::Inconclusive);
        assert!(selected.check.detail.contains("Prueba 2"));
        assert!(
            selected
                .check
                .detail
                .contains(CheckStatus::ExecutionFailed.label())
        );
        assert!(!selected.artifact.unwrap().functions[0].verified);
        Ok(())
    }

    #[test]
    fn later_failure_invalidates_both_receipt_and_recovery_for_the_same_code() -> Result<()> {
        use CheckStatus::{ExecutionFailed, Inconclusive, Match, Mismatch};
        for failure in [ExecutionFailed, Mismatch, Inconclusive] {
            let mut tests = Tests::default();
            let source = "return rows;";
            sample(&mut tests, source, json!({}), json!(["A"]), Match);
            sample(&mut tests, source, json!({}), json!(["A"]), Match);
            sample(
                &mut tests,
                source,
                json!({"lista":"Otra"}),
                json!(["B"]),
                Match,
            );
            let good = sample(
                &mut tests,
                source,
                json!({"busqueda":"C"}),
                json!([]),
                Match,
            );
            assert_eq!(good.check.status, Match);
            tests.record(vec![], good);
            let different = sample(&mut tests, "return other;", json!({}), Value::Null, failure);
            tests.record(vec![], different);
            assert_eq!(tests.last_match(), Some(1));
            let failed = sample(
                &mut tests,
                source,
                json!({"lista":"Otra"}),
                Value::Null,
                failure,
            );
            tests.record(vec![], failed);
            assert_eq!(tests.last_match(), None);
            let isolated = sample(&mut tests, source, json!({}), json!(["A"]), Match);
            assert_eq!(isolated.check.status, Inconclusive);
            let (_, selected) = tests.select(1)?;
            assert_eq!(selected.check.status, Inconclusive);
            assert!(!selected.artifact.unwrap().functions[0].verified);
        }
        Ok(())
    }

    #[test]
    fn unstable_output_cannot_prove_a_filter_works() {
        use CheckStatus::{Inconclusive, Match};
        let mut tests = Tests::default();
        let source = "return rows;";
        for (args, value) in [
            (json!({}), 1),
            (json!({}), 2),
            (json!({"lista":"Otra"}), 3),
            (json!({"busqueda":"C"}), 4),
        ] {
            let result = sample(&mut tests, source, args, json!([value]), Match);
            assert_eq!(result.check.status, Inconclusive);
        }
    }

    #[test]
    fn parameter_coverage_requires_independent_changes_on_the_same_candidate() {
        use CheckStatus::{Inconclusive, Match, Mismatch};
        let mut tests = Tests::default();
        let source = "return rows;";
        let baseline = sample(&mut tests, source, json!({}), json!(["A", "B"]), Match);
        assert_eq!(baseline.check.status, Inconclusive);
        assert!(!baseline.artifact.unwrap().functions[0].verified);
        assert!(
            baseline.check.detail.contains("lista") && baseline.check.detail.contains("busqueda")
        );
        let other = json!({"lista":"Segunda"});
        let filtered = json!({"lista":"Segunda","busqueda":"D"});
        let together = sample(&mut tests, source, filtered.clone(), json!(["D"]), Match);
        assert_eq!(together.check.status, Inconclusive);
        let failed = sample(
            &mut tests,
            source,
            other.clone(),
            json!(["C", "D"]),
            Mismatch,
        );
        assert_eq!(failed.check.status, Mismatch);
        assert!(!failed.artifact.unwrap().functions[0].verified);
        let repeated = sample(&mut tests, source, filtered, json!(["D"]), Match);
        assert_eq!(repeated.check.status, Inconclusive);
        let success = sample(&mut tests, source, other.clone(), json!(["C", "D"]), Match);
        assert_eq!(success.check.status, Match);
        assert!(success.artifact.unwrap().functions[0].verified);
        let changed = sample(&mut tests, "return other;", other, json!(["C", "D"]), Match);
        assert_eq!(changed.check.status, Inconclusive);
    }

    #[test]
    fn parameter_coverage_rejects_an_ignored_option_and_omits_private_values() {
        let mut tests = Tests::default();
        for args in [
            json!({}),
            json!({"lista":"Privada"}),
            json!({"busqueda":"Secreto"}),
        ] {
            let result = sample(
                &mut tests,
                "return rows;",
                args,
                json!(["A"]),
                CheckStatus::Match,
            );
            assert_eq!(result.check.status, CheckStatus::Inconclusive);
            assert!(
                !result.check.detail.contains("Privada")
                    && !result.check.detail.contains("Secreto")
            );
        }
    }

    #[test]
    #[ignore = "requiere Deno 2, con datos ficticios y sin abrir el navegador"]
    fn parameter_coverage_compares_the_outputs_executed_by_deno() -> Result<()> {
        let browser = crate::Browser::from_controller(gennie_browser::Controller::new(
            std::path::PathBuf::new(),
        ));
        let mut tests = Tests::default();
        let source = r#"
            const rows = args.lista === 'Otra' ? ['Uno', 'Dos'] : ['Tres'];
            return rows.filter(row => !args.busqueda || row === args.busqueda);
        "#;
        for (args, expected, status) in [
            (json!({}), json!(["Tres"]), CheckStatus::Inconclusive),
            (
                json!({"lista":"Otra"}),
                json!(["Uno", "Dos"]),
                CheckStatus::Inconclusive,
            ),
            (
                json!({"lista":"Otra","busqueda":"Dos"}),
                json!(["Dos"]),
                CheckStatus::Inconclusive,
            ),
            (json!({}), json!(["Tres"]), CheckStatus::Match),
        ] {
            let execution = runner::execute(
                &browser,
                "https://fixture.test",
                source,
                args.clone(),
                CallContext::default(),
                runner::ExecutionOptions {
                    collect_evidence: true,
                    read_only: true,
                },
                None,
            )?;
            let output = execution.result["data"].clone();
            assert_eq!(output, expected);
            let result = sample(&mut tests, source, args, output, CheckStatus::Match);
            assert_eq!(result.check.status, status);
        }
        Ok(())
    }

    #[test]
    fn monitoring_replays_only_complete_reads_and_compares_all_identities() {
        let contract = gennie_browser::routines::Monitoring {
            identity_field: "id".into(),
            fields: vec!["id".into(), "title".into()],
        };
        let first =
            json!({"items":[{"id":"a","title":"Uno"},{"id":"b","title":"Dos"}],"complete":true});
        let mut second = first.clone();
        second["items"].as_array_mut().unwrap().reverse();
        verify_monitoring(&contract, &first, || Ok(json!({"data":second}))).unwrap();
        second["items"][0]["title"] = json!("Otro");
        assert!(verify_monitoring(&contract, &first, || Ok(json!({"data":second}))).is_err());
        second["items"][0]["title"] = json!("Dos");
        second["items"][0]["id"] = json!("c");
        assert!(verify_monitoring(&contract, &first, || Ok(json!({"data":second}))).is_err());
        let partial =
            json!({"items":[{"id":"a"}],"complete":false,"missing_fields":["title","privado"]});
        let reason = contract.collection_ids(&partial).unwrap_err().to_string();
        assert!(reason.contains("title") && !reason.contains("privado"));
        for invalid in [
            json!({"items":[],"complete":false}),
            json!({"items":[{"id":"a"}],"complete":true}),
            json!({"items":[{"id":"a","title":"1"},{"id":"a","title":"2"}],"complete":true}),
        ] {
            assert!(
                verify_monitoring(&contract, &invalid, || panic!(
                    "No repetir lecturas incompletas"
                ))
                .is_err()
            );
            assert!(verify_monitoring(&contract, &first, || Ok(json!({"data":invalid}))).is_err());
        }
    }

    #[test]
    fn reports_lost_dialogs_without_trusting_site_text() {
        assert!(
            check_dialog_coverage(&[json!({"method":"read","response":{"omitted_dialogs":4}})])
                .is_ok()
        );
        let error =
            check_dialog_coverage(&[json!({"method":"evidence_limit","omitted_dialogs":5})])
                .unwrap_err();
        assert!(error.to_string().contains("5 quedaron fuera"));
    }

    #[test]
    fn tree_scope_requires_an_observed_switch_for_a_named_list() {
        let args = json!({"lista":"Principal"});
        let tree =
            json!({"method":"read","response":{"data":"Principal\nSecundarias","tree_items":2}});
        let mut events = vec![tree];
        assert!(unverified_tree_scope(&args, &events));
        assert!(!unverified_tree_scope(&json!({"busqueda":"otro"}), &events));
        events.push(json!({"method":"select_treeitem","arguments":{"label":"Principal"},"response":{"changed":false,"count":2}}));
        assert!(unverified_tree_scope(&args, &events));
        events[1]["response"]["changed"] = json!(true);
        assert!(!unverified_tree_scope(&args, &events));
        assert!(unverified_tree_scope(
            &json!({"lista":"Secundarias"}),
            &events
        ));
        events[0]["response"]["tree_items"] = json!(1);
        assert!(!unverified_tree_scope(
            &json!({"lista":"Secundarias"}),
            &events
        ));
    }

    #[test]
    fn receipt_selects_only_local_trials_and_preserves_explicit_blockers() -> Result<()> {
        let mut tests = Tests::default();
        let receipt = |data: &str| serde_json::from_str::<TestReceipt>(data).unwrap();
        assert!(
            receipt(r#"{"test_id":1,"blocked_reason":null}"#)
                .resolve(&mut tests)
                .is_err()
        );
        assert!(
            receipt(r#"{"test_id":0,"blocked_reason":null}"#)
                .resolve(&mut tests)
                .is_err()
        );
        let trial = sample(
            &mut tests,
            "return rows;",
            json!({}),
            json!([]),
            CheckStatus::Inconclusive,
        );
        tests.record(vec![], trial);
        assert!(
            receipt(r#"{"test_id":1,"blocked_reason":"otro"}"#)
                .resolve(&mut tests)
                .is_err()
        );
        let ((bytes, blocked), id) =
            receipt(r#"{"test_id":0,"blocked_reason":"Falta acceso"}"#).resolve(&mut tests)?;
        assert_eq!(gennie_ca2web::decode(&bytes)?.status, Status::Blocked);
        assert_eq!(blocked.check.status, CheckStatus::Blocked);
        assert_eq!(id, None);
        let mut submission = Submission {
            analysis: Value::Null,
            bundle: json!(2),
            arguments: json!({"lista":"Otra"}),
        };
        assert!(tests.reuse_bundle(&mut submission).is_err());
        submission.bundle = json!(1);
        tests.reuse_bundle(&mut submission)?;
        assert_eq!(submission.arguments, json!({"lista":"Otra"}));
        assert_eq!(submission.bundle["functions"][0]["source"], "return rows;");
        let ((_, picked), id) =
            receipt(r#"{"test_id":1,"blocked_reason":null}"#).resolve(&mut tests)?;
        assert_eq!(id, Some(1));
        assert_eq!(picked.check.status, CheckStatus::Inconclusive);
        Ok(())
    }

    #[test]
    fn invalid_delivery_keeps_ninth_inconclusive_trial_without_promoting_it() {
        let analysis = serde_json::to_vec(&json!({
            "format":"ca2web-analysis-v1","status":"ready","analysis":"Hay una tabla",
            "context":[],"navigation":["Abrir la tabla"],"uncertainties":[],
            "function":{"name":"list_rows","purpose":"Leer filas","parameters":[
                {"name":"lista","type":"string","required":false},
                {"name":"busqueda","type":"string","required":false}
            ],"output_fields":["name"],"pagination":"Primera página"}
        }))
        .unwrap();
        for invalid in [
            br#"{"test_id":9,"detail":"pendiente"}"#.as_slice(),
            b"respuesta incompleta",
        ] {
            let mut tests = Tests {
                parameter_count: 2,
                ..Default::default()
            };
            for _ in 0..9 {
                let trial = sample(
                    &mut tests,
                    "return rows;",
                    json!({}),
                    json!([]),
                    CheckStatus::Inconclusive,
                );
                tests.record(analysis.clone(), trial);
            }
            assert!(serde_json::from_slice::<TestReceipt>(invalid).is_err());
            assert!(decode_submission(invalid).is_err());
            let flow = Flow {
                codex: Codex::new(
                    "fixture".into(),
                    crate::Browser::from_controller(gennie_browser::Controller::new(
                        Default::default(),
                    )),
                )
                .unwrap(),
                request: "Lectura".into(),
                activity: ActivityLog::default(),
                start: Instant::now(),
                progress: Arc::new(Mutex::new(Instant::now())),
                cancelled: Arc::new(AtomicBool::new(false)),
            };
            let delivery = || {
                Ok(crate::codex::CodexOutput {
                    data: invalid.to_vec(),
                    capture: None,
                })
            };
            assert!(flow.finish(delivery(), &mut Tests::default()).is_err());
            flow.cancelled
                .store(true, std::sync::atomic::Ordering::Release);
            assert!(flow.finish(delivery(), &mut tests).is_err());
            flow.cancelled
                .store(false, std::sync::atomic::Ordering::Release);
            let (archived, candidate) = flow.finish(delivery(), &mut tests).unwrap();
            assert_eq!(archived, analysis);
            assert_eq!(
                gennie_ca2web::decode(&archived).unwrap().status,
                Status::Ready
            );
            let bundle = candidate
                .artifact
                .as_ref()
                .unwrap()
                .script_bundle()
                .unwrap();
            assert_eq!(bundle.functions[0].source, "return rows;");
            assert_eq!(candidate.trials.len(), 9);
            assert!(candidate.trials[8].selected);
            assert!(candidate.check.detail.contains("Prueba 9"));
            assert_eq!(candidate.check.status, CheckStatus::Inconclusive);
            assert!(!candidate.artifact.unwrap().functions[0].verified);
        }
    }

    #[test]
    fn fifth_inconclusive_trial_leaves_room_for_a_repair_and_control() {
        let mut tests = Tests {
            parameter_count: 2,
            ..Tests::default()
        };
        for _ in 0..5 {
            let trial = sample(
                &mut tests,
                "return rows;",
                json!({}),
                json!([]),
                CheckStatus::Inconclusive,
            );
            tests.record(vec![], trial);
        }
        assert!(tests.can_test().is_ok());
        assert_eq!(tests.limit(), 9);
        assert_eq!(tests.pending_for_retry(), Some(5));
        assert_eq!(tests.last_match(), None);
        for _ in 0..4 {
            let trial = sample(
                &mut tests,
                "return rows;",
                json!({}),
                json!([]),
                CheckStatus::Inconclusive,
            );
            tests.record(vec![], trial);
        }
        assert!(tests.can_test().is_err());
        tests.interaction_attempted = true;
        assert_eq!(tests.pending_for_retry(), None);
        let (_, saved) = tests.select(9).unwrap();
        assert_eq!(saved.check.status, CheckStatus::Inconclusive);
        assert!(!saved.artifact.unwrap().functions[0].verified);
    }

    #[test]
    fn final_check_respects_delegation_arguments_and_remaining_budget() {
        let mut tests = Tests::default();
        assert!(tests.can_check_final(true, &json!({})));
        assert!(!tests.can_check_final(false, &json!({})));
        assert!(!tests.can_check_final(true, &Value::Null));
        tests.interaction_attempted = true;
        assert!(!tests.can_check_final(true, &json!({})));
        tests.interaction_attempted = false;
        for _ in 0..BASE_TESTS {
            tests
                .attempts
                .push((vec![], review(None, CheckStatus::ExecutionFailed, "Falló")));
        }
        assert!(!tests.can_check_final(true, &json!({})));
        tests.parameter_count = 2;
        assert!(tests.can_check_final(true, &json!({})));
        assert_eq!(tests.limit(), BASE_TESTS + 2);
        tests.interaction_attempted = true;
        assert!(tests.can_test().is_err());
    }

    #[test]
    fn failed_read_can_be_retried_and_final_receipt_selects_the_tested_candidate() -> Result<()> {
        let trace = ActivityLog::default();
        trace.operational("Navegador", "browser.wait_for · falló · Plazo agotado");
        let mut tests = Tests::default();
        tests.attempts.push((
            b"primera".to_vec(),
            review(None, CheckStatus::ExecutionFailed, "Plazo agotado"),
        ));
        tests.interaction_attempted = interaction_was_attempted(&trace);
        tests.can_test()?;
        tests.attempts.push((
            b"segunda".to_vec(),
            review(None, CheckStatus::Match, "Coincide"),
        ));
        tests.attempts.push((
            b"tercera".to_vec(),
            review(None, CheckStatus::Mismatch, "Resultado distinto"),
        ));
        assert!(tests.can_test().is_err());
        assert!(tests.select(0).is_err());
        assert!(tests.select(4).is_err());
        assert_eq!(tests.last_match(), Some(2));
        let (analysis, selected) = tests.select(2)?;
        assert_eq!(analysis, b"segunda");
        assert_eq!(selected.check.status, CheckStatus::Match);
        Ok(())
    }

    #[test]
    #[ignore = "requiere Deno 2, sin abrir el navegador"]
    fn rejected_delegated_click_allows_repair_without_replaying_an_action() -> Result<()> {
        let trace = ActivityLog::default();
        let browser = crate::Browser::from_controller(gennie_browser::Controller::new(
            std::path::PathBuf::new(),
        ));
        let error = runner::execute(
            &browser,
            "https://example.test",
            r#"await browser.click({selector:"button"});"#,
            json!({}),
            CallContext::default(),
            runner::ExecutionOptions {
                collect_evidence: true,
                read_only: true,
            },
            Some(&trace),
        )
        .err()
        .ok_or("Se envió el clic delegado")?;
        assert!(
            error
                .to_string()
                .contains("solo permite operaciones de lectura")
        );
        let tests = Tests {
            interaction_attempted: interaction_was_attempted(&trace),
            ..Tests::default()
        };
        tests.can_test()
    }

    #[test]
    fn failed_interaction_blocks_further_automatic_tests() {
        let trace = ActivityLog::default();
        trace.operational("Navegador", "browser.click · falló · Plazo agotado");
        let tests = Tests {
            interaction_attempted: interaction_was_attempted(&trace),
            ..Tests::default()
        };
        assert!(tests.can_test().is_err());
    }

    #[test]
    fn single_submission_keeps_the_analysis_separate_from_the_validated_routine() -> Result<()> {
        let mut payload = json!({
            "analysis": {
                "format":"ca2web-analysis-v1", "status":"ready", "analysis":"Hay una tabla",
                "context":[], "navigation":["Abrir la tabla"], "uncertainties":[],
                "function":{"name":"list_rows","purpose":"Leer filas","parameters":[],
                    "output_fields":["name"],"pagination":"Primera página"}
            },
            "bundle": {
                "format":"lab-js-v1","id":"rows","name":"Filas","description":"Lee filas",
                "origin":"https://fixture.test",
                "functions":[{"name":"list_rows","description":"Lee filas","parameters":{},
                    "source":"return [];"}]
            },
            "arguments":{}
        });
        let (submission, archived, analysis) = decode_submission(&serde_json::to_vec(&payload)?)?;
        let (artifact, arguments) = decode_draft(submission, &analysis, "https://fixture.test")?;
        assert_eq!(
            artifact.functions[0].implementation.as_deref(),
            Some("return [];")
        );
        assert!(arguments.is_some_and(|arguments| arguments.is_empty()));
        assert_eq!(
            serde_json::from_slice::<Value>(&archived)?,
            payload["analysis"]
        );

        let (named, archived, spec) =
            decode_named_submission(&serde_json::to_vec(&payload)?, Some("consultar"))?;
        let (saved, _) = decode_draft(named, &spec, "https://fixture.test")?;
        assert_eq!(saved.functions[0].name, "consultar");
        assert_eq!(
            gennie_ca2web::decode(&archived)?.function.unwrap().name,
            "consultar"
        );
        let mut partial = payload.clone();
        partial["analysis"]["function"]["parameters"] = json!([
            {"name":"fila","type":"integer","required":false}
        ]);
        partial["bundle"]["functions"][0]["parameters"] = json!({
            "fila":{"type":"integer","minimum":1,"maximum":3}
        });
        let (draft, _, spec) = decode_submission(&serde_json::to_vec(&partial)?)?;
        let (saved, _) = decode_draft(draft, &spec, "https://fixture.test")?;
        validate_arguments(&saved, &Map::new())?;
        assert!(validate_arguments(&saved, json!({"fila":4}).as_object().unwrap()).is_err());
        partial["bundle"]["functions"][0]["parameters"]["fila"]["required"] = json!(true);
        let (draft, _, spec) = decode_submission(&serde_json::to_vec(&partial)?)?;
        assert!(decode_draft(draft, &spec, "https://fixture.test").is_err());
        let mut repeated = payload.clone();
        repeated["analysis"]["function"]["parameters"] = json!([
            {"name":"lista","type":"string","required":false},
            {"name":"lista","type":"string","required":false}
        ]);
        repeated["bundle"]["functions"][0]["parameters"] = json!({
            "lista":{"type":"string","required":false},
            "busqueda":{"type":"string","required":false}
        });
        let (draft, _, spec) = decode_submission(&serde_json::to_vec(&repeated)?)?;
        assert!(decode_draft(draft, &spec, "https://fixture.test").is_err());

        payload["arguments"] = json!([]);
        let (submission, archived, analysis) = decode_submission(&serde_json::to_vec(&payload)?)?;
        assert!(decode_draft(submission, &analysis, "https://fixture.test").is_err());
        assert_eq!(gennie_ca2web::decode(&archived)?.status, Status::Ready);

        let blocked = json!({"analysis":{
            "format":"ca2web-analysis-v1","status":"blocked","analysis":"Falta acceso",
            "function":null,"context":[],"navigation":[],"uncertainties":[]
        },"bundle":null,"arguments":null});
        let (_, _, analysis) = decode_submission(&serde_json::to_vec(&blocked)?)?;
        assert_eq!(analysis.status, Status::Blocked);
        Ok(())
    }

    #[test]
    fn list_check_accepts_text_rows_when_the_analysis_declares_them() {
        let plan: ListCheck = serde_json::from_value(json!({
            "result_pointer": "",
            "row_type": "text",
            "rows": [{"nombre": ".first"}, {"nombre": ".second"}]
        }))
        .unwrap();
        let reference = BTreeMap::from([
            (".first".into(), "Alfa".into()),
            (".second".into(), "Beta".into()),
        ]);
        let reference = reference_rows(&plan, &reference).unwrap();
        assert_eq!(
            check_list(&plan, Ok(&reference), &json!(["Alfa", "Beta"])).status,
            CheckStatus::Match
        );
        assert_eq!(
            check_list(&plan, Ok(&reference), &json!(["Beta", "Alfa"])).status,
            CheckStatus::Mismatch
        );
        assert_eq!(
            check_list(
                &plan,
                Ok(&reference),
                &json!([{"nombre":"Alfa"},{"nombre":"Beta"}])
            )
            .status,
            CheckStatus::Mismatch
        );
    }

    #[test]
    fn empty_list_requires_an_observed_empty_state() {
        let plan: ListCheck = serde_json::from_value(json!({
            "result_pointer": "/entries",
            "continuation_pointer": "/next",
            "empty_selector": ".empty:visible",
            "rows": []
        }))
        .unwrap();
        let selector = ".empty:visible";
        let notice = "Lista vacía";
        assert!(reference_rows(&plan, &BTreeMap::new()).is_err());
        assert!(!observed_empty_state(selector, notice, &[]));
        let observations = [json!({
            "method": "read",
            "arguments": {"selector": selector},
            "response": {"data": notice}
        })];
        assert!(observed_empty_state(selector, notice, &observations));
        assert!(!observed_empty_state(".other", notice, &observations));
        let reference =
            reference_rows(&plan, &BTreeMap::from([(selector.into(), notice.into())])).unwrap();
        for (actual, expected) in [
            (json!({"entries": [], "next": null}), CheckStatus::Match),
            (json!({"entries": []}), CheckStatus::Mismatch),
            (
                json!({"entries": [{}], "next": null}),
                CheckStatus::Mismatch,
            ),
        ] {
            assert_eq!(check_list(&plan, Ok(&reference), &actual).status, expected);
        }
    }

    #[test]
    fn list_check_requires_every_observed_field_in_order() {
        let mut plan: ListCheck = serde_json::from_value(json!({
            "result_pointer": "/entries",
            "rows": (1..=5).map(|index| json!({
                "subject": format!(".row:nth-child({index}) .subject"),
                "sender": format!(".row:nth-child({index}) .sender"),
            })).collect::<Vec<_>>()
        }))
        .unwrap();
        let mut reads = BTreeMap::new();
        let values = (1..=5)
            .map(|index| {
                let subject = format!("Asunto {index}");
                let sender = format!("Persona {index}");
                reads.insert(format!(".row:nth-child({index}) .subject"), subject.clone());
                reads.insert(format!(".row:nth-child({index}) .sender"), sender.clone());
                json!({"subject":subject,"sender":sender})
            })
            .collect::<Vec<_>>();
        let reference = reference_rows(&plan, &reads).unwrap();
        let mut actual = json!({"entries":values});
        assert_eq!(
            check_list(&plan, Ok(&reference), &actual).status,
            CheckStatus::Match
        );
        actual["entries"].as_array_mut().unwrap().swap(3, 4);
        assert_eq!(
            check_list(&plan, Ok(&reference), &actual).status,
            CheckStatus::Mismatch
        );
        actual["entries"].as_array_mut().unwrap().swap(3, 4);

        plan.continuation_pointer = Some("/next".into());
        assert_eq!(
            check_list(&plan, Ok(&reference), &actual).status,
            CheckStatus::Mismatch
        );
        actual["next"] = json!("synthetic-cursor");
        assert_eq!(
            check_list(&plan, Ok(&reference), &actual).status,
            CheckStatus::Inconclusive
        );

        reads.remove(".row:nth-child(5) .sender");
        let incomplete = reference_rows(&plan, &reads).unwrap_err();
        assert!(incomplete.contains("9 de 10 campos"));
        assert_eq!(
            check_list(&plan, Err(&incomplete), &actual).status,
            CheckStatus::Inconclusive
        );
    }
}
