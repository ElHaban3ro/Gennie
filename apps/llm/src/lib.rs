use gennie_employees as employees;
mod channels;
pub mod codex;
pub mod context;
pub mod delegation;
#[cfg(test)]
mod employee_tests;
pub mod notices;
pub mod openai;
mod providers;
mod reply;
mod settings;
mod spoken;
mod title;
mod tool_use;
mod turn;
pub use channels::ChannelReply;
pub use providers::ModelCredentials;
pub use tool_use::{ToolOutcome, ToolUse};
pub use turn::Progress as TurnProgress;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct QuotedMessage {
    pub speaker: String,
    pub text: String,
    pub created_at: String,
    pub truncated: bool,
}

pub use settings::Settings;

pub fn retire_legacy_builder(db: &gennie_db::Database) -> Result<()> {
    db.with_connection(|c| {
        let tx = c.transaction()?;
        tx.execute_batch(
            "DELETE FROM llm_delegation_updates WHERE delegation_id IN
                 (SELECT id FROM llm_delegations WHERE source_id='plugin_builder');
             DELETE FROM llm_delegations WHERE source_id='plugin_builder';
             DELETE FROM llm_architect_prompts WHERE architect_id='plugin_builder';
             DELETE FROM llm_architects WHERE id='plugin_builder';",
        )?;
        tx.commit()?;
        Ok(())
    })
}

pub struct CompletedResponse<'a> {
    pub text: &'a str,
    pub voice: Option<&'a str>,
    pub final_only: bool,
}

use gennie_core::{AppModule, AppState, Migration, Result};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::JoinHandle,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyInterruption {
    Cancelled,
    Failed,
}
impl ReplyInterruption {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "cancelled" => Ok(Self::Cancelled),
            "failed" => Ok(Self::Failed),
            _ => Err("Estado de respuesta desconocido".into()),
        }
    }
}

/// Persistencia local inyectada por bootstrap; se invoca únicamente desde el worker.
pub trait ConversationJournal: Send + Sync {
    fn channel_thread(&self, _key: &str) -> Result<Option<String>> {
        Err("El diario no admite canales".into())
    }
    fn activate_channel(
        &self,
        _connection: &gennie_db::SqliteConnection,
        _key: &str,
        _thread: &str,
    ) -> Result<()> {
        Err("El diario no admite canales".into())
    }

    fn active_thread(&self, _assistant: &str) -> Result<Option<String>> {
        Err("El diario no admite sesiones por asistente".into())
    }

    fn activate_assistant(
        &self,
        connection: &gennie_db::SqliteConnection,
        assistant: &str,
        thread: &str,
        title: Option<&str>,
    ) -> Result<()> {
        if assistant != employees::Role::Bot.id() {
            return Err("El diario no admite sesiones por asistente".into());
        }
        self.activate(connection, "codex", thread, title)
    }

    fn activate_channel_for(
        &self,
        connection: &gennie_db::SqliteConnection,
        assistant: &str,
        key: &str,
        thread: &str,
    ) -> Result<()> {
        if assistant != employees::Role::Bot.id() {
            return Err("El diario no admite sesiones por asistente".into());
        }
        self.activate_channel(connection, key, thread)
    }

    fn delegation_origin(&self, _conversation: i64) -> Result<Option<delegation::Origin>> {
        Err("El diario no admite delegaciones".into())
    }
    fn delegation_context(
        &self,
        _origin: &delegation::Origin,
    ) -> Result<Option<Vec<delegation::ContextMessage>>> {
        Err("El diario no admite contexto de delegaciones".into())
    }
    /// Usa la conexión prestada: mensaje y recibo del inbox se confirman juntos.
    fn deliver_delegation(
        &self,
        _connection: &gennie_db::SqliteConnection,
        _update: &delegation::Update,
        _text: &str,
    ) -> Result<bool> {
        Err("El diario no admite mensajes de delegaciones".into())
    }
    fn deliver_execution_notice(
        &self,
        _connection: &gennie_db::SqliteConnection,
        _update: &notices::Update,
        _text: &str,
    ) -> Result<bool> {
        Err("El diario no admite resultados de Encargos".into())
    }
    /// Participa en la transacción del hilo, sin abrir otra conexión ni confirmar por separado.
    fn activate(
        &self,
        connection: &gennie_db::SqliteConnection,
        provider: &str,
        thread_id: &str,
        title: Option<&str>,
    ) -> Result<()>;
    fn append(&self, provider: &str, thread_id: &str, speaker: &str, text: &str) -> Result<()>;
    fn begin_turn(&self, _provider: &str, _thread: &str, _turn: &str) -> Result<()> {
        Ok(())
    }
    fn record_tool(
        &self,
        _provider: &str,
        _thread: &str,
        _turn: &str,
        _usage: &ToolUse,
    ) -> Result<()> {
        Err("El diario no admite evidencia de herramientas".into())
    }
    fn append_response(
        &self,
        provider: &str,
        thread: &str,
        _turn: &str,
        _item: Option<&str>,
        text: &str,
    ) -> Result<()> {
        self.append(provider, thread, "assistant", text)
    }
    fn append_completed_response(
        &self,
        provider: &str,
        thread: &str,
        turn: &str,
        item: Option<&str>,
        response: CompletedResponse<'_>,
    ) -> Result<()> {
        self.append_response(provider, thread, turn, item, response.text)
    }
    /// Identifica la respuesta recién confirmada, si el diario admite esta consulta.
    fn response_message_id(
        &self,
        _provider: &str,
        _thread: &str,
        _turn: &str,
        _item: Option<&str>,
        _text: &str,
    ) -> Result<Option<i64>> {
        Ok(None)
    }
    fn append_interrupted_response(
        &self,
        _provider: &str,
        _thread: &str,
        _turn: &str,
        _item: Option<&str>,
        _text: &str,
        _reason: ReplyInterruption,
    ) -> Result<()> {
        Err("El diario no admite respuestas interrumpidas".into())
    }
    fn finish_turn(&self, _provider: &str, _thread: &str, _turn: &str) -> Result<()> {
        Ok(())
    }
    fn finish_turn_with_result(
        &self,
        provider: &str,
        thread: &str,
        turn: &str,
        _completed: bool,
    ) -> Result<()> {
        self.finish_turn(provider, thread, turn)
    }

    /// Guarda entrada y cita juntas; rechaza referencias que no pueda comprobar.
    fn append_user(
        &self,
        provider: &str,
        thread_id: &str,
        text: &str,
        reply_to: Option<i64>,
    ) -> Result<Option<QuotedMessage>> {
        if reply_to.is_some() {
            return Err("El diario no admite citas".into());
        }
        self.append(provider, thread_id, "user", text)?;
        Ok(None)
    }

    /// Insertar entrada/cita y reservar avisos en una transacción del propietario.
    fn prepare_user(
        &self,
        provider: &str,
        thread: &str,
        text: &str,
        reply_to: Option<i64>,
    ) -> Result<context::PreparedUser> {
        Ok(context::PreparedUser {
            quote: self.append_user(provider, thread, text, reply_to)?,
            context: None,
            batch_id: None,
        })
    }
    fn confirm_context(&self, _provider: &str, _thread: &str, _batch: i64) -> Result<()> {
        Err("El diario no admite recibos de contexto".into())
    }
    fn uncertain_context(&self, _provider: &str, _thread: &str, _batch: i64) -> Result<()> {
        Err("El diario no admite recibos de contexto".into())
    }
    /// Solo reutilizar un chat visible, activo y sin mensajes persistidos.
    fn is_empty(&self, provider: &str, thread_id: &str) -> Result<bool> {
        let _ = (provider, thread_id);
        Ok(false)
    }
    /// Reserva una sola generación y devuelve el primer intercambio ya persistido.
    fn claim_title_input(
        &self,
        provider: &str,
        thread_id: &str,
    ) -> Result<Option<(String, String)>> {
        let _ = (provider, thread_id);
        Ok(None)
    }
    fn update_title(&self, provider: &str, thread_id: &str, title: &str) -> Result<()> {
        let _ = (provider, thread_id, title);
        Ok(())
    }
    /// Se emite después del commit de activación.
    fn committed(&self);
}

fn reuse_empty_chat(
    db: &gennie_db::Database,
    journal: Option<&dyn ConversationJournal>,
) -> Result<bool> {
    match (journal, codex::load_thread(db)?) {
        (Some(journal), Some(thread_id)) => journal.is_empty("codex", &thread_id),
        _ => Ok(false),
    }
}

#[cfg(test)]
type TestConnector = Arc<dyn Fn(codex::ProcessHandle) -> Result<codex::Session> + Send + Sync>;
pub type InvocationFinished = Arc<dyn Fn(&str) -> Result<()> + Send + Sync>;
pub struct LlmModule {
    traces: employees::traces::Traces,
    mode: gennie_configs::ChatMode,
    model_credentials: ModelCredentials,
    invocation_gate: Arc<Mutex<()>>,
    channel_db: Mutex<Option<gennie_db::Database>>,
    invocation: Arc<Mutex<Option<String>>>,
    invocation_finished: Mutex<Option<InvocationFinished>>,
    journal: Option<Arc<dyn ConversationJournal>>,
    tools: Mutex<Option<gennie_mcp::Launch>>,
    notice_guide: Mutex<Option<notices::guidance::GuideFactory>>,
    completion: Mutex<Option<delegation::CompletionFactory>>,
    worker: Mutex<Option<Worker>>,
    #[cfg(test)]
    test_connector: Mutex<Option<TestConnector>>,
}
struct Worker {
    sender: SyncSender<Command>,
    events: Arc<Mutex<Receiver<Event>>>,
    pending: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
    process: codex::ProcessHandle,
    live_stop: Arc<AtomicBool>,
    turns: turn::Control,
    handle: JoinHandle<()>,
    delegations: delegation::Worker,
    settings: Arc<Mutex<Settings>>,
}
#[derive(Clone)]
pub struct Controller {
    live_stop: Arc<AtomicBool>,
    delegations: delegation::Receiver,
    sender: SyncSender<Command>,
    events: Arc<Mutex<Receiver<Event>>>,
    pending: Arc<AtomicBool>,
    settings: Arc<Mutex<Settings>>,
    turns: turn::Control,
}
pub type RealtimePeer<'a> = dyn FnMut(Option<&str>) -> Result<bool> + 'a;
pub type RealtimeStatus<'a> = dyn FnMut(&str) + 'a;
pub type RealtimeConnect<'a> =
    dyn FnMut(&str, &mut RealtimePeer<'_>, &mut RealtimeStatus<'_>) -> Result<()> + 'a;
pub type RealtimeTransport = Box<
    dyn FnOnce(&AtomicBool, &mut RealtimeStatus<'_>, &mut RealtimeConnect<'_>) -> Result<()> + Send,
>;

enum Command {
    Connect,
    Live(RealtimeTransport),
    Speak(
        String,
        Option<i64>,
        turn::Ticket,
        Option<bool>,
        Option<String>,
    ),
    NewChat(Option<String>),
    SaveSettings(Settings),
    SaveEmployee(
        employees::Profile,
        Option<Vec<u8>>,
        mpsc::Sender<std::result::Result<employees::Profile, String>>,
    ),
    Shutdown,
}
#[derive(Debug)]
pub enum Event {
    Connected,
    LiveStatus(String),
    Connecting,
    Disconnected(String),
    HistoryWarning(String),
    DelegationMessage {
        origin: delegation::Origin,
        text: String,
    },
    Speech {
        id: String,
        event: SpeechEvent,
    },
    NewChatReady,
    Failed(String),
    SettingsSaved(Settings),
    SettingsSaveFailed(String),
}

#[derive(Debug)]
pub enum SpeechEvent {
    Connecting,
    Connected,
    UserSaved(String),
    Delta(String),
    Complete(String),
    Spoken {
        text: String,
        adapted: bool,
    },
    VoiceDebug {
        message_id: i64,
        text: String,
    },
    Interrupted {
        text: String,
        saved: bool,
        reason: ReplyInterruption,
    },
    HistoryWarning(String),
    Finished {
        cancelled: bool,
        error: Option<String>,
        error_recorded: bool,
    },
}

impl Default for LlmModule {
    fn default() -> Self {
        Self {
            mode: gennie_configs::ChatMode::Codex,
            model_credentials: ModelCredentials::default(),
            traces: Default::default(),
            invocation_gate: Arc::default(),
            channel_db: Mutex::new(None),
            invocation: Arc::default(),
            invocation_finished: Mutex::new(None),
            journal: None,
            tools: Mutex::new(None),
            notice_guide: Mutex::new(None),
            completion: Mutex::new(None),
            worker: Mutex::new(None),
            #[cfg(test)]
            test_connector: Mutex::new(None),
        }
    }
}
impl LlmModule {
    pub fn with_traces(mut self, traces: employees::traces::Traces) -> Self {
        self.traces = traces;
        self
    }

    pub fn with_model_credentials(mut self, credentials: ModelCredentials) -> Self {
        self.model_credentials = credentials;
        self
    }

    /// Composición previa al arranque; la guía se consulta solo para políticas consentidas.
    pub fn configure_notice_guide(&self, guide: notices::guidance::GuideFactory) -> Result<()> {
        if self
            .worker
            .lock()
            .map_err(|_| "Worker de conversación inválido")?
            .is_some()
        {
            return Err("Configura la guía antes de arrancar".into());
        }
        *self
            .notice_guide
            .lock()
            .map_err(|_| "Guía de avisos inválida")? = Some(guide);
        Ok(())
    }
    /// Hilo emisor del turno en curso; no sigue la selección de lectura de la UI.
    pub fn invocation_context(&self) -> Arc<Mutex<Option<String>>> {
        self.invocation.clone()
    }
    /// Notifica el fin del turno al propietario de recursos asociados al hilo.
    pub fn configure_invocation_finished(&self, callback: InvocationFinished) -> Result<()> {
        if self.worker.lock().map_err(|_| "Worker inválido")?.is_some() {
            return Err("Configura el callback antes de iniciar LLM".into());
        }
        *self
            .invocation_finished
            .lock()
            .map_err(|_| "Callback de turno inválido")? = Some(callback);
        Ok(())
    }
    /// Composición antes de start; no se modifica una sesión en marcha.
    pub fn configure_completion(&self, completion: delegation::CompletionFactory) -> Result<()> {
        if self.worker.lock().map_err(|_| "Worker inválido")?.is_some() {
            return Err("Configura la continuación antes de iniciar LLM".into());
        }
        *self
            .completion
            .lock()
            .map_err(|_| "Continuación inválida")? = Some(completion);
        Ok(())
    }
    pub fn configure_tools(&self, tools: gennie_mcp::Launch) -> Result<()> {
        if self.worker.lock().map_err(|_| "Worker inválido")?.is_some() {
            return Err("Configura MCP antes de iniciar LLM".into());
        }
        *self
            .tools
            .lock()
            .map_err(|_| "Configuración MCP inválida")? = Some(tools);
        Ok(())
    }
    pub fn with_journal(journal: Arc<dyn ConversationJournal>) -> Self {
        Self {
            journal: Some(journal),
            ..Self::default()
        }
    }
    pub fn with_mode(
        mode: gennie_configs::ChatMode,
        journal: Arc<dyn ConversationJournal>,
    ) -> Self {
        Self {
            mode,
            ..Self::with_journal(journal)
        }
    }
}
impl AppModule for LlmModule {
    fn name(&self) -> &'static str {
        "llm"
    }
    fn optional_dependencies(&self) -> &'static [&'static str] {
        // Los pendientes del bot solo se atienden después de habilitar el cliente
        // de guía si está activo; no confundir su arranque con indisponibilidad.
        &["proactivity"]
    }
    fn migrations(&self) -> &'static [Migration] {
        &[
            Migration {
                version: 1,
                sql: include_str!("../migrations/0001_conversation.sql"),
            },
            Migration {
                version: 2,
                sql: include_str!("../migrations/0002_preferences.sql"),
            },
            Migration {
                version: 3,
                sql: include_str!("../migrations/0003_memory.sql"),
            },
            Migration {
                version: 4,
                sql: include_str!("../migrations/0004_remove_memory.sql"),
            },
            Migration {
                version: 5,
                sql: include_str!("../migrations/0005_architects.sql"),
            },
            Migration {
                version: 6,
                sql: include_str!("../migrations/0006_delegations.sql"),
            },
            Migration {
                version: 7,
                sql: include_str!("../migrations/0007_delegation_render_metrics.sql"),
            },
            Migration {
                version: 8,
                sql: include_str!("../migrations/0008_execution_notices.sql"),
            },
            Migration {
                version: 9,
                sql: include_str!("../migrations/0009_contextual_notices.sql"),
            },
            Migration {
                version: 10,
                sql: include_str!("../migrations/0010_expandable_architects.sql"),
            },
            Migration {
                version: 11,
                sql: include_str!("../migrations/0011_owned_architect_prompts.sql"),
            },
            Migration {
                version: 12,
                sql: include_str!("../migrations/0012_discover_known_sources.sql"),
            },
            Migration {
                version: 13,
                sql: include_str!("../migrations/0013_builder_execution_contract.sql"),
            },
            Migration {
                version: 14,
                sql: include_str!("../migrations/0014_builder_integration_context.sql"),
            },
            Migration {
                version: 15,
                sql: include_str!("../migrations/0015_chat_execution.sql"),
            },
            Migration {
                version: 16,
                sql: include_str!("../migrations/0016_background_delegation.sql"),
            },
            employees::CATALOG_MIGRATION,
            Migration {
                version: 18,
                sql: include_str!("../migrations/0018_notice_render_usage.sql"),
            },
            Migration {
                version: 19,
                sql: include_str!("../migrations/0019_notice_follow_up.sql"),
            },
        ]
    }
    fn start(&self, state: &AppState) -> Result<()> {
        match self.mode {
            gennie_configs::ChatMode::Codex => self.start_codex(state),
        }
    }

    fn stop(&self, state: &AppState) -> Result<()> {
        self.stop_conversation(state)
    }
}

impl LlmModule {
    fn start_codex(&self, state: &AppState) -> Result<()> {
        let mut guard = self
            .worker
            .lock()
            .map_err(|_| "Worker de conversación inválido")?;
        if guard.is_some() {
            return Ok(());
        }
        let (sender, commands) = mpsc::sync_channel(4);
        let (event_sender, events) = mpsc::channel();
        let events = Arc::new(Mutex::new(events));
        let pending = Arc::new(AtomicBool::new(false));
        let stopping = Arc::new(AtomicBool::new(false));
        #[cfg(test)]
        let test_connector = self
            .test_connector
            .lock()
            .map_err(|_| "Fixture de sesión inválido")?
            .take();
        let process = codex::ProcessHandle::with_credentials(self.model_credentials.clone());
        let turns = turn::Control::new(process.clone());
        let worker_turns = turns.clone();
        let db = state.db.clone();
        let journal = self.journal.clone();
        let tools = self
            .tools
            .lock()
            .map_err(|_| "Configuración MCP inválida")?
            .clone();
        employees::list(&db)?;
        let settings = Arc::new(Mutex::new(settings::load(&db)?));
        *self
            .channel_db
            .lock()
            .map_err(|_| "Estado del canal inválido")? = Some(db.clone());
        let invocation_gate = self.invocation_gate.clone();
        let invocation = self.invocation.clone();
        let invocation_finished = self
            .invocation_finished
            .lock()
            .map_err(|_| "Callback de turno inválido")?
            .clone();
        let worker_settings = settings.clone();
        let worker_pending = pending.clone();
        let worker_stopping = stopping.clone();
        let worker_process = process.clone();
        let live_stop = Arc::new(AtomicBool::new(false));
        let worker_live_stop = live_stop.clone();
        let traces = self.traces.clone();
        let delegations = delegation::Worker::start_with_completion(
            db.clone(),
            journal.clone(),
            event_sender.clone(),
            self.notice_guide
                .lock()
                .map_err(|_| "Guía de avisos inválida")?
                .clone(),
            self.completion
                .lock()
                .map_err(|_| "Continuación inválida")?
                .clone(),
            tools.as_ref().map(|t| t.helper.clone()),
            self.model_credentials.clone(),
        )?;
        let handle = std::thread::Builder::new()
            .name("llm-conversation".into())
            .spawn(move || {
                let mut session = None;
                let mut session_profile: Option<(String, Settings)> = None;
                while let Ok(command) = commands.recv() {
                    if worker_stopping.load(Ordering::SeqCst) {
                        break;
                    }
                    if matches!(command, Command::Shutdown) {
                        break;
                    }
                    let invocation_context=gennie_mcp::CallContext::default().with_shutdown(worker_stopping.clone());
                    let _invocation_guard=match channels::enter(&invocation_gate,&invocation_context) {
                        Ok(guard)=>guard,
                        Err(_)=> { worker_pending.store(false,Ordering::SeqCst); break; }
                    };
                    if let Command::SaveSettings(next) = command {
                        let result = settings::save(&db, &next);
                        match result {
                            Ok(next) => {
                                *worker_settings
                                    .lock()
                                    .expect("Ajustes de conversación inválidos") = next.clone();
                                session = None;
                                worker_process.kill();
                                let _ = event_sender.send(Event::Disconnected(
                                    "Ajustes guardados; se conectará al hablar".into(),
                                ));
                                let _ = event_sender.send(Event::SettingsSaved(next));
                            }
                            Err(error) => {
                                let _ =
                                    event_sender.send(Event::SettingsSaveFailed(error.to_string()));
                            }
                        }
                        worker_pending.store(false, Ordering::SeqCst);
                        continue;
                    }
                    if let Command::SaveEmployee(profile, avatar, reply) = command {
                        let bot = profile.id == employees::Role::Bot.id();
                        let result = employees::save_with_avatar(&db, &profile, avatar.as_deref());
                        if result.is_ok() && bot {
                            // La fila confirmada ya está validada; no volver a leer después del commit.
                            let next = profile.settings();
                            *worker_settings
                                .lock()
                                .expect("Ajustes de conversación inválidos") = next.clone();
                            session = None;
                            worker_process.kill();
                            let _ = event_sender.send(Event::Disconnected(
                                "Ajustes guardados; se conectará al hablar".into(),
                            ));
                            let _ = event_sender.send(Event::SettingsSaved(next));
                        }
                        worker_pending.store(false, Ordering::SeqCst);
                        let _ = reply.send(result.map_err(|e| e.to_string()));
                        continue;
                    }
                    let assistant = match &command {
                        Command::Speak(_, _, _, _, assistant) | Command::NewChat(assistant) => assistant.as_deref(),
                        _ => None,
                    }.unwrap_or(employees::Role::Bot.id()).to_owned();
                    if session_profile.as_ref().is_some_and(|(id, _)| *id != assistant) {
                        session = None;
                        worker_process.kill();
                        session_profile = None;
                    }
                    let ticket = match &command {
                        Command::Speak(_, _, ticket, _, _) => Some(ticket.clone()),
                        _ => None,
                    };
                    let trace = match &command {
                        Command::Speak(..) => Some(traces.start(&assistant, "Conversación")),
                        Command::Live(_) => Some(traces.start(&assistant, "Conversación en vivo")),
                        _ => None,
                    };
                    if let Some(trace) = &trace {
                        trace.event("Asistente", "Preparando la sesión");
                    }
                    let emit_connection = |connecting: bool| {
                        let event = if let Some(ticket) = &ticket {
                            Event::Speech {
                                id: ticket.id.clone(),
                                event: if connecting {
                                    SpeechEvent::Connecting
                                } else {
                                    SpeechEvent::Connected
                                },
                            }
                        } else if connecting {
                            Event::Connecting
                        } else {
                            Event::Connected
                        };
                        let _ = event_sender.send(event);
                    };
                    let current = worker_settings
                        .lock()
                        .expect("Ajustes de conversación inválidos")
                        .clone();
                    let result = (|| -> Result<Option<Event>> {
                        if let Some(ticket) = &ticket {
                            ticket.context.check()?;
                        }
                        let current = if assistant == employees::Role::Bot.id() {
                            current
                        } else {
                            let profile = employees::load_by_id(&db, &assistant)?;
                            if profile.role != employees::Role::Bot.as_str() {
                                return Err("El empleado ya no es un asistente".into());
                            }
                            employees::runtime_settings_by_id(&db, &assistant)?
                        };
                        if matches!(&command, Command::NewChat(_)) {
                            let empty = if assistant == employees::Role::Bot.id() {
                                reuse_empty_chat(&db, journal.as_deref())?
                            } else {
                                let journal = journal.as_deref().ok_or("Diario de chat ausente")?;
                                match journal.active_thread(&assistant)? {
                                    Some(thread) => journal.is_empty("codex", &thread)?,
                                    None => false,
                                }
                            };
                            if empty {
                                return Ok(Some(Event::NewChatReady));
                            }
                        }
                        let profile = (assistant.clone(), current.clone());
                        if session_profile.as_ref() != Some(&profile) {
                            session = None;
                            worker_process.kill();
                            session_profile = Some(profile);
                        }
                        if session.is_none() {
                            emit_connection(true);
                            if let Some(trace) = &trace {
                                trace.event("Modelo", "Abriendo la sesión del proveedor");
                            }
                            let scripted = {
                                #[cfg(test)]
                                {
                                    test_connector
                                        .as_ref()
                                        .map(|connect| connect(worker_process.clone()))
                                        .transpose()?
                                }
                                #[cfg(not(test))]
                                {
                                    None::<codex::Session>
                                }
                            };
                            session = Some(if let Some(scripted) = scripted {
                                scripted
                            } else {
                                codex::Session::connect_recorded_for_turn(
                                    &db,
                                    worker_process.clone(),
                                    &current,
                                    (&assistant, matches!(&command, Command::NewChat(_))),
                                    journal.clone(),
                                    tools.clone(),
                                    ticket.clone(),
                                )?
                            });
                            emit_connection(false);
                            if matches!(&command, Command::NewChat(_)) {
                                return Ok(Some(Event::NewChatReady));
                            }
                        }
                        if let Some(trace) = &trace {
                            trace.event("Modelo", "Procesando la solicitud");
                        }
                        session.as_mut().expect("sesión creada").set_trace(trace.as_ref().map(|trace| trace.writer()));
                        match command {
                            Command::Live(transport) => {
                                *invocation.lock().map_err(|_| "Contexto inválido")? = Some(session.as_ref().expect("sesión creada").thread_id().to_owned());
                                let active = session.as_mut().expect("sesión creada");
                                let result = transport(
                                    &worker_live_stop,
                                    &mut |text| { let _ = event_sender.send(Event::LiveStatus(text.into())); },
                                    &mut |offer, peer, status| active.live_with_peer(offer, &worker_live_stop, false, peer, status),
                                );
                                session = None;
                                worker_process.kill();
                                let _ = event_sender.send(Event::LiveStatus("GPT Live cerrado".into()));
                                result?;
                                Ok(None)
                            }
                            Command::Speak(text, reply_to, ticket, spoken_style, _) => {
                                let mut inline = spoken::InlineVoice::default();
                                let mut last_unadapted = None;
                                session
                                    .as_mut()
                                    .expect("sesión creada")
                                    .bind_turn(Some(ticket.clone()));
                                *invocation
                                    .lock()
                                    .map_err(|_| "Contexto de turno inválido")? = Some(
                                    session
                                        .as_ref()
                                        .expect("sesión creada")
                                        .thread_id()
                                        .to_owned(),
                                );
                                session
                                    .as_mut()
                                    .expect("sesión creada")
                                    .speak_stream_reply_with_deferred_title(&text, reply_to, spoken_style.is_some(), |event| {
                                        let event = match event {
                                            codex::StreamEvent::UserSaved(text) => {
                                                SpeechEvent::UserSaved(text)
                                            }
                                            codex::StreamEvent::Delta(text) => {
                                                if spoken_style.is_some() {
                                                    inline.saw_delta = true;
                                                    let (written, chunks) = inline.push(&text, false);
                                                    for text in chunks { let _ = event_sender.send(Event::Speech { id: ticket.id.clone(), event: SpeechEvent::Spoken { text, adapted: true } }); }
                                                    if written.is_empty() { return; }
                                                    SpeechEvent::Delta(written)
                                                } else { SpeechEvent::Delta(text) }
                                            }
                                            codex::StreamEvent::Completed(text) => {
                                                if spoken_style.is_some() {
                                                    let (written_delta, chunks) = if inline.saw_delta { inline.push("", true) } else { inline.push(&text, true) };
                                                    if !written_delta.is_empty() { let _ = event_sender.send(Event::Speech { id: ticket.id.clone(), event: SpeechEvent::Delta(written_delta) }); }
                                                    for text in chunks { let _ = event_sender.send(Event::Speech { id: ticket.id.clone(), event: SpeechEvent::Spoken { text, adapted: true } }); }
                                                    let written = spoken::visible(&text).to_owned();
                                                    if written.trim().is_empty() {
                                                        let _ = event_sender.send(Event::Speech { id: ticket.id.clone(), event: SpeechEvent::HistoryWarning("El modelo no entregó la respuesta escrita".into()) });
                                                    }
                                                    if !inline.had_voice && !written.trim().is_empty() {
                                                        let _ = event_sender.send(Event::Speech { id: ticket.id.clone(), event: SpeechEvent::Spoken { text: written.clone(), adapted: false } });
                                                        last_unadapted = Some(written.clone());
                                                    } else if inline.invalid_voice {
                                                        last_unadapted = None;
                                                        let _ = event_sender.send(Event::Speech { id: ticket.id.clone(), event: SpeechEvent::HistoryWarning("La versión hablada quedó incompleta por formato no válido".into()) });
                                                    } else {
                                                        last_unadapted = None;
                                                    }
                                                    inline = spoken::InlineVoice::default();
                                                    SpeechEvent::Complete(written)
                                                } else { SpeechEvent::Complete(text) }
                                            }
                                            codex::StreamEvent::Interrupted {
                                                text,
                                                saved,
                                                reason,
                                            } => SpeechEvent::Interrupted {
                                                text,
                                                saved,
                                                reason,
                                            },
                                            codex::StreamEvent::PersistenceWarning(text) => {
                                                SpeechEvent::HistoryWarning(text)
                                            }
                                            codex::StreamEvent::VoiceDebug { message_id, text } => SpeechEvent::VoiceDebug { message_id, text },
                                        };
                                        let _ = event_sender.send(Event::Speech {
                                            id: ticket.id.clone(),
                                            event,
                                        });
                                    })?;
                                if !ticket.context.is_cancelled() && last_unadapted.is_some() {
                                    let _ = event_sender.send(Event::Speech { id: ticket.id.clone(), event: SpeechEvent::HistoryWarning("No se pudo preparar la versión hablada; se usará la respuesta original".into()) });
                                }
                                if spoken_style.is_some() && !ticket.context.is_cancelled() {
                                    session.as_mut().expect("sesión creada").finish_optional_title()?;
                                }
                                Ok(None)
                            }
                            Command::NewChat(_) => {
                                session.as_mut().expect("sesión creada").new_chat_for(&db, &assistant)?;
                                Ok(Some(Event::NewChatReady))
                            }
                            Command::Connect
                            | Command::Shutdown
                            | Command::SaveSettings(_)
                            | Command::SaveEmployee(..) => Ok(None),
                        }
                    })();
                    let finished_origin = invocation.lock().ok().and_then(|mut origin| origin.take());
                    if let (Some(origin), Some(callback)) = (finished_origin, &invocation_finished)
                        && callback(&origin).is_err()
                    {
                        let _ = event_sender.send(Event::HistoryWarning("No se pudo cerrar la sesión de trabajo del navegador; comprueba si hay una acción o descarga pendiente.".into()));
                    }
                    if let Some(trace) = trace {
                        use employees::traces::Status;
                        let (status, message) = if ticket.as_ref().is_some_and(|ticket| ticket.context.is_cancelled()) {
                            (Status::Interrupted, "La conversación se interrumpió")
                        } else if result.is_err() {
                            (Status::Failed, "La conversación falló")
                        } else {
                            (Status::Completed, "Conversación completada")
                        };
                        trace.finish(status, message);
                    }
                    if let Some(session) = &mut session {
                        session.set_trace(None);
                    }
                    if let Some(ticket) = ticket {
                        let cancelled = ticket.context.is_cancelled();
                        let mut error = result.err().map(|e| e.to_string());
                        let mut error_recorded = false;
                        if !cancelled && let Some(message) = &mut error && let Some(current) = &session {
                            match current.record_error(message) {
                                Ok(()) => error_recorded = journal.is_some(),
                                Err(save_error) => *message = format!("{message}. No se pudo guardar en el historial: {save_error}"),
                            }
                        }
                        if cancelled || error.is_some() {
                            session = None;
                            worker_process.kill();
                        } else if let Some(current) = &mut session {
                            current.bind_turn(None);
                        }
                        worker_turns.finish(&ticket.id);
                        worker_pending.store(false, Ordering::SeqCst);
                        let _ = event_sender.send(Event::Speech {
                            id: ticket.id.clone(),
                            event: SpeechEvent::Finished {
                                cancelled,
                                error: if cancelled { None } else { error },
                                error_recorded,
                            },
                        });
                        continue;
                    }
                    match result {
                        Ok(Some(event)) => {
                            let _ = event_sender.send(event);
                        }
                        Ok(None) => {}
                        Err(error) => {
                            let mut message = error.to_string();
                            if let Some(current) = &session
                                && let Err(save_error) = current.record_error(&message)
                            {
                                message = format!(
                                    "{message}. No se pudo guardar en el historial: {save_error}"
                                );
                            }
                            session = None;
                            worker_process.kill();
                            let _ = event_sender.send(Event::Disconnected(message.clone()));
                            let _ = event_sender.send(Event::Failed(message));
                        }
                    }
                    worker_pending.store(false, Ordering::SeqCst);
                }
                worker_process.kill();
            })?;
        *guard = Some(Worker {
            sender,
            events,
            pending,
            stopping,
            process,
            live_stop,
            turns,
            handle,
            delegations,
            settings,
        });
        Ok(())
    }
    fn stop_conversation(&self, _state: &AppState) -> Result<()> {
        let mut guard = self
            .worker
            .lock()
            .map_err(|_| "Worker de conversación inválido")?;
        if let Some(mut worker) = guard.take() {
            let gate = worker.delegations.close_ingress();
            worker.stopping.store(true, Ordering::SeqCst);
            worker.live_stop.store(true, Ordering::Release);
            let _ = worker.sender.try_send(Command::Shutdown);
            worker.turns.cancel_current();
            worker.process.cancel();
            drop(worker.sender);
            let conversation = worker
                .handle
                .join()
                .map_err(|_| "Worker de conversación terminó inesperadamente");
            let deliveries = worker.delegations.stop();
            gate?;
            conversation?;
            deliveries?;
        }
        Ok(())
    }
}
impl LlmModule {
    pub fn controller(&self) -> Result<Controller> {
        let guard = self
            .worker
            .lock()
            .map_err(|_| "Worker de conversación inválido")?;
        let worker = guard.as_ref().ok_or("Conversación no iniciada")?;
        Ok(Controller {
            live_stop: worker.live_stop.clone(),
            delegations: worker.delegations.receiver.clone(),
            sender: worker.sender.clone(),
            events: worker.events.clone(),
            pending: worker.pending.clone(),
            settings: worker.settings.clone(),
            turns: worker.turns.clone(),
        })
    }
}
impl Controller {
    pub fn start_live(&self, transport: RealtimeTransport) -> Result<()> {
        if self.is_pending() {
            return Err("Gennie está ocupado".into());
        }
        self.live_stop.store(false, Ordering::Release);
        self.submit(Command::Live(transport))
    }
    pub fn stop_live(&self) {
        self.live_stop.store(true, Ordering::Release);
    }
    pub fn delegations(&self) -> delegation::Receiver {
        self.delegations.clone()
    }
    fn submit(&self, command: Command) -> Result<()> {
        if self.pending.swap(true, Ordering::SeqCst) {
            return Err("Gennie aún está respondiendo".into());
        }
        if self.sender.try_send(command).is_err() {
            self.pending.store(false, Ordering::SeqCst);
            return Err("No se pudo enviar el mensaje".into());
        }
        Ok(())
    }
    pub fn connect(&self) -> Result<()> {
        self.submit(Command::Connect)
    }
    pub fn new_chat(&self) -> Result<()> {
        self.submit(Command::NewChat(None))
    }
    pub fn new_chat_for(&self, assistant: String) -> Result<()> {
        self.submit(Command::NewChat(Some(assistant)))
    }
    pub fn settings(&self) -> Settings {
        self.settings
            .lock()
            .expect("Ajustes de conversación inválidos")
            .clone()
    }
    pub fn save_settings(&self, next: Settings) -> Result<()> {
        next.validate()?;
        self.submit(Command::SaveSettings(next))
    }
    /// Commit corto en el worker serial; nunca espera red ni consume inferencia.
    pub fn save_employee(
        &self,
        profile: employees::Profile,
        avatar: Option<Vec<u8>>,
    ) -> Result<employees::Profile> {
        profile.validate()?;
        let (reply, result) = mpsc::channel();
        self.submit(Command::SaveEmployee(profile, avatar, reply))?;
        result
            .recv()
            .map_err(|_| "El worker terminó antes de confirmar el empleado")?
            .map_err(Into::into)
    }
    pub fn speak(&self, text: &str) -> Result<()> {
        if text.trim().is_empty() || text.chars().count() > 1200 {
            return Err("Mensaje vacío o demasiado largo".into());
        }
        self.speak_turn(text, None).map(|_| ())
    }
    pub fn speak_reply(&self, text: &str, reply_to: i64) -> Result<()> {
        if text.trim().is_empty() || text.chars().count() > 1200 || reply_to <= 0 {
            return Err("Mensaje o referencia de respuesta inválidos".into());
        }
        self.speak_turn(text, Some(reply_to)).map(|_| ())
    }
    pub fn speak_turn(&self, text: &str, reply_to: Option<i64>) -> Result<String> {
        self.speak_turn_for_voice(text, reply_to, None)
    }
    pub fn speak_turn_for_voice(
        &self,
        text: &str,
        reply_to: Option<i64>,
        spoken_style: Option<bool>,
    ) -> Result<String> {
        self.speak_for_assistant(None, text, reply_to, spoken_style)
    }
    pub fn speak_for_assistant(
        &self,
        assistant: Option<String>,
        text: &str,
        reply_to: Option<i64>,
        spoken_style: Option<bool>,
    ) -> Result<String> {
        if text.trim().is_empty()
            || text.chars().count() > 1200
            || reply_to.is_some_and(|id| id <= 0)
        {
            return Err("Mensaje o referencia de respuesta inválidos".into());
        }
        if self.pending.swap(true, Ordering::SeqCst) {
            return Err("Gennie aún está respondiendo".into());
        }
        let ticket = match self.turns.begin() {
            Ok(t) => t,
            Err(e) => {
                self.pending.store(false, Ordering::SeqCst);
                return Err(e);
            }
        };
        let id = ticket.id.clone();
        let command = Command::Speak(text.into(), reply_to, ticket, spoken_style, assistant);
        if self.sender.try_send(command).is_err() {
            self.turns.finish(&id);
            self.pending.store(false, Ordering::SeqCst);
            return Err("No se pudo enviar el mensaje".into());
        }
        Ok(id)
    }
    pub fn turn_progress(&self) -> Option<TurnProgress> {
        self.turns.progress()
    }
    pub fn cancel_turn(&self, id: &str) -> Result<bool> {
        self.turns.cancel(id)
    }
    pub fn is_pending(&self) -> bool {
        self.pending.load(Ordering::SeqCst)
    }
    pub fn poll(&self) -> Vec<Event> {
        let Ok(events) = self.events.lock() else {
            return vec![Event::Failed(
                "Eventos de conversación no disponibles".into(),
            )];
        };
        events.try_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codex::{load_thread, save_thread};
    use gennie_config::Config;
    use gennie_core::Shutdown;
    use gennie_db::Database;
    use std::{path::PathBuf, sync::Arc};

    struct EmptyJournal;
    impl ConversationJournal for EmptyJournal {
        fn activate(
            &self,
            _: &gennie_db::SqliteConnection,
            _: &str,
            _: &str,
            _: Option<&str>,
        ) -> Result<()> {
            unreachable!()
        }
        fn append(&self, _: &str, _: &str, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
        fn is_empty(&self, provider: &str, thread_id: &str) -> Result<bool> {
            assert_eq!(provider, "codex");
            assert_eq!(thread_id, "empty-thread");
            Ok(true)
        }
        fn committed(&self) {
            unreachable!()
        }
    }

    #[test]
    fn repeated_new_chat_reuses_persisted_empty_thread_without_connecting() {
        let module = LlmModule::default();
        let db = Database::memory().unwrap();
        db.migrate(module.name(), module.migrations()).unwrap();
        assert!(!reuse_empty_chat(&db, Some(&EmptyJournal)).unwrap());
        save_thread(&db, "empty-thread").unwrap();
        for _ in 0..10 {
            assert!(reuse_empty_chat(&db, Some(&EmptyJournal)).unwrap());
            assert_eq!(load_thread(&db).unwrap().as_deref(), Some("empty-thread"));
        }
        assert!(!reuse_empty_chat(&db, None).unwrap());
    }

    #[test]
    fn new_chat_worker_reuses_empty_thread_even_without_a_session() {
        let module = LlmModule::with_journal(Arc::new(EmptyJournal));
        let state = AppState {
            config: Arc::new(Config {
                database_path: PathBuf::from("unused.sqlite3"),
                db_busy_timeout_ms: 500,
            }),
            db: Database::memory().unwrap(),
            shutdown: Shutdown::default(),
        };
        state
            .db
            .migrate(module.name(), module.migrations())
            .unwrap();
        save_thread(&state.db, "empty-thread").unwrap();
        module.start(&state).unwrap();
        let controller = module.controller().unwrap();
        // La cola real procesa cada pulsación: ninguna debe intentar conectar.
        let sender = module
            .worker
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .sender
            .clone();
        for _ in 0..10 {
            sender.send(Command::NewChat(None)).unwrap();
            let event = controller
                .events
                .lock()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(1))
                .unwrap();
            assert!(matches!(event, Event::NewChatReady));
            assert_eq!(
                load_thread(&state.db).unwrap().as_deref(),
                Some("empty-thread")
            );
        }
        module.stop(&state).unwrap();
    }

    #[test]
    fn stop_wakes_idle_worker_while_controller_is_still_held() {
        let module = LlmModule::default();
        let state = AppState {
            config: Arc::new(Config {
                database_path: PathBuf::from("unused.sqlite3"),
                db_busy_timeout_ms: 500,
            }),
            db: Database::memory().unwrap(),
            shutdown: Shutdown::default(),
        };
        state
            .db
            .migrate(module.name(), module.migrations())
            .unwrap();
        module.start(&state).unwrap();
        let _controller = module.controller().unwrap();
        module.stop(&state).unwrap();
        module.stop(&state).unwrap();
    }

    #[test]
    fn conversation_id_is_reused_after_reopening_database_handle() {
        let path = std::env::temp_dir().join(format!(
            "gennie-llm-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let db = Database::open(&path, 500).unwrap();
        let module = LlmModule::default();
        db.migrate(module.name(), module.migrations()).unwrap();
        assert_eq!(load_thread(&db).unwrap(), None);
        save_thread(&db, "thread-one").unwrap();
        db.close().unwrap();
        let reopened = Database::open(&path, 500).unwrap();
        assert_eq!(
            load_thread(&reopened).unwrap().as_deref(),
            Some("thread-one")
        );
        save_thread(&reopened, "thread-two").unwrap();
        assert_eq!(
            load_thread(&reopened).unwrap().as_deref(),
            Some("thread-two")
        );
        reopened.close().unwrap();
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn settings_are_saved_and_reloaded_without_changing_thread() {
        let db = Database::memory().unwrap();
        let module = LlmModule::default();
        db.migrate(module.name(), module.migrations()).unwrap();
        save_thread(&db, "saved-thread").unwrap();
        let baseline = settings::load(&db).unwrap();
        assert!(!baseline.personality.is_empty());
        assert!(!baseline.instructions.is_empty());
        assert_eq!(
            Settings {
                personality: String::new(),
                instructions: String::new(),
                ..baseline.clone()
            },
            Settings::default()
        );
        let next = Settings {
            read_files: true,
            write_files: false,
            run_commands: false,
            local_actions: false,
            model: "gpt-6-astra".into(),
            effort: "high".into(),
            ..baseline
        };
        settings::save(&db, &next).unwrap();
        assert_eq!(settings::load(&db).unwrap(), next);
        assert_eq!(load_thread(&db).unwrap().as_deref(), Some("saved-thread"));
    }
    #[test]
    fn legacy_memories_are_removed_without_losing_the_conversation() {
        let path = std::env::temp_dir().join(format!(
            "gennie-llm-remove-memory-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let module = LlmModule::default();
        let db = Database::open(&path, 500).unwrap();
        db.migrate(module.name(), &module.migrations()[..3])
            .unwrap();
        save_thread(&db, "saved-thread").unwrap();
        db.with_connection(|connection| {
            connection.execute(
                "INSERT INTO llm_memory(text,source) VALUES(?1,?2)",
                ["Dato antiguo", "Chat"],
            )?;
            Ok(())
        })
        .unwrap();

        db.migrate(module.name(), module.migrations()).unwrap();
        assert_eq!(load_thread(&db).unwrap().as_deref(), Some("saved-thread"));
        let migrated = settings::load(&db).unwrap();
        assert!(migrated.instructions.contains("Eres Gennie"));
        assert_eq!(
            Settings {
                personality: String::new(),
                instructions: String::new(),
                ..migrated
            },
            Settings::default()
        );
        db.with_connection(|connection| {
            let count: i64 = connection.query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='llm_memory'",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(count, 0);
            Ok(())
        })
        .unwrap();
        db.close().unwrap();

        let reopened = Database::open(&path, 500).unwrap();
        reopened
            .migrate(module.name(), module.migrations())
            .unwrap();
        assert_eq!(
            load_thread(&reopened).unwrap().as_deref(),
            Some("saved-thread")
        );
        reopened.close().unwrap();
        let _ = std::fs::remove_file(path);
    }
    #[test]
    fn legacy_codex_thread_survives_llm_migration() {
        let db = Database::memory().unwrap();
        db.migrate(
            "codex",
            &[Migration {
                version: 1,
                sql: "CREATE TABLE codex_conversation (id INTEGER PRIMARY KEY CHECK (id = 1), thread_id TEXT NOT NULL CHECK (length(thread_id) > 0), updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')));",
            }],
        )
        .unwrap();
        save_thread(&db, "existing-thread").unwrap();
        let module = LlmModule::default();
        db.migrate(module.name(), module.migrations()).unwrap();
        assert_eq!(
            load_thread(&db).unwrap().as_deref(),
            Some("existing-thread")
        );
    }
    #[test]
    #[ignore = "consume un turno real de la suscripción ChatGPT mediante Codex CLI"]
    fn real_app_server_reuses_one_thread_for_two_messages() {
        let db = Database::memory().unwrap();
        let module = LlmModule::default();
        db.migrate(module.name(), module.migrations()).unwrap();
        let cwd = std::env::temp_dir().join(format!("gennie-llm-probe-{}", std::process::id()));
        std::fs::create_dir_all(&cwd).unwrap();
        let mut session = codex::Session::connect_in(
            &db,
            codex::ProcessHandle::default(),
            cwd.clone(),
            &Settings::default(),
        )
        .unwrap();
        let thread = load_thread(&db).unwrap().unwrap();
        assert!(
            !session
                .speak("Di hola en una frase breve.")
                .unwrap()
                .is_empty()
        );
        assert!(
            !session
                .speak("Responde de nuevo en una frase breve.")
                .unwrap()
                .is_empty()
        );
        assert_eq!(load_thread(&db).unwrap().unwrap(), thread);
        drop(session);
        let resumed = codex::Session::connect_in(
            &db,
            codex::ProcessHandle::default(),
            cwd.clone(),
            &Settings::default(),
        )
        .unwrap();
        assert_eq!(load_thread(&db).unwrap().unwrap(), thread);
        drop(resumed);
        let _ = std::fs::remove_dir_all(cwd);
    }

    #[test]
    #[ignore = "consume una búsqueda web real de la suscripción ChatGPT mediante Codex CLI"]
    fn real_app_server_accepts_web_search_request() {
        let db = Database::memory().unwrap();
        let module = LlmModule::default();
        db.migrate(module.name(), module.migrations()).unwrap();
        let base = std::env::temp_dir().join(format!(
            "gennie-llm-web-probe-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut session = codex::Session::connect_in(
            &db,
            codex::ProcessHandle::default(),
            base.clone(),
            &Settings::default(),
        )
        .unwrap();
        let reply = session
            .speak("Busca en Internet cuál es el ave viva más grande por peso y altura y cita una fuente.")
            .unwrap();
        assert!(!reply.trim().is_empty());
        drop(session);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    #[ignore = "Usa el Codex instalado y la sesión ChatGPT; no envía turnos ni usa inferencia"]
    fn real_empty_new_chat_survives_provider_restart() {
        let db = Database::memory().unwrap();
        let module = LlmModule::default();
        db.migrate(module.name(), module.migrations()).unwrap();
        let base = std::env::temp_dir().join(format!(
            "gennie-empty-restart-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let result = (|| -> Result<()> {
            let session = codex::Session::connect_new_in(
                &db,
                codex::ProcessHandle::default(),
                base.clone(),
                &Settings::default(),
            )?;
            let expected = session.thread_id().to_owned();
            drop(session);
            let mut resumed = codex::Session::connect_in(
                &db,
                codex::ProcessHandle::default(),
                base.clone(),
                &Settings::default(),
            )?;
            assert_eq!(resumed.thread_id(), expected);
            resumed.new_chat(&db)?;
            let next = resumed.thread_id().to_owned();
            assert_ne!(next, expected);
            drop(resumed);
            let reopened = codex::Session::connect_in(
                &db,
                codex::ProcessHandle::default(),
                base.clone(),
                &Settings::default(),
            )?;
            assert_eq!(reopened.thread_id(), next);
            Ok(())
        })();
        let _ = std::fs::remove_dir_all(base);
        db.close().unwrap();
        result.unwrap();
    }

    #[test]
    #[ignore = "crea dos hilos temporales y consume un turno real de la suscripción ChatGPT"]
    fn real_app_server_new_chat_persists_and_resumes() {
        let db = Database::memory().unwrap();
        let module = LlmModule::default();
        db.migrate(module.name(), module.migrations()).unwrap();
        save_thread(&db, "missing-legacy-thread").unwrap();
        let base = std::env::temp_dir().join(format!(
            "gennie-llm-new-chat-probe-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut session = codex::Session::connect_new_in(
            &db,
            codex::ProcessHandle::default(),
            base.clone(),
            &Settings::default(),
        )
        .unwrap();
        let previous = load_thread(&db).unwrap().unwrap();
        assert_ne!(previous, "missing-legacy-thread");
        session.new_chat(&db).unwrap();
        let current = load_thread(&db).unwrap().unwrap();
        assert_ne!(current, previous);
        assert!(!session.speak("Di hola brevemente.").unwrap().is_empty());
        assert_eq!(load_thread(&db).unwrap().unwrap(), current);
        drop(session);
        let resumed = codex::Session::connect_in(
            &db,
            codex::ProcessHandle::default(),
            base.clone(),
            &Settings::default(),
        )
        .unwrap();
        assert_eq!(load_thread(&db).unwrap().unwrap(), current);
        drop(resumed);
        let _ = std::fs::remove_dir_all(base);
    }
}

#[cfg(test)]
mod reply_input_tests {
    use super::*;
    #[test]
    fn realtime_request_reserves_the_worker_and_blocks_concurrent_speech() {
        let (sender, commands) = mpsc::sync_channel(4);
        let (_, events) = mpsc::channel();
        let controller = Controller {
            live_stop: Arc::new(AtomicBool::new(false)),
            delegations: delegation::Receiver::new(gennie_db::Database::memory().unwrap(), None).0,
            sender,
            events: Arc::new(Mutex::new(events)),
            pending: Arc::new(AtomicBool::new(false)),
            turns: turn::Control::new(Default::default()),
            settings: Arc::new(Mutex::new(Settings::default())),
        };
        controller.start_live(Box::new(|_, _, _| Ok(()))).unwrap();
        assert!(controller.speak("Hola").is_err());
        match commands.recv().unwrap() {
            Command::Live(transport) => transport(
                &AtomicBool::new(false),
                &mut |_| {},
                &mut |_, _, _| unreachable!(),
            )
            .unwrap(),
            _ => panic!("Se esperaba Live"),
        }
        controller.stop_live();
        assert!(controller.live_stop.load(Ordering::Acquire));
    }
    #[test]
    fn queue_preserves_literal_spaces_and_newlines_for_ordinary_and_quoted_inputs() {
        for quoted in [false, true] {
            let (sender, commands) = mpsc::sync_channel(4);
            let (_, events) = mpsc::channel();
            let controller = Controller {
                live_stop: Arc::new(AtomicBool::new(false)),
                delegations: delegation::Receiver::new(
                    gennie_db::Database::memory().unwrap(),
                    None,
                )
                .0,
                sender,
                events: Arc::new(Mutex::new(events)),
                pending: Arc::new(AtomicBool::new(false)),
                turns: turn::Control::new(Default::default()),
                settings: Arc::new(Mutex::new(Settings::default())),
            };
            let text = "  Texto literal\ncon salto  ";
            if quoted {
                controller.speak_reply(text, 42).unwrap();
            } else {
                controller.speak(text).unwrap();
            }
            match commands.recv().unwrap() {
                Command::Speak(saved, source, _, _, _) => {
                    assert_eq!(saved, text);
                    assert_eq!(source, if quoted { Some(42) } else { None });
                }
                _ => panic!("Se esperaba una entrada de conversación"),
            }
        }
    }
}
