//! Construcción de plugins bajo demanda, independiente del chat y sin scheduler.
mod boss;
mod external_mcp;
mod feedback;
mod mcp_activity;
mod mcp_attempts;
mod mcp_source;
mod mcp_store;
mod presentation;
mod script_tools;
mod scripts;
mod store;
mod strategy;
mod tools;
mod worker;
pub use boss::{AssignmentCheck, BossAssignment};
pub use external_mcp::McpPermissionRequired;
use gennie_core::{AppModule, AppState, Migration, Result};
use gennie_db::Database;
use gennie_llm::{Settings, codex::builder::BuilderControl};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::JoinHandle,
};
pub(crate) const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        sql: include_str!("../migrations/0001_build_jobs.sql"),
    },
    Migration {
        version: 2,
        sql: include_str!("../migrations/0002_assignment_queue.sql"),
    },
    Migration {
        version: 3,
        sql: include_str!("../migrations/0003_retry_source.sql"),
    },
    Migration {
        version: 4,
        sql: include_str!("../migrations/0004_recommended_route.sql"),
    },
    Migration {
        version: 5,
        sql: include_str!("../migrations/0005_retry_schedule.sql"),
    },
    Migration {
        version: 6,
        sql: include_str!("../migrations/0006_mcp_sources.sql"),
    },
    Migration {
        version: 7,
        sql: include_str!("../migrations/0007_mcp_attempts.sql"),
    },
    Migration {
        version: 8,
        sql: include_str!("../migrations/0008_delegation_origin.sql"),
    },
    Migration {
        version: 9,
        sql: include_str!("../migrations/0009_builder_messages.sql"),
    },
    Migration {
        version: 10,
        sql: include_str!("../migrations/0010_hidden_jobs.sql"),
    },
    Migration {
        version: 11,
        sql: include_str!("../migrations/0011_chat_completion.sql"),
    },
    Migration {
        version: 12,
        sql: include_str!("../migrations/0012_build_checkpoint.sql"),
    },
    Migration {
        version: 13,
        sql: include_str!("../migrations/0013_script_plugins.sql"),
    },
    Migration {
        version: 14,
        sql: include_str!("../migrations/0014_ca2web_boss_jobs.sql"),
    },
    Migration {
        version: 15,
        sql: include_str!("../migrations/0015_boss_chat.sql"),
    },
    Migration {
        version: 16,
        sql: include_str!("../migrations/0016_boss_notices.sql"),
    },
    Migration {
        version: 17,
        sql: include_str!("../migrations/0017_boss_monitoring.sql"),
    },
];
pub use script_tools::script_tools;
pub use store::{BuildEvent, Job};
pub use tools::{contextual_tools, tools};

fn matching_published_revision(job: &Job, published: &Value, candidate: &Value) -> Option<u64> {
    let revision = published.pointer("/plugin/revision")?.as_u64()?;
    let manifest = candidate.pointer("/plugin/manifest")?;
    (revision > job.base_revision
        && manifest.is_object()
        && manifest["id"] == job.plugin_id
        && manifest["origin"] == job.origin
        && Some(manifest) == published.pointer("/plugin/manifest"))
    .then_some(revision)
}

// BusyError se devuelve antes de enviar nada al navegador; solo ese caso admite espera.
fn wait_for_browser_delete(
    mut operation: impl FnMut() -> Result<Value>,
    stopping: impl Fn() -> bool,
) -> Result<Value> {
    loop {
        if stopping() {
            return Err("El módulo se está cerrando".into());
        }
        match operation() {
            Err(error) if error.is::<gennie_browser::BusyError>() => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

pub trait BuildJournal: Send + Sync {
    fn origin(&self) -> Result<i64>;
    fn exists(&self, conversation: i64) -> Result<bool>;
    fn target(&self, conversation: i64) -> Result<gennie_llm::delegation::Origin>;
    /// Acuse del inbox del bot, idempotente; nunca entrega directamente a la UI.
    fn deliver(&self, update: &gennie_llm::delegation::Update) -> Result<()>;
    /// Solo para un seguimiento pedido al preparar el Encargo desde el chat.
    fn start_monitoring(
        &self,
        _plugins: &Controller,
        _job: i64,
        _origin: &gennie_llm::delegation::Origin,
    ) -> Result<bool> {
        Ok(false)
    }
    /// Lectura de mensajes confirmados; ausencia no autoriza mostrar texto del helper.
    fn messages(
        &self,
        _origin: &gennie_llm::delegation::Origin,
        _job_id: i64,
        _plugin_id: &str,
        _legacy: bool,
        _through_sequence: i64,
    ) -> Result<Option<Vec<gennie_llm::delegation::BotMessage>>> {
        Ok(None)
    }
}
pub type SettingsProvider = Arc<dyn Fn() -> Result<Settings> + Send + Sync>;
/// El canal MCP conserva el límite del usuario; el constructor usa el perfil del helper.
pub struct AgentSettings {
    pub user: SettingsProvider,
    pub helper: SettingsProvider,
    pub credentials: gennie_llm::ModelCredentials,
}
impl AgentSettings {
    pub fn shared(settings: SettingsProvider) -> Self {
        Self {
            user: settings.clone(),
            helper: settings,
            credentials: gennie_llm::ModelCredentials::default(),
        }
    }
}
pub type AssignmentSource = Arc<dyn Fn() -> Result<(Vec<Value>, Option<i64>)> + Send + Sync>;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildRequest {
    pub request_key: String,
    pub plugin_id: String,
    pub origin: String,
    pub objective: String,
    #[serde(default = "default_build_attempts")]
    pub max_attempts: u32,
    #[serde(default = "default_build_seconds")]
    pub max_seconds: u64,
    #[serde(default)]
    pub retry_of: Option<i64>,
}
fn default_build_attempts() -> u32 {
    8
}
fn default_build_seconds() -> u64 {
    600
}
#[derive(Clone)]
pub struct Controller(Arc<Inner>);
struct Inner {
    traces: gennie_employees::traces::Traces,
    mcp: external_mcp::Service,
    store: store::Store,
    browser: gennie_browser::Controller,
    journal: Arc<dyn BuildJournal>,
    settings: SettingsProvider,
    credentials: gennie_llm::ModelCredentials,
    helper: PathBuf,
    root: PathBuf,
    enabled: AtomicBool,
    legacy_web: AtomicBool,
    stopping: Arc<AtomicBool>,
    script_execution: Mutex<()>,
    boss_check: Mutex<Option<AssignmentCheck>>,
    boss_wake: Mutex<Option<std::sync::mpsc::SyncSender<()>>>,
    boss_worker: Mutex<Option<JoinHandle<()>>>,
    revision: AtomicU64,
    delivery_error: Mutex<Option<String>>,
    commit: Mutex<()>,
    agent_configuration: Mutex<()>,
    active: Mutex<Option<(i64, BuilderControl)>>,
    builder_tool_calls: Mutex<()>,
    feedback_inflight: AtomicBool,
    worker: Mutex<Option<JoinHandle<()>>>,
    assignments: Mutex<Option<AssignmentSource>>,
}
pub struct PluginsModule {
    controller: Controller,
}
impl PluginsModule {
    pub fn new(
        db: Database,
        browser: gennie_browser::Controller,
        journal: Arc<dyn BuildJournal>,
        settings: AgentSettings,
        helper: PathBuf,
        root: PathBuf,
    ) -> Self {
        Self::with_traces(
            db,
            browser,
            journal,
            settings,
            helper,
            root,
            Default::default(),
        )
    }

    pub fn with_traces(
        db: Database,
        browser: gennie_browser::Controller,
        journal: Arc<dyn BuildJournal>,
        settings: AgentSettings,
        helper: PathBuf,
        root: PathBuf,
        traces: gennie_employees::traces::Traces,
    ) -> Self {
        Self {
            controller: Controller(Arc::new(Inner {
                traces,
                mcp: external_mcp::Service::new(
                    db.clone(),
                    root.parent().unwrap_or(&root).join("mcp"),
                    settings.user,
                ),
                store: store::Store(db),
                browser,
                journal,
                settings: settings.helper,
                credentials: settings.credentials,
                helper,
                root,
                enabled: AtomicBool::new(false),
                legacy_web: AtomicBool::new(true),
                stopping: Arc::new(AtomicBool::new(false)),
                script_execution: Mutex::new(()),
                boss_check: Mutex::new(None),
                boss_wake: Mutex::new(None),
                boss_worker: Mutex::new(None),
                revision: AtomicU64::new(0),
                delivery_error: Mutex::new(None),
                commit: Mutex::new(()),
                agent_configuration: Mutex::new(()),
                active: Mutex::new(None),
                builder_tool_calls: Mutex::new(()),
                feedback_inflight: AtomicBool::new(false),
                worker: Mutex::new(None),
                assignments: Mutex::new(None),
            })),
        }
    }
    pub fn controller(&self) -> Controller {
        self.controller.clone()
    }
    pub fn without_legacy_web(self) -> Self {
        self.controller.0.legacy_web.store(false, Ordering::Release);
        self
    }
}
impl AppModule for PluginsModule {
    fn name(&self) -> &'static str {
        "plugins"
    }
    fn optional_dependencies(&self) -> &'static [&'static str] {
        &["browser", "llm", "presence"]
    }
    fn migrations(&self) -> &'static [Migration] {
        MIGRATIONS
    }
    fn start(&self, _: &AppState) -> Result<()> {
        let mut worker = self
            .controller
            .0
            .worker
            .lock()
            .map_err(|_| "Worker de plugins inválido")?;
        if self.controller.0.enabled.load(Ordering::Acquire) {
            return Ok(());
        }
        let legacy_web = self.controller.0.legacy_web.load(Ordering::Acquire);
        if legacy_web {
            self.controller.0.store.recover()?;
        }
        self.controller.0.store.0.with_connection(|c| {
            c.execute(
                "UPDATE plugin_script_runs SET status='interrupted' WHERE status='running'",
                [],
            )?;
            Ok(())
        })?;
        self.controller.0.mcp.start()?;
        self.controller.0.enabled.store(true, Ordering::Release);
        self.controller.0.stopping.store(false, Ordering::Release);
        if !legacy_web {
            self.controller.start_boss()?;
        }
        if legacy_web {
            let controller = self.controller.clone();
            *worker = Some(
                std::thread::Builder::new()
                    .name("plugin-builder".into())
                    .spawn(move || worker::run(controller))?,
            );
        }
        Ok(())
    }
    fn stop(&self, _: &AppState) -> Result<()> {
        self.controller.stop()
    }
}
impl Drop for PluginsModule {
    fn drop(&mut self) {
        let _ = self.controller.stop();
    }
}
impl Controller {
    pub fn retire_legacy_history(&self) -> Result<()> {
        self.0.store.0.with_connection(|c| {
            let tx = c.transaction()?;
            tx.execute_batch(
                "DELETE FROM plugin_hidden_jobs;
                 DELETE FROM plugin_builder_messages;
                 DELETE FROM plugin_build_events;
                 DELETE FROM plugin_build_jobs;",
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    fn require_legacy_web(&self) -> Result<()> {
        if !self.0.legacy_web.load(Ordering::Acquire) {
            return Err("El catálogo web antiguo fue retirado. Usa Plugins → JavaScript.".into());
        }
        Ok(())
    }

    fn check_request(&self, request: &Value) -> Result<()> {
        if request["action"].as_str().is_some_and(|action| {
            action == "list" || action.starts_with("script_") || action.starts_with("mcp_")
        }) {
            return Ok(());
        }
        self.require_legacy_web()
    }
    /// La fuente es inyectada por bootstrap y se consulta en el worker propio.
    pub fn reconcile_assignments(&self, source: AssignmentSource) -> Result<()> {
        self.check()?;
        *self
            .0
            .assignments
            .lock()
            .map_err(|_| "Revisión de encargos inválida")? = Some(source);
        Ok(())
    }
    pub fn preparation_matches(&self, assignment: &Value, job_id: i64) -> Result<bool> {
        if !self.0.store.chat_completion(job_id)? {
            return Ok(false);
        }
        let id = assignment["id"].as_i64().ok_or("Encargo inválido")?;
        let revision = assignment["revision"].as_u64().ok_or("Revisión inválida")?;
        let apps = assignment["document"]["applications"]
            .as_array()
            .ok_or("Fuentes inválidas")?;
        for (index, app) in apps.iter().enumerate() {
            if self
                .assignment_job_for(assignment, app, id, revision, index)?
                .is_some_and(|(id, state)| id == job_id && state == "completed")
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub fn assignment_sources(&self, assignment: &Value) -> Result<Vec<Value>> {
        let id = assignment["id"].as_i64().ok_or("Encargo inválido")?;
        let revision = assignment["revision"].as_u64().ok_or("Revisión inválida")?;
        let apps = assignment["document"]["applications"]
            .as_array()
            .ok_or("Fuentes no válidas")?;
        apps.iter()
            .enumerate()
            .map(|(index, app)| {
                let status = if app["kind"] == "desktop" {
                    "desktop_unsupported".to_owned()
                } else if app["kind"] != "web" {
                    "unsupported".to_owned()
                } else if web_origin(app).is_none() {
                    "origin_required".to_owned()
                } else if let Some((job_id, state)) = self.assignment_job_for(assignment, app, id, revision, index)?
                {
                    let job = self.0.store.get(job_id)?;
                    return Ok(json!({"source":app["name"],"kind":app["kind"],"status":state,"recommended_route":job.recommended_route}));
                } else {
                    "not_investigated".to_owned()
                };
                Ok(json!({"source":app["name"],"kind":app["kind"],"status":status}))
            })
            .collect()
    }
    fn assignment_job_for(
        &self,
        assignment: &Value,
        app: &Value,
        id: i64,
        revision: u64,
        index: usize,
    ) -> Result<Option<(i64, String)>> {
        let legacy = format!("assignment_{id}_{revision}_{index}");
        let Some(instance) = assignment_instance(assignment)? else {
            return self.0.store.assignment_job(&legacy);
        };
        let key = format!("{legacy}_{instance}");
        if let Some(job) = self.0.store.assignment_job(&key)? {
            return Ok(Some(job));
        }
        if let (Some(root), Some(created), Some(origin)) = (
            self.0.store.assignment_root(&legacy)?,
            assignment["created_at"].as_str(),
            web_origin(app),
        ) {
            // Las fechas de SQLite usan el mismo formato UTC con milisegundos.
            if created.len() == 24
                && root.created_at.len() == 24
                && root.created_at.as_str() > created
                && root.origin == origin
                && root.objective == assignment_objective(&assignment["document"])
            {
                return self.0.store.assignment_job(&legacy);
            }
        }
        Ok(None)
    }
    pub fn revision(&self) -> u64 {
        self.0
            .revision
            .load(Ordering::Acquire)
            .wrapping_add(self.0.mcp.revision())
            .wrapping_add(self.0.browser.execution_revision())
    }
    fn touch(&self) {
        self.0.revision.fetch_add(1, Ordering::AcqRel);
    }
    fn check(&self) -> Result<()> {
        if !self.0.enabled.load(Ordering::Acquire) || self.0.stopping.load(Ordering::Acquire) {
            return Err("El módulo de plugins está desactivado o cerrándose".into());
        }
        Ok(())
    }
    fn permitted(&self) -> Result<Settings> {
        self.check()?;
        self.require_legacy_web()?;
        let settings = (self.0.settings)()?;
        if !settings.run_commands || !settings.local_actions {
            return Err("El constructor necesita el control de aplicaciones activado".into());
        }
        Ok(settings)
    }
    pub fn catalogue_changed(&self, request: &Value, response: &Value) -> Result<()> {
        if response["status"] == "deleted" {
            let id = request["plugin_id"].as_str().ok_or("Falta plugin_id")?;
            for job in self.0.store.list()?.iter().filter(|j| {
                j.plugin_id == id
                    && matches!(
                        j.state.as_str(),
                        "queued" | "running" | "waiting_user" | "interrupted" | "blocked"
                    )
            }) {
                self.cancel(job.id)?;
            }
        }
        self.touch();
        Ok(())
    }
    pub fn catalogue(&self) -> Result<Value> {
        if !self.0.legacy_web.load(Ordering::Acquire) {
            self.check()?;
            return Ok(json!({"mcp_sources":self.0.mcp.list()?}));
        }
        self.catalogue_with(|| {
            self.0
                .browser
                .call(json!({"method":"plugins","action":"list"}))
        })
    }
    pub fn recover_web_observation(
        &self,
        plugin: &str,
        function: &str,
        revision: i64,
        arguments: &Value,
        attempt: Option<i64>,
    ) -> Result<bool> {
        self.check()?;
        self.require_legacy_web()?;
        self.0
            .browser
            .recover_web_observation(plugin, function, revision, arguments, attempt)
    }
    fn catalogue_with(&self, fetch: impl FnOnce() -> Result<Value>) -> Result<Value> {
        self.check()?;
        // Los trabajos son independientes del proceso del navegador. Una operación web
        // en curso no debe ocultarlos ni convertir un catálogo desconocido en uno vacío.
        let jobs = self.0.store.list()?;
        let mut result = match fetch() {
            Ok(mut value) => {
                value["catalogue_status"] = json!("ready");
                value
            }
            Err(error) => json!({
                "plugins":null,
                "catalogue_status":if error.is::<gennie_browser::BusyError>() {"busy"} else {"unavailable"},
                "catalogue_error":error.to_string()
            }),
        };
        result["jobs"] = serde_json::to_value(
            jobs.iter()
                .map(|job| self.present_job(job))
                .collect::<Result<Vec<_>>>()?,
        )?;
        match self.0.mcp.list() {
            Ok(sources) => {
                result["mcp_sources"] = sources;
                result["mcp_catalogue_status"] = json!("ready");
            }
            Err(error) => {
                result["mcp_sources"] = Value::Null;
                result["mcp_catalogue_status"] = json!("unavailable");
                result["mcp_catalogue_error"] = json!(error.to_string());
            }
        }
        result["delivery_error"] = serde_json::to_value(
            self.0
                .delivery_error
                .lock()
                .map_err(|_| "Estado de entrega inválido")?
                .clone(),
        )?;
        Ok(result)
    }
    /// Prepara bajo demanda las fuentes web de un encargo recién guardado.
    /// El resultado distingue el commit del encargo de la aceptación del trabajo.
    pub fn prepare_assignment(
        &self,
        assignment: &Value,
        conversation: Option<i64>,
    ) -> Result<Value> {
        self.prepare_assignment_inner(assignment, conversation, false)
    }
    fn prepare_assignment_inner(
        &self,
        assignment: &Value,
        conversation: Option<i64>,
        pending_only: bool,
    ) -> Result<Value> {
        let id = assignment["id"]
            .as_i64()
            .filter(|id| *id > 0)
            .ok_or("Encargo inválido")?;
        let document = &assignment["document"];
        if document["method"]["plugin_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("mcp:"))
        {
            return Ok(json!({"sources":[],"status":"not_needed"}));
        }
        let applications = document["applications"]
            .as_array()
            .ok_or("Fuentes no válidas")?;
        let monitoring_source = document["monitoring"]["source"]["name"].as_str();
        let is_web_source = |app: &Value| {
            app["kind"] == "web" && monitoring_source.is_none_or(|name| app["name"] == name)
        };
        let mut sources = Vec::new();
        if !applications.iter().any(is_web_source) {
            if monitoring_source.is_some() {
                return Err("La fuente del seguimiento necesita una aplicación web con el mismo nombre y su URL oficial para prepararla".into());
            }
            return Ok(json!({"sources":sources}));
        }
        self.check()?;
        let revision = assignment["revision"]
            .as_u64()
            .filter(|v| *v > 0)
            .ok_or("Revisión de encargo inválida")?;
        let mut jobs = self.jobs()?;
        let catalogue = self.catalogue();
        let records = catalogue
            .as_ref()
            .ok()
            .and_then(|v| v["plugins"].as_array());
        for (index, app) in applications.iter().enumerate() {
            if !is_web_source(app) {
                continue;
            }
            if let Some((job_id, state)) =
                self.assignment_job_for(assignment, app, id, revision, index)?
            {
                if !pending_only {
                    let status = match state.as_str() {
                        "queued" | "running" => "started",
                        "waiting_user" | "interrupted" => "existing_job",
                        _ => "previous_job",
                    };
                    sources.push(
                        json!({"source":app["name"],"status":status,"job_id":job_id,"state":state}),
                    );
                }
                continue;
            }
            let Some(url) = app["url"].as_str() else {
                sources.push(json!({"source":app["name"],"status":"origin_required"}));
                continue;
            };
            let Ok(url) = reqwest::Url::parse(url) else {
                sources.push(json!({"source":app["name"],"status":"origin_required"}));
                continue;
            };
            if !matches!(url.scheme(), "http" | "https")
                || !url.username().is_empty()
                || url.password().is_some()
            {
                sources.push(json!({"source":app["name"],"status":"origin_required"}));
                continue;
            }
            let origin = url.origin().ascii_serialization();
            let plugin_id = assignment_plugin_id(assignment, id, index)?;
            if let Some(function) = records.and_then(|records| {
                ready_assignment_function(document, records, &plugin_id, &origin)
            }) {
                if !pending_only {
                    sources.push(json!({"source":app["name"],"status":"ready","plugin_id":plugin_id,"function":function,"execution_enabled":false}));
                }
                continue;
            }
            let prior = jobs.iter().find(|j| {
                j.origin == origin
                    && j.plugin_id == plugin_id
                    && matches!(
                        j.state.as_str(),
                        "queued" | "running" | "waiting_user" | "interrupted"
                    )
            });
            if records.is_none() && prior.is_none() {
                sources.push(json!({"source":app["name"],"status":"not_started","message":"No se pudo consultar el catálogo de plugins; vuelve a intentarlo."}));
                continue;
            }
            let mut objective = assignment_objective(document);
            if let Some(fields) = assignment["monitoring_fields"].as_array() {
                let fields = fields
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                objective.push_str(&format!("\nVerifica una función de consulta acotada que proyecte una colección de registros con estos campos: {fields}. No inventes valores ausentes para acreditar el contrato."));
                if let Some(identity) = document["monitoring"]["source"]["identity_field"]
                    .as_str()
                    .filter(|_| {
                        document["monitoring"]["conditions"]
                            .as_array()
                            .is_some_and(|conditions| {
                                conditions.iter().any(|c| c["kind"] == "important_message")
                            })
                    })
                {
                    objective.push_str(&format!(" Usa un workflow con una colección tracking y un paso read de primer nivel. Para confirmar mensajes nuevos se requiere tracking.key={identity}, identity=stable y coverage=complete del ámbito acordado. Si la fuente ofrece solo una ventana, indica la limitación y conserva la cobertura observada."));
                } else {
                    objective.push_str(" Para HTTP o una página usa result_type=array y fields. Para workflow usa una colección tracking con un paso read de primer nivel.");
                }
            }
            let request_key = match assignment_instance(assignment)? {
                Some(instance) => format!("assignment_{id}_{revision}_{index}_{instance}"),
                None => format!("assignment_{id}_{revision}_{index}"),
            };
            let request = BuildRequest {
                request_key,
                plugin_id,
                origin,
                objective,
                max_attempts: 8,
                max_seconds: 600,
                retry_of: None,
            };
            let outcome = (|| -> Result<Job> {
                self.permitted()?;
                let chat = match conversation {
                    Some(id) => id,
                    None => self.0.journal.origin()?,
                };
                if !self.0.journal.exists(chat)? {
                    return Err("El chat de origen ya no está disponible".into());
                }
                let target = self.0.journal.target(chat)?;
                let job = self.0.store.create_target_with_completion(
                    &request,
                    &target,
                    0,
                    true,
                    conversation.is_none(),
                )?;
                self.notify();
                Ok(job)
            })();
            match outcome {
                Ok(job) => {
                    jobs.push(job.clone());
                    let status = match job.state.as_str() {
                        "queued" | "running" => "started",
                        "waiting_user" | "interrupted" => "existing_job",
                        _ => "previous_job",
                    };
                    sources.push(json!({"source":app["name"],"status":status,"job_id":job.id,"state":job.state}));
                },
                Err(error) => sources.push(json!({"source":app["name"],"status":"not_started","message":error.to_string()})),
            }
        }
        Ok(json!({"sources":sources}))
    }
    pub fn submit(&self, request: BuildRequest, conversation: Option<i64>) -> Result<Job> {
        self.permitted()?;
        if !valid_id(&request.plugin_id) {
            return Err("El identificador del plugin debe comenzar por una letra minúscula y contener solo letras minúsculas, números y guion bajo; revisa el identificador y vuelve a intentar".into());
        }
        if request.request_key.trim().is_empty()
            || request.request_key.len() > 200
            || request.objective.trim().is_empty()
            || request.objective.len() > 8000
            || !(1..=8).contains(&request.max_attempts)
            || !(30..=1800).contains(&request.max_seconds)
        {
            return Err("Solicitud de construcción inválida".into());
        }
        let origin = reqwest::Url::parse(&request.origin).map_err(|_| "Origen web inválido")?;
        if !matches!(origin.scheme(), "http" | "https")
            || origin.origin().ascii_serialization() != request.origin
            || !origin.username().is_empty()
            || origin.password().is_some()
        {
            return Err("Usa únicamente el origen HTTP/HTTPS sin barra final, ruta ni credenciales; vuelve a intentar".into());
        }
        let conversation = match conversation {
            Some(id) => id,
            None => self.0.journal.origin()?,
        };
        if !self.0.journal.exists(conversation)? {
            return Err("El chat de origen ya no está disponible".into());
        }
        let current = self
            .0
            .browser
            .call(json!({"method":"plugins","action":"get","plugin_id":request.plugin_id}))?;
        if current["status"] == "plugin_not_found" && current["revision"].as_i64().unwrap_or(0) > 0
        {
            self.0
                .browser
                .recover_deleted_web_attempts(&request.plugin_id)?;
        }
        let revision = current["plugin"]["revision"]
            .as_u64()
            .or_else(|| current["revision"].as_u64())
            .unwrap_or(0);
        let target = self.0.journal.target(conversation)?;
        let job = self
            .0
            .store
            .create_target(&request, &target, revision, false)?;
        self.notify();
        Ok(job)
    }
    pub fn cancel(&self, id: i64) -> Result<Job> {
        self.check()?;
        let _commit = self
            .0
            .commit
            .lock()
            .map_err(|_| "Estado de promoción inválido")?;
        self.cancel_locked(id)
    }
    fn cancel_locked(&self, id: i64) -> Result<Job> {
        let job = self.0.store.get(id)?;
        if job.state == "completed" || job.state == "cancelled" {
            return Ok(job);
        }
        self.0.store.transition(
            id,
            "cancelled",
            "Construcción cancelada. La versión publicada se conserva.",
        )?;
        if let Some((active, control)) = self
            .0
            .active
            .lock()
            .map_err(|_| "Constructor inválido")?
            .as_ref()
            && *active == id
        {
            control.cancel();
        }
        self.notify();
        self.0.store.get(id)
    }
    // Solo detener al constructor si no tiene una llamada contextual en vuelo.
    fn cancel_owned_builder_when_idle(&self, plugin_id: &str) -> Result<()> {
        let _tool_guard = match self.0.builder_tool_calls.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::WouldBlock) => return Ok(()),
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Err("Estado de herramientas del constructor inválido".into());
            }
        };
        let _commit = self
            .0
            .commit
            .lock()
            .map_err(|_| "Estado de promoción inválido")?;
        let active_id = self
            .0
            .active
            .lock()
            .map_err(|_| "Constructor inválido")?
            .as_ref()
            .map(|(id, _)| *id);
        if let Some(id) = active_id {
            let job = self.0.store.get(id)?;
            if job.plugin_id == plugin_id && job.state == "running" {
                self.cancel_locked(id)?;
            }
        }
        Ok(())
    }
    fn has_active_builder_for(&self, plugin_id: &str) -> Result<bool> {
        let active_id = self
            .0
            .active
            .lock()
            .map_err(|_| "Constructor inválido")?
            .as_ref()
            .map(|(id, _)| *id);
        match active_id {
            Some(id) => Ok(self.0.store.get(id)?.plugin_id == plugin_id),
            None => Ok(false),
        }
    }
    pub fn resume(&self, id: i64) -> Result<Job> {
        self.permitted()?;
        if self.0.store.has_uncertain_messages(id)? {
            return Err("La recepción de una instrucción anterior es incierta; no se puede reanudar automáticamente".into());
        }
        let job = self.0.store.get(id)?;
        if !matches!(
            job.state.as_str(),
            "waiting_user" | "interrupted" | "blocked"
        ) {
            return Err(
                "Solo se puede continuar un trabajo en espera, interrumpido o bloqueado".into(),
            );
        }
        // Una publicación parcial idéntica al candidato puede ser la nueva base.
        // Si cambió por separado, conservar la revisión anterior para detectar conflicto.
        if let Ok(published) = self.0.browser.call(json!({"method":"plugins","action":"get","plugin_id":job.plugin_id}))
            && let Ok(candidate) = self.0.browser.call(json!({"method":"candidate","action":"get","plugin_id":job.plugin_id,"candidate_id":format!("job_{}",job.id)}))
            && let Some(revision) = matching_published_revision(&job,&published,&candidate)
            && !self.0.store.adopt_matching_published_base(job.id,job.base_revision,revision)?
        {
            return Err("El trabajo cambió antes de actualizar su revisión base".into());
        }
        self.0.store.transition(
            id,
            "queued",
            "Construcción reanudada; comprobaré el acceso y el candidato guardado.",
        )?;
        self.notify();
        self.0.store.get(id)
    }
    fn claim(&self) -> Result<Option<Job>> {
        let _configuration = self
            .0
            .agent_configuration
            .lock()
            .map_err(|_| "Configuración del helper inválida")?;
        self.check()?;
        let settings = match (self.0.settings)() {
            Err(error) if error.is::<gennie_employees::HelperDisabled>() => return Ok(None),
            result => result?,
        };
        if !settings.run_commands || !settings.local_actions {
            return Ok(None);
        }
        self.0.store.claim()
    }
    /// Serializa el cambio de perfiles con la toma de un trabajo; no espera IO de red.
    pub fn while_builder_idle<T>(&self, save: impl FnOnce() -> Result<T>) -> Result<T> {
        if !self.0.legacy_web.load(Ordering::Acquire) {
            return save();
        }
        let _configuration = self
            .0
            .agent_configuration
            .lock()
            .map_err(|_| "Configuración del helper inválida")?;
        if self
            .0
            .active
            .lock()
            .map_err(|_| "Constructor inválido")?
            .is_some()
            || self
                .0
                .store
                .list()?
                .iter()
                .any(|job| job.state == "running")
        {
            return Err("El helper está construyendo. Espera a que termine o cancela el trabajo antes de cambiar los empleados".into());
        }
        save()
    }
    pub fn jobs(&self) -> Result<Vec<Job>> {
        self.check()?;
        self.0.store.list()
    }
    /// Propaga el contexto del consumidor a ejecuciones web y MCP.
    pub fn observe_web_page(
        &self,
        plugin: &str,
        function: &str,
        revision: u64,
        arguments: &Value,
        prior: Option<(&str, u64)>,
    ) -> Result<Value> {
        self.check()?;
        self.require_legacy_web()?;
        let mut request = json!({
            "method": "plugin_run", "action": "run", "plugin_id": plugin,
            "function_name": function, "expected_revision": revision, "arguments": arguments,
        });
        if let Some((id, index)) = prior {
            request["batch"] = json!({"id":id,"index":index});
        } else {
            request["monitoring_page"] = json!(true);
        }
        self.0.browser.automate(request)
    }
    pub fn run_observed_gmail_action(
        &self,
        plugin: &str,
        function: &str,
        revision: u64,
        arguments: &Value,
        body_hash: &str,
    ) -> Result<Value> {
        self.check()?;
        self.require_legacy_web()?;
        self.0.browser.automate(json!({
            "method":"plugin_run","action":"run","plugin_id":plugin,
            "function_name":function,"expected_revision":revision,"arguments":arguments,
            "observed_body_hash":body_hash,
        }))
    }
    pub fn request_with_context(
        &self,
        request: Value,
        context: gennie_mcp::CallContext,
    ) -> Result<Value> {
        self.check()?;
        context.check()?;
        self.check_request(&request)?;
        match request["action"].as_str(){
            Some("mcp_run")=>self.0.mcp.execute_with_context(request["server_id"].as_str().ok_or("Falta servidor MCP")?,request["tool"].as_str().ok_or("Falta herramienta MCP")?,request["expected_revision"].as_i64().ok_or("Falta revisión MCP")?,request["arguments"].clone(),context),
            Some("run"|"verify"|"prepare")=>self.0.browser.automate_with_context(json!({"method":"plugin_run","action":request["action"],"plugin_id":request["plugin_id"],"function_name":request["function_name"],"expected_revision":request["expected_revision"],"arguments":request["arguments"]}),context),
            _=>self.request(request),
        }
    }
    /// FRB recibe un documento pequeño; solo las operaciones del catálogo son editables.
    /// Ruta de lectura incremental del ejecutor. No se registra como herramienta del modelo.
    pub fn observe_feed(
        &self,
        server: &str,
        tool: &str,
        revision: i64,
        arguments: Value,
    ) -> Result<Value> {
        self.0.mcp.observe_feed(server, tool, revision, arguments)
    }

    pub fn request(&self, request: Value) -> Result<Value> {
        self.check()?;
        self.check_request(&request)?;
        match request["action"].as_str() {
            Some(action @ ("script_list" | "script_get" | "script_save" | "script_delete" | "script_run" | "script_generate" | "script_generate_boss" | "script_boss_job")) => self.script_request(action, &request),
            Some("web_attempts")=>self.0.browser.web_attempts(request["plugin_id"].as_str().ok_or("Falta plugin web")?,request["after"].as_i64()),
            Some("web_reconcile")=>self.0.browser.reconcile_web(request["plugin_id"].as_str().ok_or("Falta plugin web")?,request["attempt_id"].as_i64().ok_or("Falta intento web")?,request["expected_revision"].as_i64().ok_or("Falta revisión web")?,request["resolution"].as_str().ok_or("Falta comprobación web")?),
            Some("web_close_unconfirmed")=>self.0.browser.close_unconfirmed_web(request["plugin_id"].as_str().ok_or("Falta plugin web")?,request["attempt_id"].as_i64().ok_or("Falta intento web")?,request["expected_revision"].as_i64().ok_or("Falta revisión web")?),
            Some("mcp_list")=>Ok(json!({"servers":self.0.mcp.list()?})),
            Some("mcp_get")=>Ok(json!({"server":self.0.mcp.get(request["server_id"].as_str().ok_or("Falta servidor MCP")?)?})),
            Some("mcp_attempts")=>self.0.mcp.pending_page(request["server_id"].as_str().ok_or("Falta servidor MCP")?,request["after"].as_i64()),
            Some("mcp_save")=>{
                let spec: mcp_source::Specification=serde_json::from_value(request["specification"].clone()).map_err(|_|"Configuración MCP inválida")?;
                Ok(json!({"server":self.0.mcp.save(spec,request["expected_revision"].as_i64().ok_or("Falta revisión MCP")?)?}))
            }
            Some("mcp_connect")=>Ok(json!({"server":self.0.mcp.connect(request["server_id"].as_str().ok_or("Falta servidor MCP")?,request["expected_revision"].as_i64().ok_or("Falta revisión MCP")?)?})),
            Some("mcp_disconnect")=>{self.0.mcp.disconnect(request["server_id"].as_str().ok_or("Falta servidor MCP")?)?;Ok(json!({"status":"disconnected"}))}
            Some("mcp_permissions")=>{
                let allowed:Vec<String>=serde_json::from_value(request["allowed_tools"].clone()).map_err(|_|"Permisos MCP inválidos")?;
                Ok(json!({"server":self.0.mcp.permissions(request["server_id"].as_str().ok_or("Falta servidor MCP")?,request["expected_revision"].as_i64().ok_or("Falta revisión MCP")?,&allowed,request["enabled"].as_bool().ok_or("Falta estado MCP")?)?}))
            }
            Some("mcp_delete")=>self.0.mcp.delete(request["server_id"].as_str().ok_or("Falta servidor MCP")?,request["expected_revision"].as_i64().ok_or("Falta revisión MCP")?),
            Some("mcp_reconcile")=>Ok(json!({"server":self.0.mcp.reconcile(request["server_id"].as_str().ok_or("Falta servidor MCP")?,request["expected_revision"].as_i64().ok_or("Falta revisión MCP")?,request["attempt_id"].as_i64().ok_or("Falta intento MCP")?,request["resolution"].as_str().ok_or("Falta resultado comprobado")?)?})),
            Some("mcp_run")=>self.0.mcp.execute(request["server_id"].as_str().ok_or("Falta servidor MCP")?,request["tool"].as_str().ok_or("Falta herramienta MCP")?,request["expected_revision"].as_i64().ok_or("Falta revisión MCP")?,request["arguments"].clone()),
            Some("mcp_prepare")=>self.0.mcp.prepare_execution(request["server_id"].as_str().ok_or("Falta servidor MCP")?,request["tool"].as_str().ok_or("Falta herramienta MCP")?,request["expected_revision"].as_i64().ok_or("Falta revisión MCP")?,request["arguments"].clone()),
            Some("list")=>self.catalogue(),
            Some("export")=>self.0.browser.call(json!({"method":"plugins","action":"export","plugin_id":request["plugin_id"],"expected_revision":request["expected_revision"]})),
            Some("import")=>{
                let result=self.0.browser.call(json!({"method":"plugins","action":"import","package":request["package"],"new_id":request["new_id"]}))?;
                if result["status"]=="saved" { self.touch(); }
                Ok(result)
            }
            Some("save")=>{
                let result=self.0.browser.call(json!({"method":"plugins","action":"save","manifest":request["manifest"],"expected_revision":request["expected_revision"]}))?;
                self.touch();Ok(result)
            }
            Some("delete")=>{
                let id=request["plugin_id"].as_str().ok_or("Falta plugin_id")?;
                let revision=request["expected_revision"].as_i64().filter(|r| *r > 0).ok_or("Falta revisión válida")?;
                let result=wait_for_browser_delete(|| {
                    self.cancel_owned_builder_when_idle(id)?;
                    // El worker libera la pestaña propia antes de dejar de figurar activo.
                    if self.has_active_builder_for(id)? { return Err(Box::new(gennie_browser::BusyError)); }
                    let _commit=self.0.commit.lock().map_err(|_| "Estado de promoción inválido")?;
                    self.0.browser.delete_plugin_from_user(id,revision,|| {
                        for job in self.0.store.list()?.iter().filter(|j|j.plugin_id==id&&matches!(j.state.as_str(),"queued"|"running"|"waiting_user"|"interrupted"|"blocked")) {self.cancel_locked(job.id)?;}
                        Ok(())
                    })
                }, || self.0.stopping.load(Ordering::Acquire))?;
                self.touch();Ok(result)
            }
            Some("hide_cancelled_job")=>{
                let id=request["job_id"].as_i64().filter(|id|*id>0).ok_or("Falta un job_id válido")?;
                self.0.store.hide_cancelled(id)?;
                self.touch();
                Ok(json!({"status":"hidden"}))
            }
            Some("get_job")=>{
                let job=self.0.store.get(request["job_id"].as_i64().filter(|id|*id>0).ok_or("Falta un job_id válido")?)?;
                let live=self.0.store.has_live_successor(&job.plugin_id,job.id)?;
                Ok(json!({"job":self.present_job(&job)?,"has_live_successor":live}))
            }
            Some("connect")=>{
                let manifest=if let Some(id)=request["job_id"].as_i64() {
                    let job=self.0.store.get(id)?;
                    let candidate=self.0.browser.call(json!({"method":"candidate","action":"get","candidate_id":format!("job_{}",id),"plugin_id":job.plugin_id}))?;
                    if candidate["plugin"]["manifest"].is_object(){candidate["plugin"]["manifest"].clone()}else{json!({"origin":job.origin})}
                }else{
                    self.0.browser.call(json!({"method":"plugins","action":"get","plugin_id":request["plugin_id"]}))?["plugin"]["manifest"].clone()
                };
                let url=manifest["login_url"].as_str().or_else(||manifest["origin"].as_str()).ok_or("No se encuentra el origen del plugin")?;
                self.0.browser.open()?;
                self.0.browser.call(json!({"method":"navigate","url":url}))?;
                Ok(json!({"status":"opened","message":"Completa el acceso en Gennie Web y vuelve a probar o continuar el trabajo."}))
            }
            Some("run"|"verify"|"prepare")=>self.0.browser.automate(json!({"method":"plugin_run","action":request["action"],"plugin_id":request["plugin_id"],"function_name":request["function_name"],"expected_revision":request["expected_revision"],"arguments":request["arguments"]})),
            Some("build")=>{
                let build:BuildRequest=serde_json::from_value(request["request"].clone()).map_err(|_|"Datos de construcción inválidos")?;
                let origin=request["trigger_conversation_id"].as_i64();
                Ok(json!({"job":self.present_job(&self.submit(build,origin)?)?}))
            }
            Some("cancel")=>Ok(json!({"job":self.present_job(&self.cancel(request["job_id"].as_i64().ok_or("Falta job_id")?)?)?})),
            Some("resume")=>Ok(json!({"job":self.present_job(&self.resume(request["job_id"].as_i64().ok_or("Falta job_id")?)?)?})),
            Some("review_builder_message")=>{
                self.0.store.review_message(request["job_id"].as_i64().ok_or("Falta job_id")?,request["message_id"].as_i64().ok_or("Falta message_id")?,request["resolution"].as_str().ok_or("Falta resolución")?)?;
                self.notify();
                Ok(json!({"status":"reviewed"}))
            },
            _=>Err("Operación de plugins no válida".into()),
        }
    }
    pub fn cancel_if_disallowed(&self) {
        self.0.mcp.cancel_if_disallowed();
        if self.permitted().is_err() {
            let active = self.0.active.lock().ok().and_then(|active| active.clone());
            if let Some((id, control)) = active {
                if self.0.store.get(id).is_ok_and(|job| job.state == "running") {
                    let _=self.transition(id,"interrupted","La construcción se pausó al desactivar el control de aplicaciones. Puedes continuar cuando lo actives de nuevo.");
                }
                control.cancel();
            }
        }
    }

    fn notify(&self) {
        self.touch();
        let result = self.0.store.deliver(self.0.journal.as_ref());
        if let Ok(mut error) = self.0.delivery_error.lock() {
            *error=result.err().map(|_|"No se pudieron entregar algunos avances al chat de origen; se reintentará sin duplicarlos.".into());
        }
    }
    fn transition(&self, id: i64, state: &str, message: &str) -> Result<()> {
        self.0.store.transition(id, state, message)?;
        self.notify();
        Ok(())
    }
    fn stop(&self) -> Result<()> {
        self.0.enabled.store(false, Ordering::Release);
        self.0.stopping.store(true, Ordering::Release);
        self.stop_boss()?;
        let mcp_result = self.0.mcp.stop();
        if let Some((_, control)) = self
            .0
            .active
            .lock()
            .map_err(|_| "Constructor inválido")?
            .as_ref()
        {
            control.cancel();
        }
        if let Some(worker) = self.0.worker.lock().map_err(|_| "Worker inválido")?.take() {
            worker
                .join()
                .map_err(|_| "El constructor terminó inesperadamente")?;
        }
        let _script = self
            .0
            .script_execution
            .lock()
            .map_err(|_| "Ejecución de scripts inválida")?;
        mcp_result
    }
}
// Reutilizar solo el método elegido explícitamente y su prueba vigente, sin activar horarios.
fn ready_assignment_function<'a>(
    document: &Value,
    records: &'a [Value],
    plugin_id: &str,
    origin: &str,
) -> Option<&'a str> {
    if document["method"]["plugin_id"].as_str()? != plugin_id {
        return None;
    }
    let requested = document["method"]["functions"].as_array()?;
    let allowed = document["authorization"]["allowed_routes"].as_array()?;
    let plugin = records
        .iter()
        .find(|p| p["manifest"]["id"] == plugin_id && p["manifest"]["origin"] == origin)?;
    let revision = plugin["revision"].as_u64().filter(|r| *r > 0)?;
    plugin["manifest"]["functions"]
        .as_array()?
        .iter()
        .find_map(|f| {
            let name = f["name"].as_str()?;
            if !requested.iter().any(|v| v == name) {
                return None;
            }
            let route = match f["transport"].as_str()? {
                "http" => "http",
                "page"
                | "observe"
                | "sequence"
                | "read_flow"
                | "gmail_inbox"
                | "gmail_print"
                | "gmail_archive"
                | "gmail_trash"
                | "gmail_importance"
                | "linkedin_conversations"
                | "linkedin_notifications" => "web",
                _ => return None,
            };
            let proof = &plugin["verified"][name];
            (allowed.iter().any(|v| v == route)
                && proof["revision"].as_u64() == Some(revision)
                && proof["verified_at"].is_string())
            .then_some(name)
        })
}
fn assignment_plugin_id(assignment: &Value, id: i64, index: usize) -> Result<String> {
    if let Some(explicit) = assignment["document"]["method"]["plugin_id"]
        .as_str()
        .filter(|id| !id.is_empty())
    {
        if !valid_id(explicit) {
            return Err("Identificador de plugin del encargo inválido".into());
        }
        return Ok(explicit.to_owned());
    }
    Ok(match assignment_instance(assignment)? {
        Some(instance) => format!("assignment_{instance}_{index}"),
        None => format!("assignment_{id}_{index}"),
    })
}
fn assignment_instance(assignment: &Value) -> Result<Option<&str>> {
    let Some(value) = assignment.get("instance_id") else {
        return Ok(None);
    };
    let value = value.as_str().ok_or("Identidad de encargo inválida")?;
    if value.len() != 32
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("Identidad de encargo inválida".into());
    }
    Ok(Some(value))
}
fn assignment_objective(document: &Value) -> String {
    format!(
        "Objetivo del encargo: {}\nAlcance autorizado: {}\nInvestiga las capacidades disponibles. Describe explícitamente las operaciones que no se puedan realizar; no declares completo el objetivo si faltan.",
        document["description"].as_str().unwrap_or(""),
        document["authorization"]["scope"]
            .as_str()
            .unwrap_or("Solo las operaciones expresamente descritas en el encargo")
    )
}
fn web_origin(app: &Value) -> Option<String> {
    let url = reqwest::Url::parse(app["url"].as_str()?).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(url.origin().ascii_serialization())
}
pub(crate) fn valid_id(value: &str) -> bool {
    value.len() <= 64
        && value.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

#[cfg(test)]
mod integration_tests;

#[cfg(test)]
mod identity_tests {
    use super::*;
    #[test]
    fn explicit_assignment_method_requires_current_proof_origin_and_permission() {
        let document = json!({"method":{"plugin_id":"shared","functions":["report"]},"authorization":{"allowed_routes":["web"]}});
        let plugin = json!({"manifest":{"id":"shared","origin":"https://example.test","functions":[{"name":"report","transport":"sequence"}]},"revision":3,"verified":{"report":{"revision":3,"verified_at":"2026-12-06T00:00:00Z"}}});
        assert_eq!(
            ready_assignment_function(
                &document,
                std::slice::from_ref(&plugin),
                "shared",
                "https://example.test"
            ),
            Some("report")
        );
        assert_eq!(
            ready_assignment_function(
                &document,
                std::slice::from_ref(&plugin),
                "shared",
                "https://other.test"
            ),
            None
        );
        for (pointer, value) in [
            ("/method", Value::Null),
            ("/method/functions", json!(["other"])),
            ("/authorization/allowed_routes", json!([])),
        ] {
            let mut changed = document.clone();
            *changed.pointer_mut(pointer).unwrap() = value;
            assert_eq!(
                ready_assignment_function(
                    &changed,
                    std::slice::from_ref(&plugin),
                    "shared",
                    "https://example.test"
                ),
                None
            );
        }
        for (pointer, value) in [
            ("/revision", json!(4)),
            ("/verified/report/verified_at", Value::Null),
            ("/manifest/functions/0/transport", json!("program")),
        ] {
            let mut changed = plugin.clone();
            *changed.pointer_mut(pointer).unwrap() = value;
            assert_eq!(
                ready_assignment_function(&document, &[changed], "shared", "https://example.test"),
                None
            );
        }
    }
    #[test]
    fn assignment_plugin_identity_does_not_collapse_same_site_instances() {
        let first =
            json!({"instance_id":"923e84e506399cc918834b56935d29c8","document":{"method":null}});
        let second =
            json!({"instance_id":"ecdfcb49d626e5343d8aa4dccf3e8e23","document":{"method":null}});
        assert_ne!(
            assignment_plugin_id(&first, 1, 0).unwrap(),
            assignment_plugin_id(&second, 2, 0).unwrap()
        );
        let linked = json!({"instance_id":"ecdfcb49d626e5343d8aa4dccf3e8e23","document":{"method":{"plugin_id":"shared"}}});
        assert_eq!(assignment_plugin_id(&linked, 2, 0).unwrap(), "shared");
    }
}
