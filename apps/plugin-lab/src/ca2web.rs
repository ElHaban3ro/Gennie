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
}

#[derive(Serialize)]
pub(crate) struct TrialSummary {
    id: usize,
    status: CheckStatus,
    selected: bool,
}

const MAX_TESTS: usize = 3;

#[derive(Default)]
struct Tests {
    attempts: Vec<(Vec<u8>, Review)>,
    interaction_attempted: bool,
}

impl Tests {
    fn can_test(&self) -> Result<()> {
        if self.interaction_attempted {
            return Err("La prueba anterior intentó una interacción. Continúa el diagnóstico sin volver a ejecutarla automáticamente.".into());
        }
        if self.attempts.len() >= MAX_TESTS {
            return Err("Ca2Web agotó las pruebas de este intento".into());
        }
        Ok(())
    }

    fn select(&mut self, test_id: usize) -> Result<(Vec<u8>, Review)> {
        let index = test_id
            .checked_sub(1)
            .filter(|index| *index < self.attempts.len())
            .ok_or("La entrega no identifica una prueba de este intento")?;
        Ok(self.attempts.swap_remove(index))
    }

    fn last_match(&self) -> Option<usize> {
        self.attempts
            .iter()
            .rposition(|(_, review)| review.check.status == CheckStatus::Match)
            .map(|index| index + 1)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TestReceipt {
    test_id: usize,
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
    };
    let common = if let Some((origin, name)) = codex.delegation() {
        format!(
            "{common}\n\nDelegación de Ca2Web Boss. Construye exactamente una función llamada {name} para {origin}. Prueba solo operaciones de lectura. Si confirmar una escritura requiere aplicarla, entrega la candidata sin esa prueba e indica qué queda pendiente."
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
        let (output, recovery_message) = match flow.invoke(BrowserMode::Analysis(web), &full_prompt)
        {
            Ok(output) => (
                Ok(output),
                "La entrega final no era válida. Se recuperó una prueba que coincidió",
            ),
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::TimedOut) =>
            {
                (
                    Err(error),
                    "Codex agotó el tiempo de entrega. Se recuperó una prueba que coincidió",
                )
            }
            Err(error) => return Err(error),
        };
        let mut trials = tests
            .lock()
            .map_err(|_| "Estado de pruebas de Ca2Web inválido")?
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
                let selected = tests
                    .lock()
                    .map_err(|_| "Estado de pruebas de Ca2Web inválido")?
                    .select(receipt.test_id)?;
                Ok((selected, Some(receipt.test_id)))
            } else {
                let (submission, analysis_bytes, analysis) = decode_submission(&output.data)?;
                if analysis.status == Status::Blocked {
                    return Ok(((analysis_bytes, blocked_review(&analysis)), None));
                }
                let capture = output.capture.ok_or("Falta la captura de Ca2Web")?;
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
            let mut tests = tests
                .lock()
                .map_err(|_| "Estado de pruebas de Ca2Web inválido")?;
            let Some(test_id) = tests.last_match() else {
                return Err(error);
            };
            activity.operational("Ca2Web", recovery_message);
            Ok((tests.select(test_id)?, Some(test_id)))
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
        let tests = tests
            .lock()
            .map_err(|_| "Estado de pruebas de Ca2Web inválido")?;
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
}

fn trial_tool(
    flow: Flow,
    evidence: Arc<Mutex<VisualEvidence>>,
    tests: Arc<Mutex<Tests>>,
) -> ContextTool {
    ContextTool {
        definition: json!({
            "name":"ca2web_test",
            "description":"Prueba el JavaScript candidato en una pestaña nueva. Devuelve un identificador de prueba, el veredicto y la evidencia para corregirlo en esta sesión.",
            "inputSchema":{
                "type":"object",
                "properties":{
                    "analysis":{"type":"object"},
                    "bundle":{"type":"object"},
                    "arguments":{"anyOf":[{"type":"object"},{"type":"null"}]}
                },
                "required":["analysis","bundle","arguments"],
                "additionalProperties":false
            }
        }),
        call: Box::new(move |payload, context| {
            context.check()?;
            let (submission, analysis_bytes, analysis) =
                decode_submission(&serde_json::to_vec(&payload)?)?;
            let mut tests = tests
                .lock()
                .map_err(|_| "Estado de pruebas de Ca2Web inválido")?;
            tests.can_test()?;
            let capture = evidence
                .lock()
                .map_err(|_| "Estado de captura inválido")?
                .capture()
                .ok_or("Captura la vista de destino antes de probar")?;
            let trace = flow.activity.child();
            let number = tests.attempts.len() + 1;
            flow.activity
                .operational("Ca2Web", format!("Prueba {number} de {MAX_TESTS}"));
            let checked = flow.complete(submission, &analysis, &capture, context, &trace);
            tests.interaction_attempted = interaction_was_attempted(&trace);
            if let Ok(mut evidence) = evidence.lock() {
                evidence.renew_inspection_budget();
            }
            let label = format!("Prueba {number} · {}", checked.check.status.label());
            flow.activity
                .detail("Ca2Web", &label, &checked.check.detail);
            flow.activity.record("Ca2Web", label);
            let can_retry = !tests.interaction_attempted && number < MAX_TESTS;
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
                "operations":trace.snapshot(), "can_retry":can_retry,
                "interaction_attempted":tests.interaction_attempted
            });
            tests.attempts.push((analysis_bytes, checked));
            Ok(feedback)
        }),
    }
}

fn interaction_was_attempted(trace: &ActivityLog) -> bool {
    trace.snapshot().iter().any(|entry| {
        entry.source == "Navegador"
            && !matches!(
                entry.message.split(" · ").next(),
                Some(
                    "browser.navigate"
                        | "browser.read"
                        | "browser.snapshot"
                        | "browser.find"
                        | "browser.wait_for"
                        | "browser.tabs"
                        | "browser.history"
                        | "browser.follow"
                        | "browser.scroll"
                )
            )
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
    fn invoke(&self, mode: BrowserMode<'_>, prompt: &str) -> Result<crate::codex::CodexOutput> {
        Ok(self
            .codex
            .invoke(mode, prompt, &self.cancelled, self.start, &self.activity)?)
    }

    fn complete(
        &self,
        submission: Submission,
        analysis: &Analysis,
        capture: &CapturedAnalysis,
        context: CallContext,
        trace: &ActivityLog,
    ) -> Review {
        let (mut artifact, arguments) = match prepare_trial(submission, analysis, capture) {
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
        self.activity
            .operational("Ca2Web", "Ejecutando la rutina con el navegador del banco");
        let source = artifact.functions[0]
            .implementation
            .as_deref()
            .expect("Implementación validada");
        let arguments = Value::Object(arguments);
        let result = match runner::execute(
            self.codex.browser(),
            origin,
            source,
            arguments.clone(),
            context.with_shutdown(self.cancelled.clone()),
            runner::ExecutionOptions {
                collect_evidence: true,
                read_only: self.codex.delegation().is_some(),
            },
            Some(trace),
        ) {
            Ok(result) => result,
            Err(error) => {
                return review(
                    Some(artifact),
                    CheckStatus::ExecutionFailed,
                    error.to_string(),
                );
            }
        };
        artifact.functions[0].verified = true;
        let actual = &result.result["data"];
        if let Ok(preview) = serde_json::to_string_pretty(actual)
            && preview.len() <= 4096
        {
            trace.report("Resultado de prueba", preview.clone());
            self.activity.report("Resultado real de la prueba", preview);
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
        let evidence = json!({
            "request":self.request, "analysis":analysis, "arguments":arguments, "result":actual,
            "browser_observations":result.observations, "matched_reference_rows":matched_reference_rows
        }).to_string();
        if evidence.len() > 64 * 1024 {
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
                    && looks_like_list(actual) =>
            {
                review(
                    Some(artifact),
                    CheckStatus::Inconclusive,
                    "Faltó una referencia completa de filas observadas para acreditar la lista.",
                )
            }
            Ok(check) => Review {
                artifact: Some(artifact),
                check,
                trials: Vec::new(),
                interaction_attempted: false,
            },
            Err(error) => review(Some(artifact), CheckStatus::Inconclusive, error.to_string()),
        }
    }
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
        check: Check {
            status,
            detail: detail.into(),
        },
    }
}

fn decode_submission(data: &[u8]) -> Result<(Submission, Vec<u8>, Analysis)> {
    if data.len() > bundle::OUTPUT_LIMIT {
        return Err("La entrega de Ca2Web supera el límite del banco".into());
    }
    let submission: Submission = serde_json::from_slice(data)
        .map_err(|_| "Ca2Web debe entregar analysis, bundle y arguments en un solo objeto")?;
    let analysis_bytes = serde_json::to_vec(&submission.analysis)?;
    let analysis = gennie_ca2web::decode(&analysis_bytes)?;
    Ok((submission, analysis_bytes, analysis))
}

fn decode_draft(
    draft: Submission,
    analysis: &Analysis,
    origin: &str,
) -> Result<(Artifact, Option<Map<String, Value>>)> {
    if draft.bundle.is_null() {
        return Err("Falta el manifiesto de la función propuesta por Ca2Web".into());
    }
    if draft.bundle["origin"].as_str() != Some(origin) {
        return Err("El manifiesto usa un origen distinto al observado durante el análisis".into());
    }
    let artifact = bundle::decode(&serde_json::to_vec(&draft.bundle)?)?;
    let function = analysis
        .function
        .as_ref()
        .ok_or("Falta la función del análisis")?;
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
    if parameters.len() != function.parameters.len()
        || function.parameters.iter().any(|parameter| {
            parameters.get(&parameter.name).is_none_or(|definition| {
                definition["type"].as_str() != Some(parameter.r#type.as_str())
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
    let parameters = entry["parameters"]
        .as_object()
        .ok_or("Parámetros inválidos")?;
    if arguments.keys().any(|name| !parameters.contains_key(name)) {
        return Err("La prueba incluye parámetros que no declara la función".into());
    }
    for (name, definition) in parameters {
        let Some(argument) = arguments.get(name) else {
            if definition["required"] != false {
                return Err(format!("Falta el argumento obligatorio {name}").into());
            }
            continue;
        };
        let valid = match definition["type"].as_str() {
            Some("integer") => argument.is_i64() || argument.is_u64(),
            Some("number") => argument.is_number(),
            Some("boolean") => argument.is_boolean(),
            Some("string") => argument.is_string(),
            _ => false,
        };
        let outside_range = argument.as_f64().is_some_and(|number| {
            definition["minimum"]
                .as_f64()
                .is_some_and(|min| number < min)
                || definition["maximum"]
                    .as_f64()
                    .is_some_and(|max| number > max)
        });
        if !valid || outside_range {
            return Err(
                format!("El argumento {name} no cumple el tipo o el rango declarado").into(),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
