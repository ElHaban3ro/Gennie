use crate::{
    ActivityLog, Artifact, Codex, Generation, Method, Result,
    browser::CapturedAnalysis,
    bundle,
    codex::{BrowserMode, ca2web_prompt},
    runner,
};
use gennie_ca2web::{Analysis, CHECK_INSTRUCTIONS, Check, CheckStatus, ListCheck, Status};
use gennie_mcp::CallContext;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, atomic::AtomicBool},
    time::Instant,
};

pub(crate) struct Review {
    pub artifact: Option<Artifact>,
    pub check: Check,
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
        codex,
        request,
        cancelled,
        activity,
        start: Instant::now(),
    };
    let mut full_prompt = ca2web_prompt(common, request);
    activity.record(
        "Ca2Web",
        "Analizando la vista y generando el JavaScript en la misma sesión",
    );
    let mut review = None;
    let outcome = flow
        .invoke(BrowserMode::Analysis, &full_prompt)
        .and_then(|output| {
            let (submission, analysis_bytes, analysis) = decode_submission(&output.data)?;
            let capture = output.capture.ok_or("Falta la captura de Ca2Web")?;
            review = Some(flow.complete(submission, &analysis, &capture, &mut full_prompt));
            Ok(analysis_bytes)
        })
        .map_err(|error| error.to_string());
    Generation {
        method: Method::Ca2Web,
        model: codex.model().into(),
        duration_ms: i64::try_from(flow.start.elapsed().as_millis()).unwrap_or(i64::MAX),
        full_prompt,
        outcome,
        ca2web: review,
    }
}

struct Flow<'a> {
    codex: &'a Codex,
    request: &'a str,
    cancelled: Arc<AtomicBool>,
    activity: &'a ActivityLog,
    start: Instant,
}

impl Flow<'_> {
    fn invoke(&self, mode: BrowserMode, prompt: &str) -> Result<crate::codex::CodexOutput> {
        Ok(self
            .codex
            .invoke(mode, prompt, &self.cancelled, self.start, self.activity)?)
    }

    fn complete(
        &self,
        submission: Submission,
        analysis: &Analysis,
        capture: &CapturedAnalysis,
        full_prompt: &mut String,
    ) -> Review {
        if analysis.status == Status::Blocked {
            return review(
                None,
                CheckStatus::Blocked,
                "El análisis documentó un impedimento antes de generar la rutina.",
            );
        }
        if !capture.inspected {
            return review(
                None,
                CheckStatus::NotRun,
                "La vista se capturó, pero el análisis no confirmó ningún elemento del DOM.",
            );
        }
        let origin = &capture.origin;
        let reference = analysis
            .list_check
            .as_ref()
            .and_then(|plan| reference_rows(plan, &capture.reads));
        let built = decode_draft(submission, analysis, origin);
        let (mut artifact, arguments) = match built {
            Ok(draft) => draft,
            Err(error) => return review(None, CheckStatus::BuildFailed, error.to_string()),
        };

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
            .record("Ca2Web", "Ejecutando la rutina con el navegador del banco");
        let source = artifact.functions[0]
            .implementation
            .as_deref()
            .expect("Implementación validada");
        let context = CallContext::default().with_shutdown(self.cancelled.clone());
        let arguments = Value::Object(arguments);
        let result = match runner::execute(
            self.codex.browser(),
            origin,
            source,
            arguments.clone(),
            context,
            true,
            None,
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
            self.activity.report("Resultado real de la prueba", preview);
        }
        let mut matched_reference_rows = None;
        if let Some(plan) = &analysis.list_check {
            self.activity.record(
                "Ca2Web",
                "Comparando las filas con la referencia del análisis",
            );
            let check = check_list(plan, reference.as_deref(), actual);
            if check.status != CheckStatus::Match {
                return review(Some(artifact), check.status, check.detail);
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
            .record("Ca2Web", "Comparando la respuesta real con el análisis");
        let check_prompt = format!(
            "{}\n\nEvidencia de la prueba (JSON)\n{evidence}",
            CHECK_INSTRUCTIONS.trim()
        );
        full_prompt.push_str("\n\n");
        full_prompt.push_str(CHECK_INSTRUCTIONS.trim());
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
            },
            Err(error) => review(Some(artifact), CheckStatus::Inconclusive, error.to_string()),
        }
    }
}

fn reference_rows(
    plan: &ListCheck,
    reads: &BTreeMap<String, String>,
) -> Option<Vec<BTreeMap<String, String>>> {
    let mut used = HashSet::new();
    plan.rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|(field, selector)| {
                    if !used.insert(selector) {
                        return None;
                    }
                    Some((field.clone(), reads.get(selector)?.clone()))
                })
                .collect()
        })
        .collect()
}

fn check_list(
    plan: &ListCheck,
    reference: Option<&[BTreeMap<String, String>]>,
    actual: &Value,
) -> Check {
    let (status, detail) = match reference {
        None => (
            CheckStatus::Inconclusive,
            "Faltan lecturas DOM independientes y completas de la lista.",
        ),
        Some(expected) => {
            let rows = actual
                .pointer(&plan.result_pointer)
                .and_then(Value::as_array);
            let coincides = rows.is_some_and(|rows| {
                rows.len() == expected.len()
                    && rows.iter().zip(expected).all(|(row, fields)| {
                        fields.iter().all(|(name, expected)| {
                            row[name].as_str().is_some_and(|value| {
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
            check_list(&plan, Some(&reference), &actual).status,
            CheckStatus::Match
        );
        actual["entries"].as_array_mut().unwrap().swap(3, 4);
        assert_eq!(
            check_list(&plan, Some(&reference), &actual).status,
            CheckStatus::Mismatch
        );
        actual["entries"].as_array_mut().unwrap().swap(3, 4);

        plan.continuation_pointer = Some("/next".into());
        assert_eq!(
            check_list(&plan, Some(&reference), &actual).status,
            CheckStatus::Mismatch
        );
        actual["next"] = json!("synthetic-cursor");
        assert_eq!(
            check_list(&plan, Some(&reference), &actual).status,
            CheckStatus::Inconclusive
        );

        reads.remove(".row:nth-child(5) .sender");
        assert!(reference_rows(&plan, &reads).is_none());
        assert_eq!(
            check_list(&plan, None, &actual).status,
            CheckStatus::Inconclusive
        );
    }
}
