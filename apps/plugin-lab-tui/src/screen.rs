use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use gennie_plugin_lab::{
    ActivityEntry, ActivityLog, Artifact, ArtifactFormat, Ca2WebAnalysis, Ca2WebStatus, Codex, Lab,
    Method, Plugin, Result, Run, RunGroup, RunRequest, Task,
};
use ratatui::widgets::TableState;
use serde_json::{Map, Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

mod batch_results;
mod batch_schedule;
mod comparison;
pub use batch_results::{BatchResults, BatchTest};
pub use batch_schedule::BatchSchedule;
pub use comparison::Comparison;

pub enum Screen {
    Tasks(Vec<Task>, TableState),
    BatchForm(Vec<Task>, TableState, BatchForm),
    BatchResults(BatchResults),
    Task(Task, Vec<RunGroup>, TableState, u16),
    Plugins(Vec<Plugin>, TableState),
    Run(RunGroup, RunOrigin, TableState),
    Working(String, RunOrigin, Jobs),
    BatchWorking(BatchSchedule),
    MethodResult(MethodResult),
    RecipeForm(RecipeTest),
    RoutineEdit(RoutineEdit),
    ConstructionPrompt(ConstructionPrompt),
    Testing(RecipeTest, Worker<Value>),
    Comparing(Box<Comparison>),
    CodexInfo(CodexInfo),
    Document {
        label: &'static str,
        title: String,
        text: String,
        back: Option<Box<Screen>>,
        scroll: u16,
    },
    Edit(Draft),
    Remove(Task),
}

pub const RECIPE_LABEL: &str = " Receta de la función · JSON ";

pub struct BatchForm {
    pub task: Task,
    pub total: BatchNumber,
    pub simultaneous: BatchNumber,
    pub simultaneous_focused: bool,
}

pub struct BatchNumber {
    pub field: Field,
    replace_default: bool,
}

impl BatchForm {
    fn new(task: Task) -> Self {
        Self {
            task,
            total: BatchNumber::new(),
            simultaneous: BatchNumber::new(),
            simultaneous_focused: false,
        }
    }

    fn edit(&mut self, input: Event) {
        if matches!(&input, Event::Key(key) if matches!(key.code, KeyCode::Tab | KeyCode::BackTab | KeyCode::Up | KeyCode::Down))
        {
            self.simultaneous_focused = !self.simultaneous_focused;
            return;
        }
        let focused = if self.simultaneous_focused {
            &mut self.simultaneous
        } else {
            &mut self.total
        };
        focused.edit(input);
    }
}

impl BatchNumber {
    fn new() -> Self {
        Self {
            field: Field::new("1"),
            replace_default: true,
        }
    }

    fn value(&self) -> Option<usize> {
        self.field
            .text
            .parse::<std::num::NonZeroUsize>()
            .ok()
            .map(std::num::NonZeroUsize::get)
    }

    fn edit(&mut self, input: Event) {
        const LIMIT: usize = 32;
        match input {
            Event::Key(key)
                if key.code == KeyCode::Char('a')
                    && key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                self.replace_default = true;
            }
            Event::Key(key)
                if matches!(key.code, KeyCode::Char(c) if c.is_ascii_digit())
                    && !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                if self.replace_default {
                    self.field = Field::new("");
                }
                self.replace_default = false;
                self.field.key(key, false, LIMIT);
            }
            Event::Paste(text)
                if !text.trim().is_empty()
                    && text.trim().bytes().all(|byte| byte.is_ascii_digit()) =>
            {
                if self.replace_default {
                    self.field = Field::new("");
                }
                self.replace_default = false;
                self.field.insert(text.trim(), false, LIMIT);
            }
            Event::Key(key)
                if matches!(
                    key.code,
                    KeyCode::Backspace
                        | KeyCode::Delete
                        | KeyCode::Left
                        | KeyCode::Right
                        | KeyCode::Home
                        | KeyCode::End
                ) =>
            {
                self.replace_default = false;
                self.field.key(key, false, LIMIT);
            }
            _ => {}
        }
    }
}

pub struct ConstructionPrompt {
    original: String,
    pub field: Field,
    back: Option<Box<Screen>>,
}

impl ConstructionPrompt {
    fn screen(lab: &Lab, back: Screen) -> Result<Screen> {
        let original = lab.construction_prompt()?;
        let mut field = Field::new(&original);
        field.cursor = 0;
        Ok(Screen::ConstructionPrompt(Self {
            original,
            field,
            back: Some(Box::new(back)),
        }))
    }
}

pub struct RoutineEdit {
    run_id: i64,
    method: Method,
    origin: RunOrigin,
    selected: usize,
    pub name: String,
    original: String,
    pub field: Field,
}

impl RoutineEdit {
    fn for_selection(result: &MethodResult) -> Option<Self> {
        let selected = result.selection.selected()?;
        let function = result.artifact.as_ref()?.functions.get(selected)?;
        let original = function.implementation.clone()?;
        Some(Self {
            run_id: result.run_id,
            method: result.method,
            origin: result.origin,
            selected,
            name: function.name.clone(),
            field: Field::new(&original),
            original,
        })
    }
}

#[derive(Clone)]
pub struct RecipeTest {
    run_id: i64,
    method: Method,
    origin: RunOrigin,
    selected: usize,
    pub name: String,
    pub hints: Vec<String>,
    pub args: Field,
    pub editing: bool,
}

impl RecipeTest {
    fn for_selection(result: &MethodResult) -> Result<Option<Self>> {
        let Some(artifact) = &result.artifact else {
            return Ok(None);
        };
        if artifact.format != ArtifactFormat::LabJavascript {
            return Ok(None);
        }
        let Some((selected, function)) = result.selection.selected().and_then(|index| {
            artifact
                .functions
                .get(index)
                .map(|function| (index, function))
        }) else {
            return Ok(None);
        };
        let recipe: Value = serde_json::from_str(&function.source)?;
        let (arguments, hints) = recipe_fields(&recipe);
        Ok(Some(Self {
            run_id: result.run_id,
            method: result.method,
            origin: result.origin,
            selected,
            name: function.name.clone(),
            hints,
            args: Field::new(&serde_json::to_string_pretty(&arguments)?),
            editing: false,
        }))
    }
}

fn recipe_fields(recipe: &Value) -> (Map<String, Value>, Vec<String>) {
    let mut arguments = Map::new();
    let mut hints = Vec::new();
    if let Some(parameters) = recipe["parameters"].as_object() {
        for (name, spec) in parameters {
            let kind = spec
                .as_str()
                .or_else(|| spec["type"].as_str())
                .unwrap_or("string");
            let required = spec["required"] != false;
            let label = match kind {
                "integer" => "entero",
                "number" => "número",
                "boolean" => "booleano",
                _ => "texto",
            };
            let mut hint = format!(
                "{name} · {label} · {}",
                if required { "obligatorio" } else { "opcional" }
            );
            if let Some(min) = spec["minimum"].as_f64() {
                hint.push_str(&format!(" · mín. {min}"));
            }
            if let Some(max) = spec["maximum"].as_f64() {
                hint.push_str(&format!(" · máx. {max}"));
            }
            hints.push(hint);
            if required {
                let sample = spec["enum"]
                    .as_array()
                    .and_then(|values| values.first())
                    .cloned()
                    .unwrap_or_else(|| match kind {
                        "integer" | "number" => spec
                            .get("minimum")
                            .or_else(|| spec.get("maximum"))
                            .cloned()
                            .unwrap_or(json!(0)),
                        "boolean" => json!(false),
                        _ => json!(""),
                    });
                arguments.insert(name.clone(), sample);
            }
        }
    }
    if recipe["transport"] == "gmail_inbox" {
        hints.push("pagina 1 abre el primer bloque de resultados.".into());
    }
    (arguments, hints)
}

#[derive(Clone, Copy)]
pub enum RunOrigin {
    Task(i64),
    Plugins(usize),
}

pub struct MethodResult {
    pub method: Method,
    pub group_run_id: i64,
    pub run_id: i64,
    origin: RunOrigin,
    pub artifact: Option<Artifact>,
    pub model: Option<String>,
    pub error: Option<String>,
    pub has_analysis: bool,
    pub selection: TableState,
    pub preview: Option<RoutinePreview>,
}

#[derive(Default)]
pub struct RoutinePreview {
    pub manifest_focused: bool,
    pub manifest_scroll: u16,
    pub routine_scroll: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InfoTab {
    Tools,
    Prompt,
}

pub struct CodexInfo {
    pub method: Method,
    pub title: String,
    pub model: Option<String>,
    pub prompt: String,
    pub tab: InfoTab,
    pub scroll: u16,
    back: Option<Box<Screen>>,
}

impl CodexInfo {
    fn screen(
        method: Method,
        title: String,
        model: Option<String>,
        prompt: String,
        tab: InfoTab,
        back: Screen,
    ) -> Screen {
        Screen::CodexInfo(Self {
            method,
            title,
            model,
            prompt,
            tab,
            scroll: 0,
            back: Some(Box::new(back)),
        })
    }
}

fn info_tab(key: KeyCode) -> InfoTab {
    if key == KeyCode::Char('h') {
        InfoTab::Tools
    } else {
        InfoTab::Prompt
    }
}

impl Screen {
    pub fn tasks(lab: &Lab, selected: Option<i64>) -> Result<Self> {
        let tasks = lab.tasks()?;
        let index = tasks.iter().position(|task| Some(task.id) == selected);
        let state = selection(tasks.len(), index.unwrap_or(0));
        Ok(Self::Tasks(tasks, state))
    }

    fn task(lab: &Lab, id: i64, selected: Option<i64>) -> Result<Self> {
        let tasks = lab.tasks()?;
        let Some(task) = tasks.into_iter().find(|task| task.id == id) else {
            return Self::tasks(lab, None);
        };
        let history = lab.history_groups(id)?;
        let index = history
            .iter()
            .position(|group| selected.is_some_and(|id| group.contains(id)))
            .unwrap_or(0);
        let state = selection(history.len(), index);
        Ok(Self::Task(task, history, state, 0))
    }

    fn plugins(lab: &Lab, index: usize) -> Result<Self> {
        let plugins = lab.plugins()?;
        let state = selection(plugins.len(), index);
        Ok(Self::Plugins(plugins, state))
    }

    fn run(lab: &Lab, id: i64, origin: RunOrigin, index: usize) -> Result<Self> {
        Ok(Self::Run(
            lab.run_group(id)?,
            origin,
            selection(Method::ALL.len(), index),
        ))
    }

    fn artifact_result(
        lab: &Lab,
        id: i64,
        origin: RunOrigin,
        method: Method,
        selected: usize,
    ) -> Result<Self> {
        let group = lab.run_group(id)?;
        let group_run_id = group.primary().id;
        let run = group.get(method);
        let run_id = run.map_or(group_run_id, |run| run.id);
        let artifact = run
            .filter(|run| run.plugin.is_some())
            .map(|run| lab.artifact(run.id))
            .transpose()?;
        let attempt = run.and_then(|run| run.attempt.as_ref());
        let model = attempt.map(|attempt| attempt.model.clone());
        let error = attempt.and_then(|attempt| attempt.failure.clone());
        let state = selection(
            artifact
                .as_ref()
                .map_or(0, |artifact| artifact.functions.len()),
            selected,
        );
        Ok(Self::MethodResult(MethodResult {
            method,
            group_run_id,
            run_id,
            origin,
            artifact,
            model,
            error,
            has_analysis: run.is_some_and(|run| run.analysis.is_some()),
            selection: state,
            preview: None,
        }))
    }

    fn document(label: &'static str, title: String, text: String, back: Screen) -> Self {
        Self::Document {
            label,
            title,
            text,
            back: Some(Box::new(back)),
            scroll: 0,
        }
    }

    pub fn can_open_browser(&self) -> bool {
        matches!(
            self,
            Self::Tasks(..)
                | Self::Task(..)
                | Self::Run(..)
                | Self::CodexInfo(..)
                | Self::RecipeForm(RecipeTest { editing: false, .. })
        )
    }

    pub fn is_home(&self) -> bool {
        matches!(self, Self::Tasks(..) | Self::Plugins(..))
    }

    pub fn can_run_all(&self) -> bool {
        matches!(self, Self::Tasks(tasks, cursor) if cursor.selected().is_some_and(|index| index < tasks.len()))
    }

    pub fn can_test_all(&self) -> bool {
        match self {
            Self::Task(_, history, cursor, _) => cursor
                .selected()
                .and_then(|index| history.get(index))
                .is_some_and(RunGroup::is_grouped),
            Self::Run(group, _, _) => group.is_grouped(),
            Self::BatchResults(results) => results.can_start(),
            _ => false,
        }
    }

    pub fn input(&mut self, lab: &Lab, codex: &Codex, input: Event) -> Result<Option<Self>> {
        if let Self::BatchForm(_, _, form) = self {
            return match input {
                Event::Key(key) if key.code == KeyCode::Esc => {
                    Ok(Some(Self::tasks(lab, Some(form.task.id))?))
                }
                Event::Key(key) if key.code == KeyCode::Enter => {
                    let total = form
                        .total
                        .value()
                        .ok_or("Escribe un número entero de lotes mayor que cero")?;
                    let simultaneous = form
                        .simultaneous
                        .value()
                        .filter(|value| *value <= total)
                        .ok_or("Los lotes simultáneos deben estar entre 1 y el total")?;
                    Ok(Some(Self::BatchWorking(BatchSchedule::new(
                        lab,
                        codex,
                        &form.task,
                        total,
                        simultaneous,
                    )?)))
                }
                input => {
                    form.edit(input);
                    Ok(None)
                }
            };
        }
        if let Self::ConstructionPrompt(draft) = self {
            match input {
                Event::Key(key) if key.code == KeyCode::Esc => {
                    return Ok(draft.back.take().map(|screen| *screen));
                }
                Event::Key(key)
                    if key.code == KeyCode::Char('s')
                        && key.modifiers.contains(KeyModifiers::CONTROL) =>
                {
                    lab.save_construction_prompt(&draft.original, &draft.field.text)?;
                    return Ok(draft.back.take().map(|screen| *screen));
                }
                Event::Key(key) => draft.field.key(key, true, 16_000),
                Event::Paste(text) => draft
                    .field
                    .insert(&text.replace("\r\n", "\n"), true, 16_000),
                _ => {}
            }
            return Ok(None);
        }
        if let Self::RoutineEdit(draft) = self {
            let leave = match input {
                Event::Key(key) if key.code == KeyCode::Esc => true,
                Event::Key(key)
                    if key.code == KeyCode::Char('s')
                        && key.modifiers.contains(KeyModifiers::CONTROL) =>
                {
                    lab.edit_function(
                        draft.run_id,
                        &draft.name,
                        &draft.original,
                        &draft.field.text,
                    )?;
                    true
                }
                Event::Key(key) => {
                    draft.field.key(key, true, 96 * 1024);
                    false
                }
                Event::Paste(text) => {
                    draft
                        .field
                        .insert(&text.replace("\r\n", "\n"), true, 96 * 1024);
                    false
                }
                _ => false,
            };
            return if leave {
                Ok(Some(Self::artifact_result(
                    lab,
                    draft.run_id,
                    draft.origin,
                    draft.method,
                    draft.selected,
                )?))
            } else {
                Ok(None)
            };
        }
        if let Self::RecipeForm(draft) = self {
            if draft.editing {
                match input {
                    Event::Key(key) if matches!(key.code, KeyCode::Esc | KeyCode::Tab) => {
                        draft.editing = false;
                    }
                    Event::Key(key) => draft.args.key(key, true, 8_000),
                    Event::Paste(text) => {
                        draft.args.insert(&text.replace("\r\n", "\n"), true, 8_000)
                    }
                    _ => {}
                }
                return Ok(None);
            }
            return match input {
                Event::Key(key) if key.code == KeyCode::Esc => Ok(Some(Self::artifact_result(
                    lab,
                    draft.run_id,
                    draft.origin,
                    draft.method,
                    draft.selected,
                )?)),
                Event::Key(key) if matches!(key.code, KeyCode::Char('e' | 'E') | KeyCode::Tab) => {
                    draft.editing = true;
                    Ok(None)
                }
                Event::Key(key)
                    if matches!(key.code, KeyCode::Char('r' | 'R'))
                        && !key
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    let arguments: Value = serde_json::from_str(&draft.args.text)
                        .map_err(|error| format!("Argumentos JSON inválidos: {error}"))?;
                    if !arguments.is_object() {
                        return Err(
                            "Escribe los argumentos como un objeto JSON, por ejemplo {}.".into(),
                        );
                    }
                    let (run_id, name, browser, lab) = (
                        draft.run_id,
                        draft.name.clone(),
                        codex.browser().clone(),
                        lab.clone(),
                    );
                    let worker = Worker::start("plugin-lab-recipe", move |cancelled| {
                        lab.test_function(&browser, run_id, &name, arguments, cancelled)
                    })?;
                    Ok(Some(Self::Testing(draft.clone(), worker)))
                }
                _ => Ok(None),
            };
        }
        if let Self::Edit(draft) = self {
            return draft.input(lab, input);
        }
        let Event::Key(key) = input else {
            return Ok(None);
        };
        let next = match self {
            Self::Tasks(tasks, cursor) => {
                let selected = cursor.selected().and_then(|index| tasks.get(index));
                match (key.code, selected) {
                    (KeyCode::Tab, _) => Self::plugins(lab, 0)?,
                    (KeyCode::Char('h' | 'p'), Some(task)) => CodexInfo::screen(
                        Method::Codex,
                        task.title.clone(),
                        Some(codex.model().into()),
                        lab.codex_prompt(&task.prompt)?,
                        info_tab(key.code),
                        Self::tasks(lab, Some(task.id))?,
                    ),
                    (KeyCode::Char('a'), _) => Self::Edit(Draft::new(None)),
                    (KeyCode::Char('g'), _) => ConstructionPrompt::screen(
                        lab,
                        Self::tasks(lab, selected.map(|task| task.id))?,
                    )?,
                    (KeyCode::Enter, Some(task)) => Self::task(lab, task.id, None)?,
                    (KeyCode::Char('e'), Some(task)) => Self::Edit(Draft::new(Some(task))),
                    (KeyCode::Char('x'), Some(task)) => Self::Remove(task.clone()),
                    (KeyCode::Char('r'), Some(task)) => {
                        open_execution(lab, codex, task, Method::Codex)?
                    }
                    (KeyCode::Char('j'), Some(task)) => {
                        open_execution(lab, codex, task, Method::Gennie)?
                    }
                    (KeyCode::Char('c'), Some(task)) => {
                        open_execution(lab, codex, task, Method::Ca2Web)?
                    }
                    (KeyCode::Char('s'), Some(task)) => {
                        let form = BatchForm::new(task.clone());
                        Self::BatchForm(std::mem::take(tasks), std::mem::take(cursor), form)
                    }
                    (KeyCode::F(5), _) => Self::tasks(lab, selected.map(|task| task.id))?,
                    _ => {
                        move_selection(cursor, key.code, tasks.len());
                        return Ok(None);
                    }
                }
            }
            Self::Task(task, history, cursor, scroll) => {
                let selected = cursor.selected().and_then(|index| history.get(index));
                match (key.code, selected) {
                    (KeyCode::Esc, _) => Self::tasks(lab, Some(task.id))?,
                    (KeyCode::Char('e'), _) => Self::Edit(Draft::new(Some(task))),
                    (KeyCode::Char('n'), _) | (KeyCode::Char('r'), None) => {
                        open_execution(lab, codex, task, Method::Codex)?
                    }
                    (KeyCode::Char('j'), _) => open_execution(lab, codex, task, Method::Gennie)?,
                    (KeyCode::Char('c'), _) => open_execution(lab, codex, task, Method::Ca2Web)?,
                    (KeyCode::Char('r'), Some(group)) => {
                        let run = group.primary();
                        let method = (!group.is_grouped()).then_some(run.method);
                        repeat(lab, codex, run, RunOrigin::Task(task.id), method)?
                    }
                    (KeyCode::Enter, Some(group)) => {
                        let run = group.primary();
                        Self::run(lab, run.id, RunOrigin::Task(task.id), run.method.index())?
                    }
                    (KeyCode::Char('t'), Some(group)) if group.is_grouped() => {
                        Self::Comparing(Box::new(Comparison::new(
                            lab,
                            codex,
                            group.primary().id,
                            RunOrigin::Task(task.id),
                            None,
                        )?))
                    }
                    (KeyCode::Char('h' | 'p'), _) => CodexInfo::screen(
                        Method::Codex,
                        task.title.clone(),
                        Some(codex.model().into()),
                        lab.codex_prompt(&task.prompt)?,
                        info_tab(key.code),
                        Self::task(lab, task.id, selected.map(|group| group.primary().id))?,
                    ),
                    (KeyCode::Char('g'), _) => ConstructionPrompt::screen(
                        lab,
                        Self::task(lab, task.id, selected.map(|group| group.primary().id))?,
                    )?,
                    (KeyCode::PageUp | KeyCode::PageDown, _) => {
                        scroll_prompt(scroll, key.code);
                        return Ok(None);
                    }
                    _ => {
                        move_selection(cursor, key.code, history.len());
                        return Ok(None);
                    }
                }
            }
            Self::Plugins(plugins, cursor) => match key.code {
                KeyCode::Esc | KeyCode::Tab | KeyCode::Char('t') => Self::tasks(lab, None)?,
                KeyCode::F(5) => Self::plugins(lab, cursor.selected().unwrap_or(0))?,
                KeyCode::Enter if cursor.selected().is_some() => {
                    let index = cursor.selected().unwrap();
                    let plugin = &plugins[index];
                    Self::run(
                        lab,
                        plugin.run_id,
                        RunOrigin::Plugins(index),
                        plugin.method.index(),
                    )?
                }
                _ => {
                    move_selection(cursor, key.code, plugins.len());
                    return Ok(None);
                }
            },
            Self::Run(group, origin, cursor) => {
                let run = group.primary();
                let index = cursor.selected().unwrap_or(0);
                let method = Method::ALL[index];
                let selected = group.get(method);
                match key.code {
                    KeyCode::Esc => match *origin {
                        RunOrigin::Task(id) => Self::task(lab, id, Some(run.id))?,
                        RunOrigin::Plugins(index) => Self::plugins(lab, index)?,
                    },
                    KeyCode::Char('r') => repeat(lab, codex, run, *origin, Some(method))?,
                    KeyCode::Char('t') if group.is_grouped() => Self::Comparing(Box::new(
                        Comparison::new(lab, codex, run.id, *origin, Some(index))?,
                    )),
                    KeyCode::Char('l') => Self::document(
                        " Actividad del intento ",
                        format!("{} · intento #{}", run.title, run.id),
                        attempt_details(selected),
                        Self::run(lab, run.id, *origin, index)?,
                    ),
                    KeyCode::Char('h' | 'p') => CodexInfo::screen(
                        method,
                        format!("{} · intento #{}", run.title, run.id),
                        selected
                            .and_then(|run| run.attempt.as_ref())
                            .map(|attempt| attempt.model.clone()),
                        selected
                            .and_then(|run| run.full_prompt.clone())
                            .unwrap_or_else(|| "Este método no tiene un prompt registrado.".into()),
                        info_tab(key.code),
                        Self::run(lab, run.id, *origin, index)?,
                    ),
                    KeyCode::Enter | KeyCode::Char('v') => {
                        Self::artifact_result(lab, run.id, *origin, method, 0)?
                    }
                    _ => {
                        move_selection(cursor, key.code, Method::ALL.len());
                        return Ok(None);
                    }
                }
            }
            Self::MethodResult(result) => {
                if let Some(preview) = result.preview.as_mut() {
                    return match key.code {
                        KeyCode::Esc => {
                            result.preview = None;
                            Ok(None)
                        }
                        KeyCode::Tab | KeyCode::BackTab => {
                            preview.manifest_focused = !preview.manifest_focused;
                            Ok(None)
                        }
                        KeyCode::Char('e') => {
                            Ok(RoutineEdit::for_selection(result).map(Self::RoutineEdit))
                        }
                        KeyCode::Char('t') => {
                            Ok(RecipeTest::for_selection(result)?.map(Self::RecipeForm))
                        }
                        _ => {
                            let offset = if preview.manifest_focused {
                                &mut preview.manifest_scroll
                            } else {
                                &mut preview.routine_scroll
                            };
                            scroll_prompt(offset, key.code);
                            Ok(None)
                        }
                    };
                }
                let index = Method::ALL
                    .iter()
                    .position(|method| *method == result.method)
                    .unwrap_or(0);
                match key.code {
                    KeyCode::Esc => Self::run(lab, result.run_id, result.origin, index)?,
                    _ => {
                        let Some(artifact) = &result.artifact else {
                            return Ok(None);
                        };
                        let selected = result.selection.selected().unwrap_or(0);
                        let back = || {
                            Self::artifact_result(
                                lab,
                                result.run_id,
                                result.origin,
                                result.method,
                                selected,
                            )
                        };
                        match key.code {
                            KeyCode::Char('t')
                                if let Some(draft) = RecipeTest::for_selection(result)? =>
                            {
                                Self::RecipeForm(draft)
                            }
                            KeyCode::Char('e')
                                if let Some(draft) = RoutineEdit::for_selection(result) =>
                            {
                                Self::RoutineEdit(draft)
                            }
                            KeyCode::Char('m') => Self::document(
                                if artifact.format == ArtifactFormat::LegacyPython {
                                    " Módulo anterior · Python 3 "
                                } else {
                                    " Manifiesto completo · JSON "
                                },
                                artifact.name.clone(),
                                artifact.source.clone(),
                                back()?,
                            ),
                            KeyCode::Enter
                                if let Some(function) = artifact.functions.get(selected) =>
                            {
                                let label = match artifact.format {
                                    ArtifactFormat::LabJavascript => {
                                        result.preview = Some(RoutinePreview::default());
                                        return Ok(None);
                                    }
                                    ArtifactFormat::GennieManifest => RECIPE_LABEL,
                                    ArtifactFormat::LegacyPython => " Código anterior · Python 3 ",
                                };
                                Self::document(
                                    label,
                                    function.name.clone(),
                                    function.source.clone(),
                                    back()?,
                                )
                            }
                            _ => {
                                move_selection(
                                    &mut result.selection,
                                    key.code,
                                    artifact.functions.len(),
                                );
                                return Ok(None);
                            }
                        }
                    }
                }
            }
            Self::Working(_, _, jobs) => {
                jobs.input(key.code);
                return Ok(None);
            }
            Self::BatchWorking(schedule) => {
                schedule.input(key.code);
                return Ok(None);
            }
            Self::CodexInfo(info) => {
                let tab = match key.code {
                    KeyCode::Esc => return Ok(info.back.take().map(|screen| *screen)),
                    KeyCode::Tab | KeyCode::BackTab => {
                        if info.tab == InfoTab::Tools {
                            InfoTab::Prompt
                        } else {
                            InfoTab::Tools
                        }
                    }
                    KeyCode::Left | KeyCode::Char('h') => InfoTab::Tools,
                    KeyCode::Right | KeyCode::Char('p') => InfoTab::Prompt,
                    _ => {
                        scroll_prompt(&mut info.scroll, key.code);
                        return Ok(None);
                    }
                };
                if info.tab != tab {
                    info.tab = tab;
                    info.scroll = 0;
                }
                return Ok(None);
            }
            Self::Testing(_, worker) => {
                if key.code == KeyCode::Esc {
                    worker.cancel();
                }
                return Ok(None);
            }
            Self::Comparing(comparison) => return comparison.input(lab, codex, key.code),
            Self::BatchResults(results) => return results.input(lab, codex, key.code),
            Self::Document { back, scroll, .. } => {
                if key.code == KeyCode::Esc {
                    return Ok(back.take().map(|screen| *screen));
                }
                scroll_prompt(scroll, key.code);
                return Ok(None);
            }
            Self::Remove(task) => match key.code {
                KeyCode::Esc | KeyCode::Char('n') => Self::tasks(lab, Some(task.id))?,
                KeyCode::Char('s') => {
                    lab.remove(task.id, task.revision)?;
                    Self::tasks(lab, None)?
                }
                _ => return Ok(None),
            },
            Self::Edit(_)
            | Self::BatchForm(..)
            | Self::RecipeForm(_)
            | Self::RoutineEdit(_)
            | Self::ConstructionPrompt(_) => unreachable!(),
        };
        Ok(Some(next))
    }
}

impl Screen {
    pub fn is_working(&self) -> bool {
        match self {
            Self::Working(_, _, jobs) => jobs.entries.iter().any(|job| job.result.is_none()),
            Self::BatchWorking(_) => true,
            Self::Testing(..) => true,
            Self::Comparing(comparison) => comparison.running(),
            Self::BatchResults(results) => results.running(),
            _ => false,
        }
    }

    pub fn finish(&mut self, lab: &Lab, codex: &Codex) -> Result<Option<Self>> {
        if let Self::BatchWorking(schedule) = self {
            return schedule.poll(lab, codex);
        }
        if let Self::BatchResults(results) = self {
            results.poll(lab, codex);
            return Ok(None);
        }
        if let Self::Comparing(comparison) = self {
            comparison.poll(lab);
            return Ok(None);
        }
        if let Self::Testing(draft, worker) = self {
            let Some(result) = worker.finish() else {
                return Ok(None);
            };
            let (label, text) = match result {
                Ok(result) => (" Resultado de la rutina ", recipe_response(result)?),
                Err(error) => (" La prueba no se completó ", error.to_string()),
            };
            return Ok(Some(Self::document(
                label,
                draft.name.clone(),
                text,
                Self::RecipeForm(draft.clone()),
            )));
        }
        let Self::Working(_, origin, jobs) = self else {
            return Ok(None);
        };
        if !jobs.poll() {
            return Ok(None);
        }
        let (_, last_run) = jobs.run_ids()?;
        if jobs.entries.len() > 1
            && let RunOrigin::Task(task_id) = *origin
        {
            return Ok(Some(Self::task(lab, task_id, Some(last_run))?));
        }
        Ok(Some(Self::run(
            lab,
            last_run,
            *origin,
            jobs.entries[0].method.index(),
        )?))
    }
}

fn attempt_details(run: Option<&Run>) -> String {
    let mut sections = Vec::new();
    if let Some(run) = run {
        if let Some(check) = &run.check {
            sections.push(format!(
                "Comprobación frente al análisis\n{}\n{}",
                check.status.label(),
                check.detail
            ));
        }
        if let Some(analysis) = &run.analysis {
            sections.push(ca2web_text(analysis));
        }
        if !run.activity.is_empty() {
            sections.push(activity_text(&run.activity));
        }
    }
    if sections.is_empty() {
        return "Este método no tiene actividad guardada.".into();
    }
    sections.join("\n\n")
}

fn ca2web_text(analysis: &Ca2WebAnalysis) -> String {
    use std::fmt::Write;
    let mut text = if analysis.status == Ca2WebStatus::Blocked {
        format!("Impedimento observado\n{}", analysis.analysis)
    } else {
        format!("Análisis de la captura\n{}", analysis.analysis)
    };
    if let Some(function) = &analysis.function {
        let _ = write!(
            text,
            "\n\nFunción propuesta · {}\n{}\n\nParámetros",
            function.name, function.purpose
        );
        if function.parameters.is_empty() {
            text.push_str("\nSin parámetros");
        }
        for parameter in &function.parameters {
            let required = if parameter.required {
                "obligatorio"
            } else {
                "opcional"
            };
            let _ = write!(
                text,
                "\n- {} · {} · {required}",
                parameter.name, parameter.r#type
            );
        }
        let _ = write!(
            text,
            "\n\nCampos de salida\n{}\n\nPaginación\n{}",
            function.output_fields.join(", "),
            function.pagination
        );
    }
    if !analysis.suggestions.is_empty() {
        text.push_str("\n\nHallazgos adicionales");
        for suggestion in &analysis.suggestions {
            let _ = write!(
                text,
                "\n- {} · {}\n  {}\n  Evidencia · {}",
                suggestion.kind.label(),
                suggestion.title,
                suggestion.benefit,
                suggestion.evidence
            );
        }
    }
    for (title, items) in [
        ("Contexto relevante", &analysis.context),
        ("Recorrido humano propuesto", &analysis.navigation),
        ("Por confirmar", &analysis.uncertainties),
    ] {
        if !items.is_empty() {
            let _ = write!(text, "\n\n{title}");
            for (index, item) in items.iter().enumerate() {
                let _ = write!(text, "\n{}. {item}", index + 1);
            }
        }
    }
    text
}

fn recipe_response(mut result: Value) -> Result<String> {
    let status = result["status"]
        .as_str()
        .unwrap_or("desconocido")
        .to_owned();
    let message = result["message"].as_str().map(str::to_owned);
    let data = result
        .as_object_mut()
        .and_then(|response| response.remove("data"));

    let mut sections = vec![format!("Estado · {status}")];
    if let Some(message) = message {
        sections.push(message);
    }
    if let Some(data) = data {
        sections.push(format!(
            "Datos devueltos\n{}",
            serde_json::to_string_pretty(&data)?
        ));
    }
    sections.push(format!(
        "Detalle de la prueba\n{}",
        serde_json::to_string_pretty(&result)?
    ));
    Ok(sections.join("\n\n"))
}

fn open_execution(lab: &Lab, codex: &Codex, task: &Task, method: Method) -> Result<Screen> {
    let request = lab.prepare(task.id, task.revision)?;
    Ok(Screen::Working(
        task.title.clone(),
        RunOrigin::Task(task.id),
        Jobs::single(Job::start(lab, codex, request, method)?),
    ))
}

fn repeat(
    lab: &Lab,
    codex: &Codex,
    run: &Run,
    origin: RunOrigin,
    method: Option<Method>,
) -> Result<Screen> {
    let request = lab.prepare_repeat(run.id)?;
    let jobs = match method {
        Some(method) => Jobs::single(Job::start(lab, codex, request, method)?),
        None => Jobs::start_all(lab, codex, request)?,
    };
    Ok(Screen::Working(
        format!("{} · repite el intento #{}", run.title, run.id),
        origin,
        jobs,
    ))
}

pub struct Jobs {
    pub entries: Vec<Job>,
    pub selected: usize,
}

impl Jobs {
    fn single(job: Job) -> Self {
        Self {
            entries: vec![job],
            selected: 0,
        }
    }

    fn start_all(lab: &Lab, codex: &Codex, request: RunRequest) -> Result<Self> {
        let request = lab.prepare_group(request)?;
        let mut jobs = Self {
            entries: Vec::new(),
            selected: 0,
        };
        for method in Method::ALL {
            jobs.entries
                .push(Job::start(lab, codex, request.clone(), method)?);
        }
        Ok(jobs)
    }

    pub fn current_mut(&mut self) -> &mut Job {
        &mut self.entries[self.selected]
    }

    fn input(&mut self, key: KeyCode) {
        match key {
            KeyCode::Esc => self.cancel(),
            KeyCode::Left => self.selected = self.selected.saturating_sub(1),
            KeyCode::Right => self.selected = (self.selected + 1).min(self.entries.len() - 1),
            KeyCode::Home => self.current_mut().scroll = Some(0),
            KeyCode::End => self.current_mut().scroll = None,
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown => {
                let job = self.current_mut();
                let mut scroll = job.scroll.unwrap_or(job.bottom);
                scroll_prompt(&mut scroll, key);
                job.scroll = (scroll < job.bottom).then_some(scroll);
            }
            _ => {}
        }
    }

    fn run_ids(&self) -> Result<(i64, i64)> {
        let mut first = i64::MAX;
        let mut last = 0;
        for job in &self.entries {
            let result = job
                .result
                .as_ref()
                .ok_or("Falta el resultado de la generación")?;
            let id = *result
                .as_ref()
                .map_err(|error| format!("{} · {error}", job.method.label()))?;
            first = first.min(id);
            last = last.max(id);
        }
        Ok((first, last))
    }

    fn cancel(&self) {
        for job in &self.entries {
            if job.result.is_none()
                && let Some(worker) = &job.worker
            {
                worker.cancel();
            }
        }
    }

    fn poll(&mut self) -> bool {
        for job in &mut self.entries {
            if job.result.is_none() {
                job.result = job.worker.as_mut().and_then(Worker::finish);
            }
        }
        self.entries.iter().all(|job| job.result.is_some())
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub struct Job {
    pub method: Method,
    worker: Option<Worker<i64>>,
    pub activity: ActivityLog,
    pub scroll: Option<u16>,
    pub bottom: u16,
    result: Option<Result<i64>>,
}

impl Job {
    fn start(lab: &Lab, codex: &Codex, request: RunRequest, method: Method) -> Result<Self> {
        let activity = ActivityLog::default();
        let observer = activity.clone();
        let lab = lab.clone();
        let codex = codex.clone();
        let worker = Worker::start("plugin-lab-generation", move |cancelled| {
            lab.execute(request, &codex, method, cancelled, &observer)
        })?;
        Ok(Self {
            worker: Some(worker),
            method,
            activity,
            scroll: None,
            bottom: 0,
            result: None,
        })
    }

    pub fn status(&self) -> &'static str {
        match &self.result {
            Some(Ok(_)) => "Finalizado",
            Some(Err(_)) => "Error",
            None if self.worker.as_ref().is_some_and(Worker::is_cancelled) => "Cancelando",
            None => "En curso",
        }
    }

    pub fn elapsed_seconds(&self) -> Option<u64> {
        self.result
            .is_none()
            .then(|| self.activity.elapsed_seconds())
    }
}

pub struct Worker<T> {
    worker: Option<JoinHandle<Result<T>>>,
    cancelled: Arc<AtomicBool>,
}

impl<T: Send + 'static> Worker<T> {
    fn start(
        name: &str,
        work: impl FnOnce(Arc<AtomicBool>) -> Result<T> + Send + 'static,
    ) -> Result<Self> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = cancelled.clone();
        let worker = thread::Builder::new()
            .name(name.into())
            .spawn(move || work(flag))?;
        Ok(Self {
            worker: Some(worker),
            cancelled,
        })
    }

    fn finish(&mut self) -> Option<Result<T>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        self.worker.take().map(|worker| {
            worker
                .join()
                .unwrap_or_else(|_| Err("El trabajo terminó inesperadamente".into()))
        })
    }
}

impl<T> Worker<T> {
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl<T> Drop for Worker<T> {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.cancel();
            let _ = worker.join();
        }
    }
}

fn selection(len: usize, index: usize) -> TableState {
    TableState::default().with_selected(len.checked_sub(1).map(|last| index.min(last)))
}

fn move_selection(state: &mut TableState, code: KeyCode, len: usize) {
    let (Some(index), Some(last)) = (state.selected(), len.checked_sub(1)) else {
        return;
    };
    let next = match code {
        KeyCode::Up => index.saturating_sub(1),
        KeyCode::Down => index.saturating_add(1).min(last),
        KeyCode::Home => 0,
        KeyCode::End => last,
        _ => return,
    };
    state.select(Some(next));
}

pub fn activity_time(seconds: u64) -> String {
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn activity_text(entries: &[ActivityEntry]) -> String {
    entries
        .iter()
        .map(|entry| {
            format!(
                "{}  {}\n{}",
                activity_time(entry.seconds),
                entry.source,
                entry.message
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn scroll_prompt(offset: &mut u16, code: KeyCode) {
    match code {
        KeyCode::Up => *offset = offset.saturating_sub(1),
        KeyCode::Down => *offset = offset.saturating_add(1),
        KeyCode::PageUp => *offset = offset.saturating_sub(4),
        KeyCode::PageDown => *offset = offset.saturating_add(4),
        _ => {}
    }
}

pub struct Draft {
    task: Option<(i64, i64)>,
    pub title: Field,
    pub prompt: Field,
    pub editing_prompt: bool,
}

impl Draft {
    fn new(task: Option<&Task>) -> Self {
        Self {
            task: task.map(|task| (task.id, task.revision)),
            title: Field::new(task.map_or("", |task| task.title.as_str())),
            prompt: Field::new(task.map_or("", |task| task.prompt.as_str())),
            editing_prompt: false,
        }
    }

    pub fn heading(&self) -> &'static str {
        if self.task.is_some() {
            "Editar tarea"
        } else {
            "Añadir tarea"
        }
    }

    fn input(&mut self, lab: &Lab, input: Event) -> Result<Option<Screen>> {
        if let Event::Key(key) = input {
            match key.code {
                KeyCode::Esc => return Ok(Some(Screen::tasks(lab, self.task.map(|(id, _)| id))?)),
                KeyCode::Tab | KeyCode::BackTab => {
                    self.editing_prompt = !self.editing_prompt;
                    return Ok(None);
                }
                KeyCode::Enter if !self.editing_prompt => {
                    self.editing_prompt = true;
                    return Ok(None);
                }
                KeyCode::Char('s') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    let id = match self.task {
                        Some((id, revision)) => {
                            lab.edit(id, revision, &self.title.text, &self.prompt.text)?;
                            id
                        }
                        None => lab.add(&self.title.text, &self.prompt.text)?,
                    };
                    return Ok(Some(Screen::task(lab, id, None)?));
                }
                _ => {}
            }
        }
        let (field, limit) = if self.editing_prompt {
            (&mut self.prompt, 8000)
        } else {
            (&mut self.title, 100)
        };
        match input {
            Event::Key(key) => field.key(key, self.editing_prompt, limit),
            Event::Paste(text) => {
                field.insert(&text.replace("\r\n", "\n"), self.editing_prompt, limit);
            }
            _ => {}
        }
        Ok(None)
    }
}

#[derive(Clone)]
pub struct Field {
    pub text: String,
    pub cursor: usize,
}

impl Field {
    fn new(text: &str) -> Self {
        Self {
            text: text.into(),
            cursor: text.len(),
        }
    }

    fn previous(&self) -> usize {
        self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next(&self) -> usize {
        self.cursor
            + self.text[self.cursor..]
                .chars()
                .next()
                .map_or(0, char::len_utf8)
    }

    fn key(&mut self, key: KeyEvent, multiline: bool, limit: usize) {
        match key.code {
            KeyCode::Left => self.cursor = self.previous(),
            KeyCode::Right => self.cursor = self.next(),
            KeyCode::Home => self.cursor = self.line_start(),
            KeyCode::End => self.cursor = self.line_end(),
            KeyCode::Up | KeyCode::Down => self.move_line(key.code),
            KeyCode::Backspace => {
                let previous = self.previous();
                self.text.drain(previous..self.cursor);
                self.cursor = previous;
            }
            KeyCode::Delete => {
                self.text.drain(self.cursor..self.next());
            }
            KeyCode::Enter if multiline => self.insert("\n", true, limit),
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.insert(character.encode_utf8(&mut [0; 4]), multiline, limit);
            }
            _ => {}
        }
    }

    fn line_start(&self) -> usize {
        self.text[..self.cursor]
            .rfind('\n')
            .map_or(0, |index| index + 1)
    }

    fn line_end(&self) -> usize {
        self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |index| self.cursor + index)
    }

    fn move_line(&mut self, direction: KeyCode) {
        let start = self.line_start();
        let end = self.line_end();
        let column = self.text[start..self.cursor].chars().count();
        let (start, end) = match direction {
            KeyCode::Up if start > 0 => {
                let end = start - 1;
                (
                    self.text[..end].rfind('\n').map_or(0, |index| index + 1),
                    end,
                )
            }
            KeyCode::Down if end < self.text.len() => {
                let start = end + 1;
                let end = self.text[start..]
                    .find('\n')
                    .map_or(self.text.len(), |index| start + index);
                (start, end)
            }
            _ => return,
        };
        self.cursor = self.text[start..end]
            .char_indices()
            .nth(column)
            .map_or(end, |(index, _)| start + index);
    }

    fn insert(&mut self, text: &str, multiline: bool, limit: usize) {
        let available = limit.saturating_sub(self.text.chars().count());
        let input: String = text
            .chars()
            .filter(|&character| !character.is_control() || (multiline && character == '\n'))
            .take(available)
            .collect();
        self.text.insert_str(self.cursor, &input);
        self.cursor += input.len();
    }
}

#[cfg(test)]
mod recipe_tests {
    use super::*;

    #[test]
    fn prefills_the_first_gmail_page_and_leaves_optional_filters_out() {
        let (arguments, hints) = recipe_fields(&json!({
            "transport": "gmail_inbox",
            "parameters": {
                "pagina": {"type": "integer", "minimum": 1, "maximum": 100},
                "consulta": {"type": "string", "required": false}
            }
        }));
        assert_eq!(arguments, json!({"pagina": 1}).as_object().unwrap().clone());
        assert!(
            hints
                .iter()
                .any(|hint| hint == "pagina · entero · obligatorio · mín. 1 · máx. 100")
        );
        assert!(
            hints
                .iter()
                .any(|hint| hint == "consulta · texto · opcional")
        );
    }
}
