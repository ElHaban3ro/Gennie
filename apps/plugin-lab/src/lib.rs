mod activity;
mod browser;
mod bundle;
mod ca2web;
mod codex;
mod gennie;
mod repository;
mod runner;

pub use activity::{ActivityEntry, ActivityLog};
pub use browser::Browser;
pub use codex::{
    CA2WEB_DOM_ACCESS, Codex, HISTORICAL_TOOL_ACCESS, TOOL_ACCESS, has_browser_access,
};
pub use gennie_ca2web::{
    Analysis as Ca2WebAnalysis, Check as Ca2WebCheck, CheckStatus as Ca2WebCheckStatus,
    Status as Ca2WebStatus,
};
pub use gennie_db::Result;
pub use repository::Lab;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityTag {
    Slow,
    TooSlow,
    DidNotWork,
    WorksWell,
    MissingFunction,
}

impl QualityTag {
    pub const ALL: [Self; 5] = [
        Self::Slow,
        Self::TooSlow,
        Self::DidNotWork,
        Self::WorksWell,
        Self::MissingFunction,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Slow => "Lento",
            Self::TooSlow => "Demasiado lento",
            Self::DidNotWork => "No funcionó",
            Self::WorksWell => "Funciona bien",
            Self::MissingFunction => "Falta una función",
        }
    }
}

#[derive(Clone, Copy)]
pub enum TestOutcome {
    Ok,
    Failed,
    Cancelled,
    NotRun,
}

impl TestOutcome {
    fn key(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::NotRun => "not_run",
        }
    }
}

pub struct ComparisonResult<'a> {
    pub method: Method,
    pub run_id: Option<i64>,
    pub function_name: Option<&'a str>,
    pub outcome: TestOutcome,
    pub duration_ms: Option<i64>,
    pub tags: &'a [QualityTag],
    pub error: Option<&'a str>,
    pub arguments: Option<&'a serde_json::Value>,
    pub activity: &'a [ActivityEntry],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Codex,
    Gennie,
    Ca2Web,
}

impl Method {
    pub const ALL: [Self; 3] = [Self::Codex, Self::Gennie, Self::Ca2Web];

    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|method| *method == self)
            .unwrap_or(0)
    }

    fn key(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Gennie => "gennie",
            Self::Ca2Web => "ca2web",
        }
    }

    fn from_key(key: &str) -> Self {
        match key {
            "ca2web" => Self::Ca2Web,
            "gennie" => Self::Gennie,
            _ => Self::Codex,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex independiente",
            Self::Gennie => "Gennie",
            Self::Ca2Web => "Ca2Web",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Attempt {
    pub model: String,
    pub duration_ms: i64,
    pub failure: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Task {
    pub id: i64,
    pub revision: i64,
    pub title: String,
    pub prompt: String,
    pub latest: Option<Attempt>,
    pub latest_gennie: Option<Attempt>,
    pub latest_ca2web: Option<Attempt>,
}

pub struct Run {
    pub method: Method,
    pub id: i64,
    group_id: Option<i64>,
    pub revision: i64,
    pub title: String,
    pub prompt: String,
    pub repeated_from: Option<i64>,
    pub created_at: String,
    pub full_prompt: Option<String>,
    pub activity: Vec<ActivityEntry>,
    pub attempt: Option<Attempt>,
    pub plugin: Option<Plugin>,
    pub analysis: Option<Ca2WebAnalysis>,
    pub check: Option<Ca2WebCheck>,
}

pub struct RunGroup {
    pub(crate) runs: Vec<Run>,
}

impl RunGroup {
    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    pub fn primary(&self) -> &Run {
        &self.runs[0]
    }

    pub fn contains(&self, id: i64) -> bool {
        self.runs.iter().any(|run| run.id == id)
    }

    pub fn get(&self, method: Method) -> Option<&Run> {
        self.runs.iter().find(|run| run.method == method)
    }

    pub fn is_grouped(&self) -> bool {
        self.primary().group_id.is_some()
    }
}

#[derive(Clone)]
pub struct RunRequest {
    task_id: i64,
    revision: i64,
    title: String,
    prompt: String,
    repeated_from: Option<i64>,
    group_id: Option<i64>,
    instructions: Option<std::sync::Arc<str>>,
}

#[derive(Debug)]
pub struct Plugin {
    pub method: Method,
    pub run_id: i64,
    pub name: String,
    pub model: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtifactFormat {
    LegacyPython,
    GennieManifest,
    LabJavascript,
}

pub struct Artifact {
    pub format: ArtifactFormat,
    pub name: String,
    pub description: String,
    pub source: String,
    pub functions: Vec<GeneratedFunction>,
}

impl Artifact {
    pub fn script_bundle(&self) -> Result<gennie_browser::routines::Bundle> {
        if self.format != ArtifactFormat::LabJavascript {
            return Err("El intento no contiene un plugin JavaScript".into());
        }
        let mut manifest: serde_json::Value = serde_json::from_str(&self.source)?;
        let functions = manifest["functions"]
            .as_array_mut()
            .ok_or("Faltan las funciones")?;
        if functions.len() != self.functions.len() {
            return Err("Las funciones no coinciden con el manifiesto".into());
        }
        for (entry, function) in functions.iter_mut().zip(&self.functions) {
            if entry["name"] != function.name {
                return Err("La rutina no coincide con el manifiesto".into());
            }
            entry
                .as_object_mut()
                .ok_or("Función inválida")?
                .remove("language");
            entry["source"] = serde_json::Value::String(
                function
                    .implementation
                    .clone()
                    .ok_or("Falta el JavaScript guardado")?,
            );
        }
        gennie_browser::routines::decode(&serde_json::to_vec(&manifest)?)
    }
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct GeneratedFunction {
    pub name: String,
    pub description: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub implementation: Option<String>,
    #[serde(default)]
    pub verified: bool,
}

struct Generation {
    ca2web: Option<ca2web::Review>,
    method: Method,
    model: String,
    duration_ms: i64,
    full_prompt: String,
    outcome: std::result::Result<Vec<u8>, String>,
}
