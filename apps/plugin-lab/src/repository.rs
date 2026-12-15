use crate::{
    ActivityLog, Artifact, ArtifactFormat, Attempt, Codex, ComparisonResult, Generation, Method,
    Plugin, Result, Run, RunGroup, RunRequest, Task, bundle, ca2web, gennie,
};
use gennie_db::{Database, Migration, params};
use rusqlite::{OptionalExtension, Row, TransactionBehavior};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, atomic::AtomicBool},
};

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        sql: include_str!("../migrations/0001_lab.sql"),
    },
    Migration {
        version: 2,
        sql: include_str!("../migrations/0002_codex_attempts.sql"),
    },
    Migration {
        version: 3,
        sql: include_str!("../migrations/0003_function_results.sql"),
    },
    Migration {
        version: 4,
        sql: include_str!("../migrations/0004_recipe_format.sql"),
    },
    Migration {
        version: 5,
        sql: include_str!("../migrations/0005_codex_activity.sql"),
    },
    Migration {
        version: 6,
        sql: include_str!("../migrations/0006_lab_javascript.sql"),
    },
    Migration {
        version: 7,
        sql: include_str!("../migrations/0007_construction_prompt.sql"),
    },
    Migration {
        version: 8,
        sql: include_str!("../migrations/0008_generation_method.sql"),
    },
    Migration {
        version: 9,
        sql: include_str!("../migrations/0009_function_plan.sql"),
    },
    Migration {
        version: 10,
        sql: include_str!("../migrations/0010_run_groups.sql"),
    },
    Migration {
        version: 11,
        sql: include_str!("../migrations/0011_ca2web_analysis.sql"),
    },
    Migration {
        version: 12,
        sql: include_str!("../migrations/0012_ca2web_validation.sql"),
    },
    Migration {
        version: 13,
        sql: include_str!("../migrations/0013_comparison_ratings.sql"),
    },
    Migration {
        version: 14,
        sql: include_str!("../migrations/0014_comparison_evidence.sql"),
    },
];

#[derive(Clone)]
pub struct Lab(Database);

impl Lab {
    pub fn new(database: Database) -> Result<Self> {
        database.migrate("plugin_lab", MIGRATIONS)?;
        Ok(Self(database))
    }

    pub fn construction_prompt(&self) -> Result<String> {
        self.0.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT body FROM construction_prompt WHERE id = 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or_else(|| bundle::INSTRUCTIONS.trim_end().into()))
        })
    }

    pub fn save_construction_prompt(&self, original: &str, body: &str) -> Result<()> {
        let body = body.trim();
        if body.is_empty()
            || body.len() > 16_000
            || body
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        {
            return Err("Escribe un prompt de construcción de hasta 16 KB".into());
        }
        self.0.with_connection(|connection| {
            changed(connection.execute(
                "INSERT INTO construction_prompt (id, body)
                 SELECT 1, ?1 WHERE COALESCE((SELECT body FROM construction_prompt WHERE id = 1), ?3) = ?2
                 ON CONFLICT (id) DO UPDATE SET body = excluded.body",
                params![body, original, bundle::INSTRUCTIONS.trim_end()],
            )?)
        })
    }

    pub fn generation_instructions(&self) -> Result<String> {
        Ok(format!(
            "{}\n\n{}",
            self.construction_prompt()?.trim_end(),
            crate::runner::BROWSER_API.trim_end(),
        ))
    }

    pub fn codex_prompt(&self, request: &str) -> Result<String> {
        Ok(crate::codex::full_prompt(
            &self.generation_instructions()?,
            request,
        ))
    }

    pub fn tasks(&self) -> Result<Vec<Task>> {
        self.0.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT t.id, t.revision, t.title, t.prompt, a.model, a.duration_ms, a.failure,
                        g.model, g.duration_ms, g.failure, c.model, c.duration_ms, c.failure
                 FROM tasks t LEFT JOIN codex_attempts a ON a.run_id = (
                     SELECT r.id FROM runs r JOIN codex_attempts recent ON recent.run_id = r.id
                     WHERE task_id = t.id AND task_revision = t.revision AND recent.method = 'codex'
                     ORDER BY r.id DESC LIMIT 1
                 ) LEFT JOIN codex_attempts g ON g.run_id = (
                     SELECT r.id FROM runs r JOIN codex_attempts recent ON recent.run_id = r.id
                     WHERE task_id = t.id AND task_revision = t.revision AND recent.method = 'gennie'
                     ORDER BY r.id DESC LIMIT 1
                 ) LEFT JOIN codex_attempts c ON c.run_id = (
                     SELECT r.id FROM runs r JOIN codex_attempts recent ON recent.run_id = r.id
                     WHERE task_id = t.id AND task_revision = t.revision AND recent.method = 'ca2web'
                     ORDER BY r.id DESC LIMIT 1
                 )
                 WHERE t.removed = 0 ORDER BY t.id",
            )?;
            Ok(statement
                .query_map([], |row| {
                    Ok(Task {
                        id: row.get(0)?,
                        revision: row.get(1)?,
                        title: row.get(2)?,
                        prompt: row.get(3)?,
                        latest: read_attempt(row, 4)?,
                        latest_gennie: read_attempt(row, 7)?,
                        latest_ca2web: read_attempt(row, 10)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn add(&self, title: &str, prompt: &str) -> Result<i64> {
        let (title, prompt) = validate(title, prompt)?;
        self.0.with_connection(|connection| {
            Ok(connection.query_row(
                "INSERT INTO tasks (title, prompt) VALUES (?1, ?2) RETURNING id",
                params![title, prompt],
                |row| row.get(0),
            )?)
        })
    }

    pub fn edit(&self, id: i64, revision: i64, title: &str, prompt: &str) -> Result<()> {
        let (title, prompt) = validate(title, prompt)?;
        self.0.with_connection(|connection| {
            changed(connection.execute(
                "UPDATE tasks SET revision = revision + (title <> ?3 OR prompt <> ?4),
                        title = ?3, prompt = ?4
                 WHERE id = ?1 AND revision = ?2 AND removed = 0",
                params![id, revision, title, prompt],
            )?)
        })
    }

    pub fn remove(&self, id: i64, revision: i64) -> Result<()> {
        self.0.with_connection(|connection| {
            changed(connection.execute(
                "UPDATE tasks SET removed = 1 WHERE id = ?1 AND revision = ?2 AND removed = 0",
                params![id, revision],
            )?)
        })
    }

    pub fn history(&self, task_id: i64) -> Result<Vec<Run>> {
        self.0.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT r.id, r.task_revision, r.title, r.prompt, r.repeated_from, r.created_at,
                        a.model, a.duration_ms, a.failure, a.method, r.group_id, a.ca2web_check_json,
                        CASE WHEN a.format <> 'ca2web_analysis' THEN a.name END
                 FROM runs r LEFT JOIN codex_attempts a ON a.run_id = r.id
                 WHERE r.task_id = ?1 ORDER BY r.id DESC",
            )?;
            Ok(statement
                .query_map([task_id], |row| {
                    let mut run = read_run(row)?;
                    run.attempt = read_attempt(row, 6)?;
                    run.method = read_method(row, 9)?;
                    run.group_id = row.get(10)?;
                    run.check = read_ca2web_check(row, 11)?;
                    run.plugin = read_plugin(row, &run, 12, 6)?;
                    Ok(run)
                })?
                .collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn history_groups(&self, task_id: i64) -> Result<Vec<RunGroup>> {
        let mut groups: Vec<RunGroup> = Vec::new();
        let mut positions = HashMap::new();
        for run in self.history(task_id)? {
            if let Some(group_id) = run.group_id {
                let position = *positions.entry(group_id).or_insert_with(|| {
                    groups.push(RunGroup { runs: Vec::new() });
                    groups.len() - 1
                });
                groups[position].runs.push(run);
            } else {
                groups.push(RunGroup { runs: vec![run] });
            }
        }
        for group in &mut groups {
            group.runs.reverse();
        }
        Ok(groups)
    }

    pub fn run_group(&self, id: i64) -> Result<RunGroup> {
        let runs = self.read_runs(id, true)?;
        if runs.is_empty() {
            return Err(rusqlite::Error::QueryReturnedNoRows.into());
        }
        Ok(RunGroup { runs })
    }

    pub fn run(&self, id: i64) -> Result<Run> {
        self.read_runs(id, false)?
            .into_iter()
            .next()
            .ok_or_else(|| rusqlite::Error::QueryReturnedNoRows.into())
    }

    fn read_runs(&self, id: i64, include_group: bool) -> Result<Vec<Run>> {
        self.0.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT r.id, r.task_revision, r.title, r.prompt, r.repeated_from, r.created_at,
                        a.model, a.duration_ms, a.failure,
                        CASE WHEN a.format <> 'ca2web_analysis' THEN a.name END,
                        r.full_prompt, a.activity_json, a.method, r.group_id,
                        COALESCE(a.ca2web_analysis_json, CASE WHEN a.format = 'ca2web_analysis' THEN a.source END),
                        a.ca2web_check_json
                 FROM runs r LEFT JOIN codex_attempts a ON a.run_id = r.id
                 WHERE r.id = ?1 OR (?2 AND r.group_id = (SELECT group_id FROM runs WHERE id = ?1))
                 ORDER BY r.id",
            )?;
            Ok(statement
                .query_map(params![id, include_group], |row| {
                    let mut run = read_run(row)?;
                    run.attempt = read_attempt(row, 6)?;
                    run.full_prompt = row.get(10)?;
                    run.method = read_method(row, 12)?;
                    run.group_id = row.get(13)?;
                    if let Some(activity) = row.get::<_, Option<String>>(11)? {
                        run.activity = serde_json::from_str(&activity).map_err(|error| {
                            rusqlite::Error::FromSqlConversionFailure(
                                11,
                                rusqlite::types::Type::Text,
                                Box::new(error),
                            )
                        })?;
                    }
                    if let Some(json) = row.get::<_, Option<String>>(14)? {
                        run.analysis = Some(serde_json::from_str(&json).map_err(|error| {
                            rusqlite::Error::FromSqlConversionFailure(14, rusqlite::types::Type::Text, Box::new(error))
                        })?);
                    }
                    run.check = read_ca2web_check(row, 15)?;
                    run.plugin = read_plugin(row, &run, 9, 6)?;
                    Ok(run)
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    pub fn plugins(&self) -> Result<Vec<Plugin>> {
        self.0.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT run_id, name, model, method FROM codex_attempts WHERE failure IS NULL AND format <> 'ca2web_analysis' ORDER BY run_id DESC",
            )?;
            Ok(statement.query_map([], |row| {
                Ok(Plugin { run_id: row.get(0)?, name: row.get(1)?, model: row.get(2)?, method: read_method(row, 3)? })
            })?.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn artifact(&self, run_id: i64) -> Result<Artifact> {
        self.read_artifact(
            "SELECT name, description, source, functions_json, format FROM codex_attempts
             WHERE run_id = ?1 AND failure IS NULL AND format <> 'ca2web_analysis'",
            [run_id],
        )
    }

    fn read_artifact(&self, query: &str, parameters: impl rusqlite::Params) -> Result<Artifact> {
        self.0.with_connection(|connection| {
            let (name, description, source, raw_functions, raw_format) =
                connection.query_row(query, parameters, |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, String>(4)?,
                    ))
                })?;
            let functions = raw_functions
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?
                .unwrap_or_default();
            let format = match raw_format.as_str() {
                "lab_javascript" => ArtifactFormat::LabJavascript,
                "gennie_manifest" => ArtifactFormat::GennieManifest,
                "legacy_python" => ArtifactFormat::LegacyPython,
                _ => return Err("Formato de plugin desconocido".into()),
            };
            Ok(Artifact {
                format,
                name,
                description,
                source,
                functions,
            })
        })
    }

    pub fn test_function(
        &self,
        browser: &crate::Browser,
        run_id: i64,
        name: &str,
        arguments: Value,
        cancelled: Arc<AtomicBool>,
    ) -> Result<Value> {
        let artifact = self.artifact(run_id)?;
        let (result, implementation) =
            execute_function(&artifact, browser, name, arguments, cancelled, None)?;
        if result["executed"] == true {
            self.update_function(run_id, name, implementation, None)?;
        }
        Ok(result)
    }

    pub fn test_comparison_function(
        &self,
        browser: &crate::Browser,
        target: (i64, i64),
        name: &str,
        arguments: Value,
        cancelled: Arc<AtomicBool>,
        activity: &ActivityLog,
    ) -> Result<Value> {
        let (batch_id, run_id) = target;
        let artifact = self.read_artifact(
            "SELECT plugin_name, plugin_description, manifest, functions_json, format FROM comparison_evidence
             WHERE batch_id = ?1 AND run_id = ?2 AND generation_error IS NULL AND format = 'lab_javascript'",
            [batch_id, run_id],
        )?;
        let (result, implementation) = execute_function(
            &artifact,
            browser,
            name,
            arguments,
            cancelled,
            Some(activity),
        )?;
        if result["executed"] == true {
            self.update_function(run_id, name, implementation, None)?;
        }
        Ok(result)
    }

    pub fn begin_comparison(&self, run_id: i64) -> Result<i64> {
        self.0.with_connection(|connection| {
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let batch_id: i64 = tx.query_row(
                "INSERT INTO comparison_batches (group_id)
                 SELECT group_id FROM runs WHERE id = ?1 AND group_id IS NOT NULL RETURNING id",
                [run_id],
                |row| row.get(0),
            )?;
            tx.execute(
                "INSERT INTO comparison_evidence
                 (batch_id, run_id, task_id, task_revision, task_title, task_prompt, full_prompt,
                  model, generation_duration_ms, generation_error, format, plugin_name,
                  plugin_description, manifest, functions_json, generation_activity_json, analysis_json, check_json)
                 SELECT b.id, r.id, r.task_id, r.task_revision, r.title, r.prompt, r.full_prompt,
                        a.model, a.duration_ms, a.failure, a.format, a.name, a.description,
                        CASE WHEN a.format <> 'ca2web_analysis' THEN a.source END,
                        a.functions_json, a.activity_json,
                        COALESCE(a.ca2web_analysis_json, CASE WHEN a.format = 'ca2web_analysis' THEN a.source END),
                        a.ca2web_check_json
                 FROM comparison_batches b JOIN runs r ON r.group_id = b.group_id
                 JOIN codex_attempts a ON a.run_id = r.id WHERE b.id = ?1",
                [batch_id],
            )?;
            tx.commit()?;
            Ok(batch_id)
        })
    }

    pub fn save_comparison_result(
        &self,
        batch_id: i64,
        result: ComparisonResult<'_>,
    ) -> Result<()> {
        let tags = serde_json::to_string(result.tags)?;
        let arguments = result.arguments.map(serde_json::to_string).transpose()?;
        let activity = serde_json::to_string(result.activity)?;
        self.0.with_connection(|connection| {
            changed(connection.execute(
                "INSERT INTO comparison_results (batch_id, method, run_id, function_name, outcome, duration_ms, tags_json, error, arguments_json, test_activity_json)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10
                 WHERE ?3 IS NULL OR EXISTS (
                    SELECT 1 FROM comparison_batches b
                    JOIN runs r ON r.group_id = b.group_id
                    JOIN codex_attempts a ON a.run_id = r.id
                    WHERE b.id = ?1 AND r.id = ?3 AND a.method = ?2
                 )
                 ON CONFLICT (batch_id, method) DO UPDATE SET tags_json = excluded.tags_json",
                params![batch_id, result.method.key(), result.run_id, result.function_name, result.outcome.key(), result.duration_ms, tags, result.error, arguments, activity],
            )?)
        })
    }

    pub fn edit_function(
        &self,
        run_id: i64,
        name: &str,
        expected: &str,
        replacement: &str,
    ) -> Result<()> {
        self.update_function(
            run_id,
            name,
            expected,
            Some(crate::bundle::checked_source(replacement)?),
        )
    }

    fn update_function(
        &self,
        run_id: i64,
        name: &str,
        expected: &str,
        replacement: Option<&str>,
    ) -> Result<()> {
        self.0.with_connection(|connection| {
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let json: String = tx.query_row(
                "SELECT functions_json FROM codex_attempts WHERE run_id = ?1 AND format = 'lab_javascript'",
                [run_id],
                |row| row.get(0),
            )?;
            let mut functions: Vec<crate::GeneratedFunction> = serde_json::from_str(&json)?;
            let function = functions
                .iter_mut()
                .find(|function| function.name == name)
                .ok_or("La receta ya no está en el manifiesto guardado")?;
            if function.implementation.as_deref() != Some(expected) {
                return Err("El código cambió en otra sesión; vuelve a abrir la función".into());
            }
            if let Some(replacement) = replacement {
                if replacement == expected {
                    return Ok(());
                }
                function.implementation = Some(replacement.into());
                function.verified = false;
            } else {
                function.verified = true;
            }
            let edited_check = if replacement.is_some() {
                Some(serde_json::to_string(&gennie_ca2web::Check {
                    status: gennie_ca2web::CheckStatus::NotRun,
                    detail: "La rutina se editó después de la prueba automática".into(),
                })?)
            } else { None };
            tx.execute(
                "UPDATE codex_attempts SET functions_json = ?2,
                 ca2web_check_json = CASE WHEN method = 'ca2web' THEN COALESCE(?3, ca2web_check_json) ELSE ca2web_check_json END
                 WHERE run_id = ?1",
                params![run_id, serde_json::to_string(&functions)?, edited_check],
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    pub fn prepare(&self, task_id: i64, revision: i64) -> Result<RunRequest> {
        self.0.with_connection(|connection| {
            connection
                .query_row(
                    "SELECT id, revision, title, prompt, NULL FROM tasks
                 WHERE id = ?1 AND revision = ?2 AND removed = 0",
                    params![task_id, revision],
                    read_request,
                )
                .optional()?
                .ok_or_else(|| "La tarea ya no está disponible o cambió en otra sesión".into())
        })
    }

    pub fn prepare_repeat(&self, run_id: i64) -> Result<RunRequest> {
        self.0.with_connection(|connection| {
            Ok(connection.query_row(
                "SELECT task_id, task_revision, title, prompt, id FROM runs WHERE id = ?1",
                [run_id],
                read_request,
            )?)
        })
    }

    pub fn prepare_batch(&self, task_id: i64, revision: i64) -> Result<RunRequest> {
        let mut request = self.prepare(task_id, revision)?;
        request.instructions = Some(self.generation_instructions()?.into());
        Ok(request)
    }

    pub fn prepare_group(&self, mut request: RunRequest) -> Result<RunRequest> {
        let id = self.0.with_connection(|connection| {
            Ok(connection.query_row(
                "INSERT INTO run_groups DEFAULT VALUES RETURNING id",
                [],
                |row| row.get(0),
            )?)
        })?;
        request.group_id = Some(id);
        Ok(request)
    }

    pub fn execute(
        &self,
        request: RunRequest,
        codex: &Codex,
        method: Method,
        cancelled: Arc<AtomicBool>,
        activity: &ActivityLog,
    ) -> Result<i64> {
        let instructions: Arc<str> = match &request.instructions {
            Some(instructions) => instructions.clone(),
            None => self.generation_instructions()?.into(),
        };
        let generation = match method {
            Method::Codex => codex.generate(
                crate::codex::full_prompt(&instructions, &request.prompt),
                &cancelled,
                activity,
            ),
            Method::Gennie => gennie::generate(
                codex.browser(),
                codex.model(),
                &instructions,
                &request.prompt,
                &cancelled,
                activity,
            ),
            Method::Ca2Web => {
                ca2web::generate(codex, &instructions, &request.prompt, cancelled, activity)
            }
        };
        self.record_with_activity(request, generation, activity)
    }

    #[cfg(test)]
    fn record(&self, request: RunRequest, generation: Generation) -> Result<i64> {
        self.record_with_activity(request, generation, &ActivityLog::default())
    }

    fn record_with_activity(
        &self,
        request: RunRequest,
        generation: Generation,
        activity: &ActivityLog,
    ) -> Result<i64> {
        let analysis = generation.method == Method::Ca2Web;
        let review = generation.ca2web;
        let artifact = review.as_ref().and_then(|review| review.artifact.as_ref());
        let format = if analysis && artifact.is_none() {
            "ca2web_analysis"
        } else {
            "lab_javascript"
        };
        let mut analysis_json = None;
        let check_json = review
            .as_ref()
            .map(|review| serde_json::to_string(&review.check))
            .transpose()?;
        let outcome = generation.outcome.and_then(|data| {
            let artifact = if analysis {
                if data.len() > bundle::OUTPUT_LIMIT {
                    return Err("El análisis supera el límite del banco".into());
                }
                let result = gennie_ca2web::decode(&data).map_err(|error| error.to_string())?;
                let source = serde_json::to_string(&result).map_err(|error| error.to_string())?;
                if let Some(artifact) = artifact {
                    analysis_json = Some(source);
                    artifact
                } else {
                    return Ok(("Análisis de Ca2Web".into(), result.analysis, source, None));
                }
            } else {
                let name = (generation.method == Method::Codex)
                    .then(|| crate::codex::requested_name(&request.prompt))
                    .flatten();
                &bundle::decode_for_request(&data, name).map_err(|error| error.to_string())?
            };
            let functions =
                serde_json::to_string(&artifact.functions).map_err(|error| error.to_string())?;
            Ok((
                artifact.name.clone(),
                artifact.description.clone(),
                artifact.source.clone(),
                Some(functions),
            ))
        });
        activity.record(
            "Banco",
            match (analysis, outcome.is_ok()) {
                (true, true) => review
                    .as_ref()
                    .map_or("Análisis de Ca2Web guardado", |review| {
                        review.check.status.label()
                    }),
                (true, false) => "El intento terminó sin una propuesta válida",
                (false, true) => "Recibió el manifiesto y el código JavaScript",
                (false, false) => "El intento terminó sin guardar un plugin",
            },
        );
        let activity = activity.stored();
        self.0.with_connection(|connection| {
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let run_id = tx.query_row(
                "INSERT INTO runs (task_id, task_revision, title, prompt, repeated_from, full_prompt, group_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) RETURNING id",
                params![request.task_id, request.revision, request.title, request.prompt, request.repeated_from, generation.full_prompt, request.group_id],
                |row| row.get::<_, i64>(0),
            )?;
            let (failure, name, description, source, functions_json) = match outcome {
                Ok((name, description, source, functions)) => (None, Some(name), Some(description), Some(source), functions),
                Err(error) => (Some(error), None, None, None, None),
            };
            tx.execute(
                "INSERT INTO codex_attempts (run_id, model, duration_ms, failure, name, description, source, functions_json, format, activity_json, method, ca2web_analysis_json, ca2web_check_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![run_id, generation.model, generation.duration_ms, failure, name, description, source, functions_json, format, serde_json::to_string(&activity)?, generation.method.key(), analysis_json, check_json],
            )?;
            tx.commit()?;
            Ok(run_id)
        })
    }
}

fn execute_function<'a>(
    artifact: &'a Artifact,
    browser: &crate::Browser,
    name: &str,
    arguments: Value,
    cancelled: Arc<AtomicBool>,
    activity: Option<&ActivityLog>,
) -> Result<(Value, &'a str)> {
    if artifact.format != ArtifactFormat::LabJavascript {
        return Err("Genera una nueva rutina JavaScript para poder probarla en el banco".into());
    }
    let function = artifact
        .functions
        .iter()
        .find(|function| function.name == name)
        .ok_or("La función no pertenece al manifiesto guardado")?;
    let implementation = function
        .implementation
        .as_deref()
        .ok_or("Falta el JavaScript guardado")?;
    let entry: Value = serde_json::from_str(&function.source)?;
    gennie_browser::routines::validate_saved_arguments(&entry["parameters"], &arguments)?;
    let manifest: Value = serde_json::from_str(&artifact.source)?;
    let origin = manifest["origin"]
        .as_str()
        .ok_or("Falta el origen del manifiesto")?;
    let context = gennie_mcp::CallContext::default().with_shutdown(cancelled);
    context.check()?;
    let result = crate::runner::execute(
        browser,
        origin,
        implementation,
        arguments,
        context,
        crate::runner::ExecutionOptions::default(),
        activity,
    )?
    .result;
    Ok((result, implementation))
}

fn validate<'a>(title: &'a str, prompt: &'a str) -> Result<(&'a str, &'a str)> {
    let (title, prompt) = (title.trim(), prompt.trim());
    if !(1..=100).contains(&title.chars().count()) || title.chars().any(char::is_control) {
        return Err("El título debe tener entre 1 y 100 caracteres en una sola línea".into());
    }
    if !(1..=8_000).contains(&prompt.chars().count())
        || prompt
            .chars()
            .any(|character| character.is_control() && character != '\n')
    {
        return Err("El prompt debe tener entre 1 y 8000 caracteres y admitir solo saltos de línea como controles".into());
    }
    Ok((title, prompt))
}

fn changed(affected: usize) -> Result<()> {
    if affected == 1 {
        Ok(())
    } else {
        Err("El registro ya no está disponible o la tarea cambió en otra sesión".into())
    }
}

fn read_run(row: &Row<'_>) -> rusqlite::Result<Run> {
    Ok(Run {
        method: Method::Codex,
        id: row.get(0)?,
        group_id: None,
        revision: row.get(1)?,
        title: row.get(2)?,
        prompt: row.get(3)?,
        repeated_from: row.get(4)?,
        created_at: row.get(5)?,
        full_prompt: None,
        activity: Vec::new(),
        attempt: None,
        plugin: None,
        analysis: None,
        check: None,
    })
}

fn read_plugin(
    row: &Row<'_>,
    run: &Run,
    name: usize,
    model: usize,
) -> rusqlite::Result<Option<Plugin>> {
    row.get::<_, Option<String>>(name)?
        .map(|name| {
            Ok(Plugin {
                run_id: run.id,
                method: run.method,
                name,
                model: row.get(model)?,
            })
        })
        .transpose()
}

fn read_request(row: &Row<'_>) -> rusqlite::Result<RunRequest> {
    Ok(RunRequest {
        task_id: row.get(0)?,
        revision: row.get(1)?,
        title: row.get(2)?,
        prompt: row.get(3)?,
        repeated_from: row.get(4)?,
        group_id: None,
        instructions: None,
    })
}

fn read_method(row: &Row<'_>, index: usize) -> rusqlite::Result<Method> {
    Ok(Method::from_key(
        row.get::<_, Option<String>>(index)?
            .as_deref()
            .unwrap_or("codex"),
    ))
}

fn read_ca2web_check(
    row: &Row<'_>,
    index: usize,
) -> rusqlite::Result<Option<gennie_ca2web::Check>> {
    row.get::<_, Option<String>>(index)?
        .map(|json| {
            serde_json::from_str(&json).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    index,
                    rusqlite::types::Type::Text,
                    Box::new(error),
                )
            })
        })
        .transpose()
}

fn read_attempt(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<Attempt>> {
    let Some(model) = row.get(index)? else {
        return Ok(None);
    };
    Ok(Some(Attempt {
        model,
        duration_ms: row.get(index + 1)?,
        failure: row.get(index + 2)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ca2web_prompt_for_a_new_mail_service_uses_that_tasks_request() -> Result<()> {
        let lab = Lab::new(Database::memory()?)?;
        let request = "Lista los cinco correos más recientes del webmail de ejemplo.";
        let id = lab.add("Listar correos del webmail de ejemplo", request)?;
        let task = lab.prepare(id, 1)?;
        let prompt = crate::codex::ca2web_prompt(&lab.generation_instructions()?, &task.prompt);
        assert!(prompt.ends_with(&format!("\n\nSolicitud:\n{request}")));
        assert!(!prompt.to_lowercase().contains("gmail"));
        Ok(())
    }

    #[test]
    fn construction_prompt_is_shared_and_editable() -> Result<()> {
        let database = Database::memory()?;
        let lab = Lab::new(database.clone())?;
        let original = lab.construction_prompt()?;
        assert!(original.contains("paginación"));
        assert!(original.contains("## Plan de funciones"));
        let revision = format!("{original}\nInstrucción de prueba");
        lab.save_construction_prompt(&original, &revision)?;
        assert!(
            lab.save_construction_prompt(&original, "Edición obsoleta")
                .is_err()
        );
        let lab = Lab::new(database)?;
        let prompt = lab.codex_prompt("Solicitud de prueba")?;
        assert!(prompt.starts_with(&revision));
        assert!(prompt.ends_with("\n\nSolicitud:\nSolicitud de prueba"));
        Ok(())
    }

    #[test]
    fn function_plan_migration_preserves_the_saved_prompt() -> Result<()> {
        let database = Database::memory()?;
        database.migrate("plugin_lab", &MIGRATIONS[..8])?;
        database.with_connection(|connection| {
            connection.execute(
                "INSERT INTO construction_prompt (id, body) VALUES (1, 'Reglas propias')",
                [],
            )?;
            Ok(())
        })?;
        let lab = Lab::new(database.clone())?;
        let expected = bundle::INSTRUCTIONS
            .split_once("## Plan de funciones")
            .unwrap()
            .1
            .split_once("\n\nsource es")
            .unwrap()
            .0;
        let prompt = lab.construction_prompt()?;
        assert_eq!(
            prompt,
            format!("Reglas propias\n\n## Plan de funciones{expected}")
        );
        assert_eq!(Lab::new(database)?.construction_prompt()?, prompt);
        Ok(())
    }

    fn generated() -> Generation {
        Generation {
            ca2web: None,
            method: Method::Codex,
            model: Codex::DEFAULT_MODEL.into(),
            duration_ms: 1200,
            full_prompt: "Instrucciones completas".into(),
            outcome: Ok(serde_json::json!({
                "format": bundle::FORMAT,
                "id": "correo",
                "name": "Correo de ejemplo",
                "description": "Ejemplo",
                "origin": "https://example.com",
                "functions": [{
                    "name": "listar",
                    "description": "Devuelve un objeto",
                    "parameters": {},
                    "source": "return {};"
                }]
            })
            .to_string()
            .into_bytes()),
        }
    }

    #[test]
    fn manual_trial_rejects_string_confirmation_before_javascript() -> Result<()> {
        let bundle = serde_json::json!({
            "format":bundle::FORMAT,"id":"board","name":"Tablero","description":"Prueba",
            "origin":"https://example.test",
            "functions":[{"name":"edit","description":"Vista previa",
                "parameters":{"confirm":{"type":"boolean","required":false}},
                "source":"return Boolean(args.confirm);"}]
        });
        let artifact = bundle::decode(&serde_json::to_vec(&bundle)?)?;
        let browser = crate::Browser::from_controller(gennie_browser::Controller::new(
            std::path::PathBuf::new(),
        ));
        let error = execute_function(
            &artifact,
            &browser,
            "edit",
            serde_json::json!({"confirm":"false"}),
            Arc::new(AtomicBool::new(false)),
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("confirm"));
        Ok(())
    }

    #[test]
    fn ca2web_proposal_is_an_analysis_and_stays_out_of_plugins() -> Result<()> {
        let lab = Lab::new(Database::memory()?)?;
        let task = lab.tasks()?.remove(0);
        let data = serde_json::json!({
            "format":"ca2web-analysis-v1", "status":"ready", "analysis":"Hay una tabla visible",
            "context":[], "navigation":["Abrir la tabla"], "uncertainties":[],
            "function":{"name":"listar","purpose":"Lista resultados","parameters":[],"output_fields":["hora"],"pagination":"Sin paginación"}
        });
        let id = lab.record(
            lab.prepare(task.id, task.revision)?,
            Generation {
                method: Method::Ca2Web,
                outcome: Ok(serde_json::to_vec(&data)?),
                ..generated()
            },
        )?;
        let run = lab.run(id)?;
        assert_eq!(run.method, Method::Ca2Web);
        let analysis = run.analysis.unwrap();
        assert_eq!(analysis.function.unwrap().name, "listar");
        assert!(analysis.suggestions.is_empty());
        assert!(run.plugin.is_none() && lab.plugins()?.is_empty());
        assert!(lab.artifact(id).is_err());
        assert!(lab.tasks()?[0].latest_ca2web.is_some());

        let ordinary = generated();
        let mut artifact = bundle::decode(&ordinary.outcome.unwrap())?;
        artifact.functions[0].verified = true;
        let mut with_suggestions = data;
        with_suggestions["suggestions"] = serde_json::json!([
            {"kind":"field","title":"Disponibilidad","benefit":"Comparar opciones vigentes",
                "evidence":"La fila muestra un indicador de disponibilidad"},
            {"kind":"function","title":"Incompleta"},
            {"kind":"function","title":"Filtrar resultados","benefit":"Consultar un subconjunto",
                "evidence":"Hay un formulario de filtros en la vista"}
        ]);
        let generated_id = lab.record(
            lab.prepare(task.id, task.revision)?,
            Generation {
                method: Method::Ca2Web,
                outcome: Ok(serde_json::to_vec(&with_suggestions)?),
                ca2web: Some(ca2web::Review {
                    artifact: Some(artifact),
                    trials: Vec::new(),
                    interaction_attempted: false,
                    monitoring_replayed: false,
                    check: gennie_ca2web::Check {
                        status: gennie_ca2web::CheckStatus::Match,
                        detail: "Coincide con la prueba".into(),
                    },
                }),
                ..generated()
            },
        )?;
        let run = lab.run(generated_id)?;
        assert!(run.plugin.is_some());
        let analysis = run.analysis.unwrap();
        assert_eq!(analysis.function.unwrap().output_fields, ["hora"]);
        assert_eq!(analysis.suggestions.len(), 2);
        assert_eq!(analysis.suggestions[0].title, "Disponibilidad");
        assert_eq!(run.check.unwrap().status, gennie_ca2web::CheckStatus::Match);
        let history = lab.history(task.id)?;
        assert_eq!(
            history[0].plugin.as_ref().map(|plugin| plugin.run_id),
            Some(generated_id)
        );
        assert_eq!(
            history[0].check.as_ref().unwrap().status,
            gennie_ca2web::CheckStatus::Match
        );
        assert!(history[1].plugin.is_none());
        assert_eq!(lab.plugins()?[0].run_id, generated_id);
        assert!(lab.artifact(generated_id)?.functions[0].verified);
        lab.edit_function(generated_id, "listar", "return {};", "return [];")?;
        assert_eq!(
            lab.run(generated_id)?.check.unwrap().status,
            gennie_ca2web::CheckStatus::NotRun
        );
        assert!(!lab.artifact(generated_id)?.functions[0].verified);
        Ok(())
    }

    #[test]
    fn history_groups_share_a_launch_without_merging_individual_runs() -> Result<()> {
        let lab = Lab::new(Database::memory()?)?;
        let task = lab.tasks()?.remove(0);
        let request = lab.prepare(task.id, task.revision)?;
        let group = lab.prepare_group(request.clone())?;
        let gennie = lab.record(
            group.clone(),
            Generation {
                method: Method::Gennie,
                ..generated()
            },
        )?;
        let single = lab.record(request, generated())?;
        let codex = lab.record(
            group,
            Generation {
                duration_ms: 640,
                outcome: Err("Cancelado".into()),
                ..generated()
            },
        )?;
        let history = lab.history_groups(task.id)?;
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].primary().id, gennie);
        assert!(history[0].contains(codex));
        assert!(!history[0].contains(single));
        assert!(!history[1].is_grouped());
        let result = lab.run_group(codex)?;
        let attempt = result.get(Method::Codex).unwrap().attempt.as_ref().unwrap();
        assert_eq!(attempt.duration_ms, 640);
        assert_eq!(attempt.failure.as_deref(), Some("Cancelado"));
        assert_eq!(
            result
                .get(Method::Gennie)
                .unwrap()
                .plugin
                .as_ref()
                .unwrap()
                .run_id,
            gennie
        );
        Ok(())
    }

    #[test]
    fn method_results_keep_independent_status_and_share_artifacts() -> Result<()> {
        let lab = Lab::new(Database::memory()?)?;
        let task = lab.tasks()?.remove(0);
        let codex = lab.record(lab.prepare(task.id, task.revision)?, generated())?;
        let gennie = lab.record(
            lab.prepare_repeat(codex)?,
            Generation {
                method: Method::Gennie,
                ..generated()
            },
        )?;
        let task = lab.tasks()?.remove(0);
        assert!(task.latest.is_some() && task.latest_gennie.is_some());
        let run = lab.run(gennie)?;
        assert_eq!(run.method, Method::Gennie);
        assert_eq!(run.repeated_from, Some(codex));
        assert_eq!(run.plugin.unwrap().method, Method::Gennie);
        assert_eq!(lab.plugins()?[0].method, Method::Gennie);
        assert_eq!(
            lab.artifact(gennie)?.functions[0].implementation.as_deref(),
            Some("return {};")
        );
        assert_eq!(lab.history(task.id)?[1].method, Method::Codex);
        Ok(())
    }

    #[test]
    fn revisions_and_removal_keep_the_plugin_and_original_prompt() -> Result<()> {
        let lab = Lab::new(Database::memory()?)?;
        assert_eq!(lab.tasks()?.len(), 6);
        let task = lab.tasks()?.remove(0);
        let original_id = lab.record(lab.prepare(task.id, task.revision)?, generated())?;
        let artifact = lab.artifact(original_id)?;
        assert_eq!(
            artifact.functions[0].implementation.as_deref(),
            Some("return {};")
        );
        assert_eq!(
            lab.run(original_id)?.full_prompt.as_deref(),
            Some("Instrucciones completas")
        );
        assert_eq!(lab.tasks()?[0].latest.as_ref().unwrap().duration_ms, 1200);
        lab.edit(
            task.id,
            task.revision,
            &task.title,
            "Prompt editado\nEn dos líneas",
        )?;
        assert!(lab.prepare(task.id, task.revision).is_err());
        let edited = lab.tasks()?.remove(0);
        assert_eq!(edited.revision, task.revision + 1);
        assert!(edited.latest.is_none());

        let repeated = lab.run(lab.record(lab.prepare_repeat(original_id)?, generated())?)?;
        assert_eq!(repeated.repeated_from, Some(original_id));
        assert_eq!(repeated.prompt, task.prompt);
        assert_eq!(repeated.revision, task.revision);
        assert!(lab.tasks()?[0].latest.is_none());

        lab.remove(task.id, edited.revision)?;
        assert_eq!(lab.tasks()?.len(), 5);
        assert_eq!(lab.plugins()?.len(), 2);
        assert_eq!(lab.history(task.id)?.len(), 2);
        Ok(())
    }

    #[test]
    fn failed_generation_has_history_without_a_plugin() -> Result<()> {
        let lab = Lab::new(Database::memory()?)?;
        let task = lab.tasks()?.remove(0);
        let request = lab.prepare(task.id, task.revision)?;
        let id = lab.record(
            request,
            Generation {
                outcome: Err("Cancelado".into()),
                ..generated()
            },
        )?;
        let run = lab.run(id)?;
        assert_eq!(run.attempt.unwrap().failure.as_deref(), Some("Cancelado"));
        assert!(run.plugin.is_none());
        assert!(lab.plugins()?.is_empty());
        assert!(lab.tasks()?[0].latest.as_ref().unwrap().failure.is_some());

        let mut incomplete: Value = serde_json::from_slice(&generated().outcome.unwrap())?;
        incomplete["functions"][0]
            .as_object_mut()
            .unwrap()
            .remove("source");
        let id = lab.record(
            lab.prepare(task.id, task.revision)?,
            Generation {
                outcome: Ok(serde_json::to_vec(&incomplete)?),
                ..generated()
            },
        )?;
        let run = lab.run(id)?;
        assert!(
            run.attempt
                .unwrap()
                .failure
                .unwrap()
                .contains("cada rutina")
        );
        assert!(run.plugin.is_none());
        assert!(lab.plugins()?.is_empty());
        Ok(())
    }

    #[test]
    fn recording_rolls_back_if_the_attempt_fails_to_save() -> Result<()> {
        let database = Database::memory()?;
        let lab = Lab::new(database.clone())?;
        database.with_connection(|connection| {
            connection.execute_batch(
                "CREATE TRIGGER fail_attempt BEFORE INSERT ON codex_attempts
                 BEGIN SELECT RAISE(ABORT, 'prueba'); END;",
            )?;
            Ok(())
        })?;
        let task = lab.tasks()?.remove(0);
        assert!(
            lab.record(lab.prepare(task.id, task.revision)?, generated())
                .is_err()
        );
        assert!(lab.history(task.id)?.is_empty());
        assert!(lab.plugins()?.is_empty());
        Ok(())
    }

    #[test]
    fn migration_recovers_the_previous_cli_prompt_and_keeps_the_module() -> Result<()> {
        let database = Database::memory()?;
        database.migrate("plugin_lab", &MIGRATIONS[..2])?;
        database.with_connection(|connection| {
            connection.execute_batch(
                "INSERT INTO runs (id, task_id, task_revision, title, prompt)
                 VALUES (1, 1, 1, 'Tarea anterior', 'Solicitud anterior');
                 INSERT INTO codex_attempts (run_id, model, duration_ms, name, description, source)
                 VALUES (1, 'modelo', 500, 'Plugin anterior', 'Descripción', 'print(42)');",
            )?;
            Ok(())
        })?;
        let lab = Lab::new(database)?;
        let prompt = lab.run(1)?.full_prompt.unwrap();
        assert!(prompt.starts_with("Genera un plugin para el banco"));
        assert!(prompt.ends_with("\n\nSolicitud:\nSolicitud anterior"));
        let artifact = lab.artifact(1)?;
        assert_eq!(artifact.source, "print(42)");
        assert!(artifact.functions.is_empty());
        Ok(())
    }

    #[test]
    fn migration_preserves_run_history_without_exposing_synthetic_results() -> Result<()> {
        let database = Database::memory()?;
        database.migrate("plugin_lab", &MIGRATIONS[..1])?;
        database.with_connection(|connection| {
            connection.execute_batch(
                "INSERT INTO runs (id, task_id, task_revision, title, prompt)
                 VALUES (1, 1, 1, 'Prueba anterior', 'Prompt anterior');
                 INSERT INTO plugins (run_id, method, creator, model, score, duration_ms)
                 VALUES (1, 'codex', 'Simulador local', 'codex-simulado', 7, 737);",
            )?;
            Ok(())
        })?;
        let lab = Lab::new(database)?;
        assert_eq!(lab.history(1)?.len(), 1);
        assert!(lab.tasks()?[0].latest.is_none());
        assert!(lab.run(1)?.attempt.is_none());
        assert!(lab.plugins()?.is_empty());
        assert_eq!(lab.prepare_repeat(1)?.prompt, "Prompt anterior");
        Ok(())
    }
}
