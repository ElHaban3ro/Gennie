use super::{RunOrigin, Screen, Worker, recipe_fields, recipe_response, scroll_prompt};
use crossterm::event::KeyCode;
use gennie_plugin_lab::{
    ActivityEntry, ActivityLog, ArtifactFormat, Codex, ComparisonResult, GeneratedFunction, Lab,
    Method, QualityTag, Result, RunGroup, TestOutcome,
};
use serde_json::Value;
use std::time::Instant;

pub struct Comparison {
    run_id: i64,
    origin: RunOrigin,
    return_method: Option<usize>,
    pub title: String,
    pub columns: [Column; Method::ALL.len()],
    pub active: usize,
    batch_id: Option<i64>,
    pub tag_cursor: Option<usize>,
}

pub struct Column {
    pub method: Method,
    run_id: Option<i64>,
    functions: Vec<GeneratedFunction>,
    selected: usize,
    state: ColumnState,
    pub scroll: u16,
}

enum ColumnState {
    Ready,
    Running(Worker<TestRun>),
    Finished(Finished),
}

struct TestRun {
    response: Result<Value>,
    duration_ms: i64,
    arguments: Value,
    activity: Vec<ActivityEntry>,
}

struct Finished {
    text: String,
    outcome: TestOutcome,
    duration_ms: Option<i64>,
    tags: Vec<QualityTag>,
    error: Option<String>,
    arguments: Option<Value>,
    activity: Vec<ActivityEntry>,
    save_error: Option<String>,
}

impl Finished {
    fn new(text: String, outcome: TestOutcome, duration_ms: Option<i64>) -> Self {
        Self {
            text,
            outcome,
            duration_ms,
            tags: Vec::new(),
            error: None,
            arguments: None,
            activity: Vec::new(),
            save_error: None,
        }
    }

    fn failed(label: &str, error: String, outcome: TestOutcome, duration_ms: Option<i64>) -> Self {
        let mut result = Self::new(format!("{label}\n\n{error}"), outcome, duration_ms);
        result.error = Some(error);
        result
    }
}

impl Comparison {
    pub(super) fn new(
        lab: &Lab,
        codex: &Codex,
        run_id: i64,
        origin: RunOrigin,
        return_method: Option<usize>,
    ) -> Result<Self> {
        let mut comparison = Self::load(lab, run_id, origin, return_method)?;
        if let Some(index) = comparison
            .columns
            .iter()
            .position(|column| column.functions.len() > 1)
        {
            comparison.active = index;
        } else {
            comparison.start(lab, codex)?;
        }
        Ok(comparison)
    }

    pub(super) fn automatic(
        lab: &Lab,
        codex: &Codex,
        run_id: i64,
        origin: RunOrigin,
    ) -> Result<Self> {
        let mut comparison = Self::load(lab, run_id, origin, None)?;
        comparison.start(lab, codex)?;
        Ok(comparison)
    }

    fn load(
        lab: &Lab,
        run_id: i64,
        origin: RunOrigin,
        return_method: Option<usize>,
    ) -> Result<Self> {
        let group = lab.run_group(run_id)?;
        Ok(Self {
            run_id: group.primary().id,
            origin,
            return_method,
            title: group.primary().title.clone(),
            columns: Method::ALL.map(|method| Column::new(lab, &group, method)),
            active: 0,
            batch_id: None,
            tag_cursor: None,
        })
    }

    fn start(&mut self, lab: &Lab, codex: &Codex) -> Result<()> {
        let batch_id = lab.begin_comparison(self.run_id)?;
        self.batch_id = Some(batch_id);
        for column in &mut self.columns {
            if matches!(column.state, ColumnState::Ready) {
                column.state = match column.start(lab, codex, batch_id) {
                    Ok(worker) => ColumnState::Running(worker),
                    Err(error) => ColumnState::Finished(Finished::failed(
                        "No se pudo probar",
                        error.to_string(),
                        TestOutcome::NotRun,
                        None,
                    )),
                };
            }
            column.save(lab, batch_id);
        }
        Ok(())
    }

    pub(super) fn poll(&mut self, lab: &Lab) {
        let Some(batch_id) = self.batch_id else {
            return;
        };
        for column in &mut self.columns {
            if let ColumnState::Running(worker) = &mut column.state
                && let Some(result) = worker.finish()
            {
                let cancelled = worker.is_cancelled();
                let finished = match result {
                    Ok(test) => {
                        let mut finished = match test.response.and_then(recipe_response) {
                            Ok(text) => {
                                Finished::new(text, TestOutcome::Ok, Some(test.duration_ms))
                            }
                            Err(error) => Finished::failed(
                                "No se pudo probar",
                                error.to_string(),
                                if cancelled {
                                    TestOutcome::Cancelled
                                } else {
                                    TestOutcome::Failed
                                },
                                Some(test.duration_ms),
                            ),
                        };
                        finished.arguments = Some(test.arguments);
                        finished.activity = test.activity;
                        finished
                    }
                    Err(error) => Finished::failed(
                        "No se pudo probar",
                        error.to_string(),
                        TestOutcome::Failed,
                        None,
                    ),
                };
                column.state = ColumnState::Finished(finished);
                column.save(lab, batch_id);
            }
        }
    }

    pub fn started(&self) -> bool {
        self.batch_id.is_some()
    }

    pub fn can_tag(&self) -> bool {
        self.started() && matches!(self.columns[self.active].state, ColumnState::Finished(_))
    }

    pub fn running(&self) -> bool {
        self.columns
            .iter()
            .any(|column| matches!(column.state, ColumnState::Running(_)))
    }

    pub(super) fn cancel(&self) {
        for column in &self.columns {
            if let ColumnState::Running(worker) = &column.state {
                worker.cancel();
            }
        }
    }

    pub(super) fn input(
        &mut self,
        lab: &Lab,
        codex: &Codex,
        key: KeyCode,
    ) -> Result<Option<Screen>> {
        if let Some(cursor) = self.tag_cursor {
            let last = QualityTag::ALL.len() - 1;
            match key {
                KeyCode::Esc => self.tag_cursor = None,
                KeyCode::Up | KeyCode::Left => self.tag_cursor = Some(cursor.saturating_sub(1)),
                KeyCode::Down | KeyCode::Right => self.tag_cursor = Some((cursor + 1).min(last)),
                KeyCode::Enter => {
                    if let Some(batch_id) = self.batch_id {
                        self.columns[self.active].toggle_tag(
                            lab,
                            batch_id,
                            QualityTag::ALL[cursor],
                        )?;
                    }
                    self.tag_cursor = None;
                }
                _ => {}
            }
            return Ok(None);
        }
        match key {
            KeyCode::Esc if self.running() => self.cancel(),
            KeyCode::Esc => {
                return Ok(Some(match (self.origin, self.return_method) {
                    (RunOrigin::Task(task_id), None) => {
                        Screen::task(lab, task_id, Some(self.run_id))?
                    }
                    (origin, index) => Screen::run(lab, self.run_id, origin, index.unwrap_or(0))?,
                }));
            }
            KeyCode::Left | KeyCode::BackTab => {
                self.active = (self.active + self.columns.len() - 1) % self.columns.len();
            }
            KeyCode::Right | KeyCode::Tab => {
                self.active = (self.active + 1) % self.columns.len();
            }
            KeyCode::Enter if self.can_tag() => self.tag_cursor = Some(0),
            KeyCode::Char('t') | KeyCode::Enter if !self.started() => self.start(lab, codex)?,
            _ => {
                let started = self.started();
                let column = &mut self.columns[self.active];
                if started {
                    scroll_prompt(&mut column.scroll, key);
                } else if !column.functions.is_empty() {
                    column.selected = match key {
                        KeyCode::Up => column.selected.saturating_sub(1),
                        KeyCode::Down => (column.selected + 1).min(column.functions.len() - 1),
                        _ => column.selected,
                    };
                    column.scroll = 0;
                }
            }
        }
        Ok(None)
    }
}

impl Column {
    pub fn test_status(&self) -> &'static str {
        match &self.state {
            ColumnState::Ready => "Pendiente",
            ColumnState::Running(_) => "Probando…",
            ColumnState::Finished(result) => match result.outcome {
                TestOutcome::Ok => "Correcto",
                TestOutcome::Failed => "Falló",
                TestOutcome::Cancelled => "Cancelado",
                TestOutcome::NotRun => "Sin prueba",
            },
        }
    }

    fn new(lab: &Lab, group: &RunGroup, method: Method) -> Self {
        let run = group.get(method);
        let functions = (|| -> Result<Vec<GeneratedFunction>> {
            let run = run.ok_or("Este método no se ejecutó.")?;
            if let Some(failure) = run
                .attempt
                .as_ref()
                .and_then(|attempt| attempt.failure.as_deref())
            {
                return Err(failure.into());
            }
            if run.plugin.is_none() {
                return Err("Este método no generó una función.".into());
            }
            let artifact = lab.artifact(run.id)?;
            if artifact.format != ArtifactFormat::LabJavascript {
                return Err(
                    "El plugin guardado no contiene una rutina JavaScript del banco.".into(),
                );
            }
            let functions: Vec<_> = artifact
                .functions
                .into_iter()
                .filter(|function| function.implementation.is_some())
                .collect();
            if functions.is_empty() {
                return Err("Este método no generó una función.".into());
            }
            Ok(functions)
        })();
        let (functions, state) = match functions {
            Ok(functions) => (functions, ColumnState::Ready),
            Err(error) => (
                Vec::new(),
                ColumnState::Finished(Finished::failed(
                    "Sin prueba",
                    error.to_string(),
                    TestOutcome::NotRun,
                    None,
                )),
            ),
        };
        Self {
            method,
            run_id: run.map(|run| run.id),
            functions,
            selected: 0,
            state,
            scroll: 0,
        }
    }

    fn start(&self, lab: &Lab, codex: &Codex, batch_id: i64) -> Result<Worker<TestRun>> {
        let run_id = self.run_id.ok_or("Falta el intento de este método")?;
        let function = self
            .functions
            .get(self.selected)
            .ok_or("Falta la función seleccionada")?;
        let recipe = serde_json::from_str(&function.source)?;
        let (arguments, _) = recipe_fields(&recipe);
        let name = function.name.clone();
        let browser = codex.browser().clone();
        let lab = lab.clone();
        Worker::start("plugin-lab-recipe", move |cancelled| {
            let start = Instant::now();
            let arguments = Value::Object(arguments);
            let activity = ActivityLog::default();
            let response = lab.test_comparison_function(
                &browser,
                (batch_id, run_id),
                &name,
                arguments.clone(),
                cancelled,
                &activity,
            );
            Ok(TestRun {
                response,
                duration_ms: i64::try_from(start.elapsed().as_millis()).unwrap_or(i64::MAX),
                arguments,
                activity: activity.snapshot(),
            })
        })
    }

    fn save(&mut self, lab: &Lab, batch_id: i64) {
        let name = self
            .functions
            .get(self.selected)
            .map(|function| function.name.as_str());
        if let ColumnState::Finished(result) = &mut self.state {
            result.save_error = lab
                .save_comparison_result(
                    batch_id,
                    ComparisonResult {
                        method: self.method,
                        run_id: self.run_id,
                        function_name: name,
                        outcome: result.outcome,
                        duration_ms: result.duration_ms,
                        tags: &result.tags,
                        error: result.error.as_deref(),
                        arguments: result.arguments.as_ref(),
                        activity: &result.activity,
                    },
                )
                .err()
                .map(|error| error.to_string());
        }
    }

    fn toggle_tag(&mut self, lab: &Lab, batch_id: i64, tag: QualityTag) -> Result<()> {
        let name = self
            .functions
            .get(self.selected)
            .map(|function| function.name.as_str());
        if let ColumnState::Finished(result) = &mut self.state {
            let tags: Vec<_> = QualityTag::ALL
                .into_iter()
                .filter(|candidate| result.tags.contains(candidate) ^ (*candidate == tag))
                .collect();
            lab.save_comparison_result(
                batch_id,
                ComparisonResult {
                    method: self.method,
                    run_id: self.run_id,
                    function_name: name,
                    outcome: result.outcome,
                    duration_ms: result.duration_ms,
                    tags: &tags,
                    error: result.error.as_deref(),
                    arguments: result.arguments.as_ref(),
                    activity: &result.activity,
                },
            )?;
            result.tags = tags;
            result.save_error = None;
        }
        Ok(())
    }

    pub fn tags(&self) -> &[QualityTag] {
        match &self.state {
            ColumnState::Finished(result) => &result.tags,
            _ => &[],
        }
    }

    pub fn function_name(&self) -> &str {
        self.functions
            .get(self.selected)
            .map_or("", |function| &function.name)
    }

    pub fn text(&self) -> String {
        match &self.state {
            ColumnState::Ready => {
                format!("Función {} de {}", self.selected + 1, self.functions.len())
            }
            ColumnState::Running(worker) if worker.is_cancelled() => "Cancelando…".into(),
            ColumnState::Running(_) => "Probando…".into(),
            ColumnState::Finished(result) => {
                let labels = result
                    .tags
                    .iter()
                    .map(|tag| tag.label())
                    .collect::<Vec<_>>()
                    .join(", ");
                let mut text = if labels.is_empty() {
                    String::new()
                } else {
                    format!("Etiquetas · {labels}\n\n")
                };
                if let Some(duration_ms) = result.duration_ms {
                    text.push_str(&format!(
                        "Tiempo · {:.1} s\n\n",
                        duration_ms as f64 / 1000.0
                    ));
                }
                text.push_str(&result.text);
                if let Some(error) = &result.save_error {
                    text.push_str(&format!("\n\nNo se guardó el registro · {error}"));
                }
                text
            }
        }
    }
}
