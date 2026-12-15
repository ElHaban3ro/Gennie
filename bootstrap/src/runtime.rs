//! Un único coordinador posee los controladores y los detiene antes de cerrar SQLite.
use crate::{api::*, registry, startup};
use gennie_core::{AppModule, AppState, Result, Shutdown};
use gennie_db::Database;
use gennie_presence::{PresenceModule, assistants, history};
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        mpsc::{self, Sender, SyncSender},
    },
    thread::JoinHandle,
    time::Duration,
};

type Reply = Sender<std::result::Result<Snapshot, String>>;
pub(crate) enum Operation {
    StopResponse(String),
    TelegramAccess(i64, i64, TelegramAccess),
    TelegramProfile(i64, i64, Option<String>),
    Live(bool),
    Select(Option<String>),
    EmployeeRequest(String, Sender<std::result::Result<String, String>>),
    ProposalRequest(String, Sender<std::result::Result<String, String>>),
    RenameAssistant(String),
    SaveAssistantProfile(String, Option<Vec<u8>>),
    ReadAssistantAvatar(
        Option<String>,
        String,
        Sender<std::result::Result<Vec<u8>, String>>,
    ),
    SaveAssignment(Option<String>, Option<u32>, String, String),
    DeleteAssignment(String, u32),
    PrepareAssignmentPlugin(String, u32),
    Send(String),
    SendReply(String, String),
    NewChat,
    NewAssistantChat(String),
    SendToAssistant {
        assistant: String,
        session: Option<String>,
        text: String,
        quote: Option<String>,
    },
    Connect,
    OpenBrowser,
    BrowserDebug(
        BrowserDebugRequest,
        Sender<std::result::Result<serde_json::Value, String>>,
    ),
    Rename(String, String),
    Delete(String),
    DeleteAll,
    Assistant(AssistantSettings),
    General(GeneralSettings),
    Voice(VoiceSettings),
    Preview(VoiceSettings),
    Dictation(DictationSettings),
    Motion(bool),
    Model(LocalModel, bool),
    Memory(LocalModel, Sender<Option<u64>>),
    Prepare,
    Release,
    Authorize,
    Stop,
}
struct Handle {
    sender: SyncSender<(Operation, Reply)>,
    thread: JoinHandle<()>,
    db: Database,
    voice_relay: Option<Arc<gennie_telegram::live_relay::Relay>>,
}
static PLUGINS: Mutex<Option<gennie_plugins::Controller>> = Mutex::new(None);
static EXECUTIONS: Mutex<Option<gennie_assignments::execution::Controller>> = Mutex::new(None);
static HANDLE: Mutex<Option<Handle>> = Mutex::new(None);
static CURRENT: Mutex<Option<Arc<Snapshot>>> = Mutex::new(None);

pub(crate) fn start(
    env: String,
    helper: String,
    host_microphone: bool,
) -> std::result::Result<Snapshot, String> {
    let mut guard = HANDLE.lock().map_err(|_| "Estado del backend inválido")?;
    if guard.is_some() {
        return CURRENT
            .lock()
            .map_err(|_| "Estado inválido")?
            .as_deref()
            .cloned()
            .ok_or("El backend está iniciando".into());
    }
    let (sender, commands) = mpsc::sync_channel::<(Operation, Reply)>(16);
    let (ready_tx, ready) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("gennie-runtime".into())
        .spawn(move || {
            let mut backend = match Backend::open(&env, &helper, host_microphone) {
                Ok(b) => b,
                Err(e) => {
                    let _ = ready_tx.send(Err(e.to_string()));
                    return;
                }
            };
            if let Ok(mut slot) = PLUGINS.lock() {
                *slot = Some(backend.plugins.clone());
            }
            if let Ok(mut slot) = EXECUTIONS.lock() {
                *slot = backend.execution_control.clone();
            }
            backend.publish();
            let _ = ready_tx.send(Ok((
                backend.snapshot.clone(),
                backend.state.db.clone(),
                backend.voice_relay.clone(),
            )));
            loop {
                match commands.recv_timeout(Duration::from_millis(25)) {
                    Ok((Operation::Stop, reply)) => {
                        let result = backend
                            .close()
                            .map(|()| backend.snapshot.clone())
                            .map_err(|e| e.to_string());
                        let _ = reply.send(result);
                        break;
                    }
                    Ok((Operation::Memory(model, reply), _)) => {
                        let _ = reply.send(backend.model_memory(model));
                    }
                    Ok((Operation::BrowserDebug(request, reply), _)) => {
                        let _ = reply.send(
                            browser_debug_response(&backend.browser, request)
                                .map_err(|error| error.to_string()),
                        );
                    }
                    Ok((Operation::EmployeeRequest(request, reply), _)) => {
                        let result = backend
                            .employee_request(&request)
                            .map_err(|e| e.to_string());
                        if result.is_ok() {
                            backend.publish();
                        }
                        let _ = reply.send(result);
                    }
                    Ok((Operation::ProposalRequest(request, reply), _)) => {
                        let result = backend
                            .proposal_request(&request)
                            .map_err(|e| e.to_string());
                        let _ = reply.send(result);
                    }
                    Ok((Operation::ReadAssistantAvatar(assistant, revision, reply), _)) => {
                        let result = revision
                            .parse::<i64>()
                            .map_err(|_| "Revisión de imagen inválida".into())
                            .and_then(|revision| {
                                gennie_employees::avatar::load(
                                    &backend.state.db,
                                    assistant
                                        .as_deref()
                                        .unwrap_or(assistants::DEFAULT_ASSISTANT_ID),
                                    revision,
                                )
                            });
                        let _ = reply.send(result.map_err(|error| error.to_string()));
                    }
                    Ok((operation, reply)) => {
                        if !matches!(&operation, Operation::StopResponse(_)) {
                            backend.snapshot.error = None;
                            backend.snapshot.error_recorded = false;
                            backend.snapshot.confirmation = None;
                        }
                        let scoped_chat = matches!(
                            operation,
                            Operation::NewAssistantChat(_) | Operation::SendToAssistant { .. }
                        );
                        let result = backend.apply(operation).and_then(|()| backend.refresh());
                        if let Err(e) = &result {
                            if scoped_chat {
                                backend.snapshot.error = Some(e.to_string());
                            } else {
                                backend.record_error(e.to_string(), false, false);
                            }
                        }
                        backend.publish();
                        let _ = reply.send(
                            result
                                .map(|()| backend.snapshot.clone())
                                .map_err(|e| e.to_string()),
                        );
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
                backend.tick();
            }
        })
        .map_err(|e| e.to_string())?;
    match ready
        .recv()
        .map_err(|_| "El backend terminó durante el arranque")?
    {
        Ok((snapshot, db, voice_relay)) => {
            *guard = Some(Handle {
                sender,
                thread,
                db,
                voice_relay,
            });
            Ok(snapshot)
        }
        Err(e) => {
            let _ = thread.join();
            Err(e)
        }
    }
}
pub(crate) fn request(op: Operation) -> std::result::Result<Snapshot, String> {
    let sender = HANDLE
        .lock()
        .map_err(|_| "Estado inválido")?
        .as_ref()
        .ok_or("El backend no está iniciado")?
        .sender
        .clone();
    let (reply, result) = mpsc::channel();
    sender
        .try_send((op, reply))
        .map_err(|_| "El backend está ocupado o se está cerrando")?;
    result.recv().map_err(|_| "El backend dejó de responder")?
}
pub(crate) fn web_auth() -> std::result::Result<gennie_auth::Auth, String> {
    let db = HANDLE
        .lock()
        .map_err(|_| "Estado inválido")?
        .as_ref()
        .ok_or("El backend no está iniciado")?
        .db
        .clone();
    gennie_auth::Auth::open(db).map_err(|error| error.to_string())
}

pub(crate) fn web_voice_relay()
-> std::result::Result<Option<Arc<gennie_telegram::live_relay::Relay>>, String> {
    Ok(HANDLE
        .lock()
        .map_err(|_| "Estado inválido")?
        .as_ref()
        .ok_or("El backend no está iniciado")?
        .voice_relay
        .clone())
}

pub(crate) fn read_chat_page(
    assistant: Option<String>,
    before: Option<ChatCursor>,
) -> std::result::Result<ChatPage, String> {
    let db = HANDLE
        .lock()
        .map_err(|_| "Estado inválido")?
        .as_ref()
        .ok_or("El backend no está iniciado")?
        .db
        .clone();
    match assistant.as_deref() {
        Some(id) => assistant_chat_page(&db, id, before),
        None => chat_page(&db, before),
    }
    .map_err(|error| error.to_string())
}

pub(crate) fn read_assistant_avatar(
    assistant: Option<String>,
    revision: String,
) -> std::result::Result<Vec<u8>, String> {
    let sender = HANDLE
        .lock()
        .map_err(|_| "Estado inválido")?
        .as_ref()
        .ok_or("El backend no está iniciado")?
        .sender
        .clone();
    let (reply, result) = mpsc::channel();
    let (unused, _) = mpsc::channel();
    sender
        .try_send((
            Operation::ReadAssistantAvatar(assistant, revision, reply),
            unused,
        ))
        .map_err(|_| "El backend está ocupado o se está cerrando")?;
    result.recv().map_err(|_| "El backend dejó de responder")?
}

fn message_interruption(value: gennie_llm::ReplyInterruption) -> MessageInterruption {
    match value {
        gennie_llm::ReplyInterruption::Cancelled => MessageInterruption::Cancelled,
        gennie_llm::ReplyInterruption::Failed => MessageInterruption::Failed,
    }
}

fn chat_page(db: &Database, before: Option<ChatCursor>) -> Result<ChatPage> {
    assistant_chat_page(db, assistants::DEFAULT_ASSISTANT_ID, before)
}

fn assistant_employee(db: &Database, id: &str) -> Result<gennie_employees::Profile> {
    let profile = gennie_employees::load_by_id(db, id)?;
    if profile.role != gennie_employees::Role::Bot.as_str() {
        return Err("El empleado no tiene el rol de asistente".into());
    }
    Ok(profile)
}

fn assistant_chat_page(
    db: &Database,
    assistant: &str,
    before: Option<ChatCursor>,
) -> Result<ChatPage> {
    assistant_employee(db, assistant)?;
    let cursor = before
        .map(|value| -> Result<assistants::Cursor> {
            Ok(assistants::Cursor {
                message_id: value.message_id.parse()?,
                created_at: value.created_at,
            })
        })
        .transpose()?;
    let page = assistants::page_for_employee(db, assistant, cursor.as_ref(), 60, 24_000)?;
    Ok(ChatPage {
        messages: page
            .messages
            .into_iter()
            .map(|entry| ChatEntry {
                id: entry.id.to_string(),
                execution: entry.execution.map(|e| ExecutionCall {
                    state: e.state,
                    assignment_id: e.assignment_id.to_string(),
                    instance_id: e.instance_id,
                    policy_id: e.policy_id,
                    policy_revision: e.policy_revision,
                    run_id: e.run_id.to_string(),
                    novelty: e.novelty,
                }),
                delegation: entry.delegation.map(|d| DelegationCall {
                    job_id: d.job_id.to_string(),
                    source_sequence: d.source_sequence.to_string(),
                    plugin_id: d.plugin_id,
                }),
                tools: entry
                    .tools
                    .into_iter()
                    .map(|record| {
                        let usage = record.usage;
                        ToolCall {
                            call_id: usage.call_id,
                            server: usage.server,
                            tool: usage.tool,
                            plugin_id: usage.plugin_id,
                            function_name: usage.function_name,
                            display_name: usage.display_name,
                            operation: usage.operation,
                            outcome: match usage.outcome {
                                gennie_llm::ToolOutcome::Running => ToolCallOutcome::Running,
                                gennie_llm::ToolOutcome::Completed => ToolCallOutcome::Completed,
                                gennie_llm::ToolOutcome::Failed => ToolCallOutcome::Failed,
                                gennie_llm::ToolOutcome::Unknown => ToolCallOutcome::Unknown,
                            },
                            detail: usage.detail,
                            created_at: record.created_at,
                            updated_at: record.updated_at,
                        }
                    })
                    .collect(),
                conversation_id: entry.conversation_id.to_string(),
                session_started_at: entry.session_started_at,
                starts_session: entry.starts_session,
                external_channel: entry.external_channel,
                quote: entry.quote.map(|q| ReplyQuote {
                    source_message_id: q.source_message_id.map(|id| id.to_string()),
                    speaker: q.speaker,
                    text: q.text,
                    created_at: q.created_at,
                    truncated: q.truncated,
                }),
                message: Message {
                    speaker: entry.speaker,
                    text: entry.text,
                    created_at: entry.created_at,
                    interruption: entry.interruption.map(message_interruption),
                },
            })
            .collect(),
        before: page.before.map(|cursor| ChatCursor {
            message_id: cursor.message_id.to_string(),
            created_at: cursor.created_at,
        }),
    })
}

pub(crate) fn proposal_request(request: String) -> std::result::Result<String, String> {
    if request.len() > 16 * 1024 {
        return Err("Petición de propuestas demasiado grande".into());
    }
    let sender = HANDLE
        .lock()
        .map_err(|_| "Estado inválido")?
        .as_ref()
        .ok_or("El backend no está iniciado")?
        .sender
        .clone();
    let (reply, result) = mpsc::channel();
    let (unused, _) = mpsc::channel();
    sender
        .try_send((Operation::ProposalRequest(request, reply), unused))
        .map_err(|_| "El backend está ocupado o se está cerrando")?;
    result
        .recv()
        .map_err(|_| "El backend dejó de responder".to_owned())?
}

pub(crate) fn employee_request(request: String) -> std::result::Result<String, String> {
    if request.len() > 64 * 1024 {
        return Err("Petición de empleados demasiado grande".into());
    }
    let sender = HANDLE
        .lock()
        .map_err(|_| "Estado inválido")?
        .as_ref()
        .ok_or("El backend no está iniciado")?
        .sender
        .clone();
    let (reply, result) = mpsc::channel();
    let (unused, _) = mpsc::channel();
    sender
        .try_send((Operation::EmployeeRequest(request, reply), unused))
        .map_err(|_| "El backend está ocupado o se está cerrando")?;
    result
        .recv()
        .map_err(|_| "El backend dejó de responder".to_string())?
}

pub(crate) fn browser_debug(
    request: BrowserDebugRequest,
) -> std::result::Result<serde_json::Value, String> {
    let sender = HANDLE
        .lock()
        .map_err(|_| "Estado inválido")?
        .as_ref()
        .ok_or("El backend no está iniciado")?
        .sender
        .clone();
    let (reply, result) = mpsc::channel();
    let (unused, _) = mpsc::channel();
    sender
        .try_send((Operation::BrowserDebug(request, reply), unused))
        .map_err(|_| "El backend está ocupado o se está cerrando")?;
    result
        .recv()
        .map_err(|_| "El backend dejó de responder".to_owned())?
}

fn browser_debug_response(
    browser: &gennie_browser::Controller,
    request: BrowserDebugRequest,
) -> Result<serde_json::Value> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use serde_json::json;
    Ok(match request {
        BrowserDebugRequest::Set { enabled } => {
            browser.set_debug_enabled(enabled)?;
            json!({"enabled":enabled})
        }
        BrowserDebugRequest::List {
            failures,
            plugin,
            job,
        } => {
            json!({"enabled":browser.debug_enabled()?,"steps":browser.local_debug_steps(failures, plugin.as_deref(), job)?})
        }
        BrowserDebugRequest::Image { id } => {
            json!({"image": STANDARD.encode(browser.debug_image(&id)?)})
        }
    })
}

pub(crate) fn model_memory(model: LocalModel) -> std::result::Result<Option<u64>, String> {
    let sender = HANDLE
        .lock()
        .map_err(|_| "Estado inválido")?
        .as_ref()
        .ok_or("El backend no está iniciado")?
        .sender
        .clone();
    let (reply, result) = mpsc::channel();
    let (unused, _) = mpsc::channel();
    sender
        .try_send((Operation::Memory(model, reply), unused))
        .map_err(|_| "El backend está ocupado o se está cerrando")?;
    result
        .recv()
        .map_err(|_| "El backend dejó de responder".into())
}
pub(crate) fn snapshot() -> std::result::Result<Arc<Snapshot>, String> {
    CURRENT
        .lock()
        .map_err(|_| "Estado inválido")?
        .clone()
        .ok_or_else(|| "El backend no está iniciado".into())
}
pub(crate) fn stop() -> std::result::Result<(), String> {
    let mut guard = HANDLE.lock().map_err(|_| "Estado inválido")?;
    if let Some(handle) = guard.take() {
        let (reply, result) = mpsc::channel();
        let sent = handle.sender.send((Operation::Stop, reply)).is_ok();
        let outcome = if sent {
            result
                .recv()
                .map_err(|_| "Cierre interrumpido".to_string())
                .and_then(|v| v.map(|_| ()))
        } else {
            Err("El backend terminó inesperadamente".into())
        };
        handle
            .thread
            .join()
            .map_err(|_| "El coordinador terminó inesperadamente")?;
        *PLUGINS.lock().map_err(|_| "Estado de plugins inválido")? = None;
        *EXECUTIONS
            .lock()
            .map_err(|_| "Estado de ejecuciones inválido")? = None;
        *CURRENT.lock().map_err(|_| "Estado inválido")? = None;
        outcome?;
    }
    Ok(())
}

pub(crate) fn execution_request(request: String) -> std::result::Result<String, String> {
    if request.len() > 128 * 1024 {
        return Err("Petición de ejecución demasiado grande".into());
    }
    let controller = EXECUTIONS
        .lock()
        .map_err(|_| "Estado de ejecuciones inválido")?
        .clone()
        .ok_or("El módulo de encargos está desactivado")?;
    let value = serde_json::from_str(&request).map_err(|_| "Petición JSON no válida")?;
    controller
        .request(value)
        .and_then(|v| Ok(serde_json::to_string(&v)?))
        .map_err(|e| e.to_string())
}

pub(crate) fn plugin_request(request: String) -> std::result::Result<String, String> {
    if request.len() > gennie_browser::routines::OUTPUT_LIMIT + 8 * 1024 {
        return Err("Petición de plugins demasiado grande".into());
    }
    let controller = PLUGINS
        .lock()
        .map_err(|_| "Estado de plugins inválido")?
        .clone()
        .ok_or("Backend de plugins no iniciado")?;
    let length = request.len();
    let request: serde_json::Value =
        serde_json::from_str(&request).map_err(|_| "Petición JSON no válida")?;
    if length > 128 * 1024 && request["action"] != "script_save" {
        return Err("Petición de plugins demasiado grande".into());
    }
    controller
        .request(request)
        .and_then(|result| Ok(serde_json::to_string(&result)?))
        .map_err(|error| error.to_string())
}
/// Enlaza el commit con la preparación técnica sin convertir un fallo posterior en fallo de guardado.
fn proposal_tools(
    assignments: gennie_assignments::Store,
    db: Database,
    invocation: Arc<std::sync::Mutex<Option<String>>>,
    guide: gennie_assignments::proposals::GuideEvaluator,
) -> Vec<gennie_mcp::Tool> {
    let origin_db = db.clone();
    let turn_db = db;
    let turn_invocation = invocation.clone();
    gennie_assignments::proposals::tools(
        assignments,
        Arc::new(move || {
            let thread = invocation
                .lock()
                .map_err(|_| "Contexto emisor inválido")?
                .clone()
                .ok_or("No hay un bot emisor")?;
            let id = history::conversation_for_thread(&origin_db, &thread)?;
            let origin = gennie_presence::delegation::origin(&origin_db, id)?
                .ok_or("La sesión ya no está disponible")?;
            Ok(gennie_assignments::proposals::Origin {
                conversation_id: id,
                epoch: origin.epoch,
            })
        }),
        guide,
        Arc::new(move || {
            let thread = turn_invocation
                .lock()
                .map_err(|_| "Contexto emisor inválido")?
                .clone()
                .ok_or("No hay una intervención del bot")?;
            let turn = history::user_turn_for_thread(&turn_db, &thread)?;
            Ok(gennie_assignments::proposals::BotTurn {
                origin: gennie_assignments::proposals::Origin {
                    conversation_id: turn.conversation_id,
                    epoch: turn.epoch,
                },
                message_id: turn.message_id,
                text: turn.text,
                truncated: turn.truncated,
                created_at: turn.created_at,
            })
        }),
    )
}

#[path = "boss_monitoring.rs"]
mod boss_monitoring;
struct PluginJournal {
    assignments: gennie_assignments::Store,
    executions: std::sync::Weak<Mutex<Option<gennie_assignments::execution::Controller>>>,
    db: Database,
    invocation: Arc<Mutex<Option<String>>>,
    llm: Arc<gennie_llm::LlmModule>,
}
impl gennie_plugins::BuildJournal for PluginJournal {
    fn start_monitoring(
        &self,
        plugins: &gennie_plugins::Controller,
        job: i64,
        origin: &gennie_llm::delegation::Origin,
    ) -> Result<bool> {
        let Some(slot) = self.executions.upgrade() else {
            return Ok(false);
        };
        let control = slot
            .lock()
            .map_err(|_| "Ejecutor inválido")?
            .clone()
            .ok_or("Ejecutor todavía no disponible")?;
        // No enviar detalles de errores internos o del sitio al chat.
        Ok(
            boss_monitoring::activate(&self.db, &self.assignments, plugins, control, job, origin)
                .unwrap_or(false),
        )
    }
    fn messages(
        &self,
        origin: &gennie_llm::delegation::Origin,
        job_id: i64,
        plugin_id: &str,
        legacy: bool,
        through_sequence: i64,
    ) -> Result<Option<Vec<gennie_llm::delegation::BotMessage>>> {
        gennie_presence::delegation::build_messages(
            &self.db,
            origin,
            job_id,
            plugin_id,
            legacy,
            through_sequence,
        )
    }
    fn origin(&self) -> Result<i64> {
        let thread=self.invocation.lock().map_err(|_|"Contexto emisor inválido")?.clone().ok_or("No hay un turno emisor para este trabajo. Selecciona un chat de origen desde Plugins")?;
        history::conversation_for_thread(&self.db, &thread)
    }
    fn exists(&self, id: i64) -> Result<bool> {
        history::conversation_exists(&self.db, id)
    }
    fn target(&self, id: i64) -> Result<gennie_llm::delegation::Origin> {
        self.llm
            .controller()?
            .delegations()
            .origin(id)?
            .ok_or_else(|| "El chat de origen ya no está disponible".into())
    }
    fn deliver(&self, update: &gennie_llm::delegation::Update) -> Result<()> {
        self.llm.controller()?.delegations().accept(update)
    }
}
pub(crate) fn conversation_settings(db: &Database, thread: &str) -> Result<gennie_llm::Settings> {
    let conversation = history::conversation_for_thread(db, thread)?;
    let origin = gennie_presence::delegation::origin(db, conversation)?
        .ok_or("La sesión ya no está disponible")?;
    gennie_employees::runtime_settings_by_id(db, &origin.bot_id)
}

fn tool_settings(
    db: &Database,
    invocation: &Mutex<Option<String>>,
) -> Result<gennie_llm::Settings> {
    let thread = invocation
        .lock()
        .map_err(|_| "Contexto emisor inválido")?
        .clone()
        .ok_or("La herramienta requiere un turno activo")?;
    conversation_settings(db, &thread)
}

fn require_script_control(db: &Database, invocation: &Mutex<Option<String>>) -> Result<()> {
    let settings = tool_settings(db, invocation)?;
    if !settings.local_actions || !settings.run_commands {
        return Err(gennie_browser::AutomationPermissionRequired.into());
    }
    Ok(())
}

fn configure_browser_permissions(
    browser: &gennie_browser::Controller,
    settings: Option<&gennie_llm::Settings>,
) {
    browser.set_file_access_allowed(settings.is_some_and(|s| s.read_files));
    browser.set_automation_allowed(settings.is_some_and(|s| s.local_actions && s.run_commands));
    browser.set_program_allowed(
        settings
            .is_some_and(|s| s.read_files && s.write_files && s.run_commands && s.local_actions),
    );
}

struct Backend {
    #[cfg(test)]
    test_invocation: Arc<Mutex<Option<String>>>,
    legacy_web: bool,
    employee_traces: gennie_employees::traces::Traces,
    voice_relay: Option<Arc<gennie_telegram::live_relay::Relay>>,
    executions: Option<gennie_assignments::execution::Runner>,
    execution_control: Option<gennie_assignments::execution::Controller>,
    guide: gennie_proactivity::Controller,
    plugins: gennie_plugins::Controller,
    plugins_observed: u64,
    state: AppState,
    assignments: gennie_assignments::Store,
    assignments_observed: u64,
    assignments_enabled: bool,
    mcp: Option<gennie_mcp::Server>,
    browser: gennie_browser::Controller,
    modules: Vec<Arc<dyn AppModule>>,
    started: Vec<usize>,
    llm: Option<gennie_llm::Controller>,
    voice: Option<gennie_tts::Controller>,
    dictation: Option<gennie_transcription::Controller>,
    telegram: gennie_telegram::Controller,
    telegram_observed: Option<u64>,
    snapshot: Snapshot,
    narration: gennie_tts::narration::Narration,
    speech_queue: std::collections::VecDeque<(String, bool)>,
    narrate_turn: bool,
    voice_rewrite: bool,
    voice_suppressed: bool,
    revision: Arc<std::sync::atomic::AtomicU64>,
    observed: u64,
    closed: bool,
    last_completed: Option<String>,
    failed_turn: bool,
    live: gennie_live::Controller,
}
impl Backend {
    fn open(env: &str, helper: &str, host_microphone: bool) -> Result<Self> {
        let config = desktop_config(env)?;
        let secrets = gennie_config::Secrets::load(Path::new(env))?;
        let mut backend = Self::open_backend(config, helper, secrets, host_microphone, false)?;
        // Adelantar conexión y descubrimiento al arranque, en el coordinador.
        if let Some(controller) = &backend.llm {
            controller.connect()?;
            backend.snapshot.connection = "Conectando…".into();
            backend.refresh_controls();
        }
        Ok(backend)
    }
    #[cfg(test)]
    fn open_config(config: gennie_config::Config, helper: &str) -> Result<Self> {
        Self::open_config_with_secrets(config, helper, gennie_config::Secrets::default(), true)
    }
    #[cfg(test)]
    fn open_config_with_secrets(
        config: gennie_config::Config,
        helper: &str,
        secrets: gennie_config::Secrets,
        host_microphone: bool,
    ) -> Result<Self> {
        Self::open_backend(config, helper, secrets, host_microphone, true)
    }
    fn open_backend(
        config: gennie_config::Config,
        helper: &str,
        secrets: gennie_config::Secrets,
        host_microphone: bool,
        legacy_web: bool,
    ) -> Result<Self> {
        gennie_transcription::configure_helper(helper.into())?;
        let db = Database::open(&config.database_path, config.db_busy_timeout_ms)?;
        let state = AppState {
            config: Arc::new(config),
            db,
            shutdown: Shutdown::default(),
        };

        let mut mcp = None;
        let presence = Arc::new(PresenceModule::default());
        let revision = presence.revision();
        state.db.migrate("bootstrap", gennie_configs::MIGRATIONS)?;
        let modes = gennie_configs::modes(&state.db)?;
        let transcription = Arc::new(gennie_transcription::TranscriptionModule::with_mode(
            modes.transcription,
        ));
        let model_credentials = gennie_llm::ModelCredentials::new(
            secrets.openai_api_key.clone(),
            secrets.openrouter_api_key.clone(),
        );
        let employee_traces = gennie_employees::traces::Traces::default();
        let llm = Arc::new(
            gennie_llm::LlmModule::with_mode(
                modes.chat,
                presence.conversation_journal(state.db.clone()),
            )
            .with_model_credentials(model_credentials.clone())
            .with_traces(employee_traces.clone()),
        );
        let tts = Arc::new(gennie_tts::TtsModule::with_inworld_api_key(
            secrets.inworld_api_key,
        ));
        let browser_module =
            Arc::new(gennie_browser::BrowserModule::default().with_database(state.db.clone()));
        let browser = browser_module.controller();
        let assignments = gennie_assignments::Store::new(state.db.clone());
        let permissions_db = state.db.clone();
        let provider_browser = browser.clone();
        let helper_db = state.db.clone();
        let helper_llm = llm.clone();
        let chat_executions = Arc::new(std::sync::Mutex::new(
            None::<gennie_assignments::execution::Controller>,
        ));
        let plugins_module = gennie_plugins::PluginsModule::with_traces(
            state.db.clone(),
            browser.clone(),
            Arc::new(PluginJournal {
                assignments: assignments.clone(),
                executions: Arc::downgrade(&chat_executions),
                db: state.db.clone(),
                invocation: llm.invocation_context(),
                llm: llm.clone(),
            }),
            gennie_plugins::AgentSettings {
                credentials: model_credentials,
                user: Arc::new(move || {
                    // El transporte MCP manual no necesita conversación ni inferencia.
                    let settings = gennie_employees::runtime_settings(
                        &permissions_db,
                        gennie_employees::Role::Bot,
                    )?;
                    configure_browser_permissions(&provider_browser, Some(&settings));
                    Ok(settings)
                }),
                helper: Arc::new(move || {
                    // Un módulo LLM apagado tampoco puede iniciar constructores técnicos.
                    helper_llm.controller()?;
                    gennie_employees::runtime_settings(&helper_db, gennie_employees::Role::Helper)
                }),
            },
            Path::new(helper).to_path_buf(),
            std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_default()
                .join("Library/Application Support/Gennie/plugins/builds"),
            employee_traces.clone(),
        );
        let plugins_module = Arc::new(if legacy_web {
            plugins_module
        } else {
            plugins_module.without_legacy_web()
        });
        let plugins = plugins_module.controller();
        let catalogue_browser = browser.clone();
        let catalogue_plugins = plugins.clone();
        let assignments=assignments.with_catalogue(Arc::new(move |ids| {
            let mut records=if legacy_web && ids.iter().any(|id|!id.starts_with("mcp:")) {
                match catalogue_browser.call(serde_json::json!({"method":"plugins","action":"list"})) {
                    Ok(result)=>result["plugins"].as_array().ok_or("Catálogo web inválido")?.clone(),
                    Err(_)=>vec![serde_json::json!({"kind":"web_unavailable"})],
                }
            }else if !legacy_web && ids.iter().any(|id| !id.starts_with("mcp:")) {
                catalogue_plugins.script_catalogue(ids).unwrap_or_else(|_|vec![serde_json::json!({"kind":"web_unavailable"})])
            }else{Vec::new()};
            for id in ids.iter().filter_map(|id|id.strip_prefix("mcp:")) {
                match catalogue_plugins.request(serde_json::json!({"action":"mcp_get","server_id":id})) {
                    Ok(result)=>records.push(serde_json::json!({"kind":"mcp","id":format!("mcp:{id}"),"server":result["server"]})),
                    Err(_)=>records.push(serde_json::json!({"kind":"mcp_unavailable"})),
                }
            }
            Ok(records)
        }));
        if !legacy_web {
            let records = assignments.clone();
            plugins.configure_boss_assignments(Arc::new(move |expected| {
                let current = records.get(expected.assignment_id)?;
                let source = boss_assignment_source(&current, usize::try_from(expected.source)?)?;
                if source.instance_id != expected.instance_id
                    || source.revision != expected.revision
                    || source.origin != expected.origin
                    || source.objective != expected.objective
                {
                    return Err("El Encargo cambió desde la delegación".into());
                }
                Ok(())
            }))?;
        }

        let desktop_tools = Arc::new(gennie_tools::ToolsModule::default());
        let mut modules = registry::build(
            presence,
            transcription.clone(),
            llm.clone(),
            tts.clone(),
            browser_module,
            desktop_tools.clone(),
        );
        modules.push(plugins_module);
        let guide_db = state.db.clone();
        let proactivity = Arc::new(gennie_proactivity::ProactivityModule::with_traces(
            secrets.openrouter_api_key,
            secrets.openai_api_key,
            Arc::new(move || {
                let profile = gennie_employees::load(&guide_db, gennie_employees::Role::Guide)?;
                let model = match (profile.provider.as_str(), profile.model.as_str()) {
                    ("openrouter_decisions", "typesafe/jev-1.14") => gennie_proactivity::Model::Jev,
                    ("openrouter_decisions", "openai/gpt-6-luna-decisions") => {
                        gennie_proactivity::Model::OpenaiDecisions
                    }
                    ("openai_decisions", "gpt-6-luna") => gennie_proactivity::Model::OpenaiLuna,
                    _ => return Err("Modelo de guía no admitido".into()),
                };
                Ok(gennie_proactivity::GuideSettings {
                    revision: profile.revision,
                    enabled: profile.enabled,
                    model,
                    personality: profile.personality,
                    instructions: profile.instructions,
                })
            }),
            employee_traces.clone(),
        ));
        let guide = proactivity.controller();
        llm.configure_notice_guide(Arc::new(crate::executions::NoticeGuide {
            store: assignments.clone(),
            guide: guide.clone(),
        }))?;
        let conversation_ready = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let conversation_started = conversation_ready.clone();
        let telegram_db = state.db.clone();
        let telegram_llm = llm.clone();
        let telegram_notices_db = state.db.clone();
        let telegram_transcription = transcription.clone();
        let telegram_voice = tts.clone();
        let telegram_expression = tts.clone();
        let telegram_audio_db = state.db.clone();
        let telegram_live_db = state.db.clone();
        let telegram_live_llm = llm.clone();
        let telegram_live_ready = conversation_ready.clone();
        let remote_live = modes.live == gennie_configs::LiveMode::Codex
            && gennie_configs::live_enabled(&state.db)?;
        let (live_url, live_secret) = if remote_live {
            (secrets.telegram_live_url, secrets.telegram_live_secret)
        } else {
            (None, None)
        };
        let voice_relay = (!host_microphone && live_url.is_some() && live_secret.is_none())
            .then(|| Arc::new(gennie_telegram::live_relay::Relay::default()));
        let telegram = Arc::new(
            gennie_telegram::Telegram::new(secrets.telegram_bot_token, |_, _, _, _| {
                Err("La integración conversacional de Telegram no está disponible".into())
            })
            .with_integration(
                move |request, stopping| {
                    while !conversation_started.load(std::sync::atomic::Ordering::Acquire) {
                        if stopping.load(std::sync::atomic::Ordering::Acquire) {
                            return Err("Gennie se está cerrando".into());
                        }
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    let settings = telegram_settings(&telegram_db, request.profile_id.as_deref())?;
                    let reply = if request.voice_reply {
                        gennie_llm::ChannelReply::Voice {
                            expressive: telegram_expression
                                .controller()
                                .is_ok_and(|voice| voice.expressive_voice_enabled()),
                        }
                    } else {
                        gennie_llm::ChannelReply::Text
                    };
                    let assistant = request
                        .profile_id
                        .as_deref()
                        .unwrap_or(assistants::DEFAULT_ASSISTANT_ID);
                    let reply_to = match request.reply_to {
                        Some(source) => gennie_presence::channels::reply_source(
                            &telegram_db,
                            assistant,
                            source,
                        )?,
                        None => match request.recent_notice {
                            Some(source) => gennie_presence::channels::follow_up_source(
                                &telegram_db,
                                assistant,
                                source,
                            )?,
                            None => None,
                        },
                    };
                    telegram_llm.reply_to_in_channel_with_voice_for(
                        (&request.channel_key, assistant),
                        (&request.text, reply_to),
                        &request.images,
                        request.attachment_context.as_deref(),
                        (&settings, reply),
                        stopping,
                    )
                },
                move |key, after| {
                    Ok(
                        gennie_presence::channels::notices(&telegram_notices_db, key, after)?
                            .into_iter()
                            .map(|n| gennie_telegram::channels::Notice {
                                id: n.id,
                                text: n.text,
                                is_response: n.is_response,
                                spoken: n.spoken,
                                created_at: n.created_at,
                            })
                            .collect(),
                    )
                },
            )
            .with_audio_transcription(move |bytes, stop| {
                telegram_transcription.transcribe_audio(&telegram_audio_db, bytes, stop)
            })?
            .with_voice_replies(move |text, spoken, stop| {
                telegram_voice
                    .controller()?
                    .synthesize_voice_note(text, spoken, stop)
            })?
            .with_attachment_storage(state.config.database_path.with_extension("telegram-files"))?
            .with_live(
                live_url,
                live_secret,
                voice_relay.clone(),
                move |request, offer, stop, peer| {
                    if !telegram_live_ready.load(std::sync::atomic::Ordering::Acquire) {
                        return Err("La conversación de Gennie todavía no está disponible".into());
                    }
                    let settings =
                        telegram_settings(&telegram_live_db, request.profile_id.as_deref())?;
                    telegram_live_llm.live_in_channel_for(
                        (
                            &request.channel_key,
                            request
                                .profile_id
                                .as_deref()
                                .unwrap_or(assistants::DEFAULT_ASSISTANT_ID),
                        ),
                        offer,
                        &settings,
                        stop,
                        &mut |answer| peer(answer),
                    )
                },
            )?,
        );
        let telegram_control = telegram.controller(state.db.clone());
        modules.push(telegram);
        modules.push(proactivity);
        if legacy_web {
            llm.configure_completion(crate::completions::factory(
                state.db.clone(),
                assignments.clone(),
                plugins.clone(),
                browser.clone(),
                chat_executions.clone(),
                conversation_ready.clone(),
            ))?;
        }
        let setup = (|| {
            let order = registry::order(&modules)?;
            let active = startup::register(&state.db, &modules)?;
            registry::validate_active(&modules, &active)?;
            let execution_lock = if active.contains("assignments")
                && (active.contains("plugins") || active.contains("llm"))
            {
                let path = state.config.database_path.with_extension("executions.lock");
                Some(gennie_assignments::execution::ExecutionLock::acquire(
                    &path,
                )?)
            } else {
                None
            };
            for i in &order {
                state
                    .db
                    .migrate(modules[*i].migration_namespace(), modules[*i].migrations())?;
            }
            if !legacy_web {
                plugins.retire_legacy_history()?;
                gennie_employees::retire_legacy_builder(&state.db)?;
                gennie_llm::retire_legacy_builder(&state.db)?;
            }
            let mut tools = gennie_mcp::Registry::default();
            let attachment_observations = crate::attachments::Observations::default();
            if active.contains("tools")
                && active.contains("llm")
                && let Some(tool) = desktop_tools.screen_tool()
            {
                tools.register([crate::attachments::scope_desktop_capture(
                    tool,
                    state.db.clone(),
                    llm.invocation_context(),
                    telegram_control.clone(),
                    attachment_observations.clone(),
                )])?;
            }
            if active.contains("telegram") && active.contains("llm") {
                tools.register(crate::attachments::tools(
                    telegram_control.clone(),
                    state.db.clone(),
                    llm.invocation_context(),
                    browser.clone(),
                    state.config.database_path.with_extension("telegram-files"),
                    attachment_observations.clone(),
                ))?;
            }
            if active.contains("assignments") {
                let scope_db = state.db.clone();
                let scope_invocation = llm.invocation_context();
                let full_origin = move || -> Result<Option<gennie_llm::delegation::Origin>> {
                    let thread = scope_invocation
                        .lock()
                        .map_err(|_| "Contexto emisor inválido")?
                        .clone();
                    let Some(thread) = thread else {
                        return Ok(None);
                    };
                    let id = history::conversation_for_thread(&scope_db, &thread)?;
                    let origin = gennie_presence::delegation::origin(&scope_db, id)?
                        .ok_or("La sesión ya no está disponible")?;
                    Ok(Some(origin))
                };
                let assignment_origin = full_origin.clone();
                let chat_origin: gennie_assignments::execution::chat::OriginProvider =
                    Arc::new(move || {
                        Ok(assignment_origin()?.map(|origin| {
                            gennie_assignments::proposals::Origin {
                                conversation_id: origin.conversation_id,
                                epoch: origin.epoch,
                            }
                        }))
                    });
                let notice_db = state.db.clone();
                let mut assignment_tools = gennie_assignments::tools_with_execution_receipts(
                    assignments.clone(),
                    chat_origin.clone(),
                    move |ids| gennie_llm::notices::escalation_receipts(&notice_db, ids),
                );
                if legacy_web && active.contains("plugins") && active.contains("browser") {
                    let service = plugins.clone();
                    let records = assignments.clone();
                    let origin = chat_origin.clone();
                    assignment_tools.push(gennie_mcp::Tool {
                        definition: serde_json::json!({
                            "name": "assignments_prepare",
                            "description": "Prepara en segundo plano las fuentes web de un encargo vigente. Usa esta herramienta, después de guardar el encargo, si el usuario pidió ejecutarlo y falta un método verificado. Conserva asociación con el encargo y chat, para vincular y programar lo ya autorizado tras publicar. Llama una sola vez y permite que el chat continúe. No ejecuta el encargo.",
                            "inputSchema": {"type":"object","properties":{"id":{"type":"integer","minimum":1},"expected_revision":{"type":"integer","minimum":1}},"required":["id","expected_revision"],"additionalProperties":false}
                        }),
                        call: Box::new(move |input| {
                            origin()?.ok_or("Falta el chat de origen del encargo")?;
                            let id = input["id"].as_i64().filter(|id| *id > 0).ok_or("Encargo inválido")?;
                            let record = records.get(id)?;
                            if input["expected_revision"].as_u64() != Some(u64::from(record.revision))
                                || record.document.status != gennie_assignments::Status::Active
                                || !record.document.authorization.as_ref().is_some_and(|auth| auth.allowed_routes.contains(&gennie_assignments::Route::Web))
                            {
                                return Err("El encargo cambió, está pausado o no tiene autorización web".into());
                            }
                            service.prepare_assignment(&assignment_for_preparation(&record)?, None)
                        }),
                    });
                }
                if !legacy_web
                    && active.contains("llm")
                    && active.contains("plugins")
                    && active.contains("browser")
                {
                    let service = plugins.clone();
                    let records = assignments.clone();

                    assignment_tools.push(gennie_mcp::Tool {
                        definition: serde_json::json!({
                            "name":"assignments_prepare",
                            "description":"Envía a Ca2Web Boss la construcción de plugins para un Encargo web vigente cuando el usuario pidió prepararlo. El Boss planifica y delega cada función. Usa activate_monitoring=true únicamente si el usuario pidió seguimiento periódico en este chat y autorizó la lectura. Al verificarse la fuente se vincula y activa una programación nueva. Omite el indicador para una simple preparación. El asistente recibirá el resultado en este chat al terminar. Continúa sin sondeo continuo.",
                            "inputSchema":{"type":"object","properties":{"activate_monitoring":{"type":"boolean"},"id":{"type":"integer","minimum":1},"expected_revision":{"type":"integer","minimum":1}},"required":["id","expected_revision"],"additionalProperties":false}
                        }),
                        call: Box::new(move |input| {
                            let chat=full_origin()?.ok_or("Falta el chat de origen del Encargo")?;
                            let record = records.get(input["id"].as_i64().ok_or("Falta el Encargo")?)?;
                            if input["expected_revision"].as_u64() != Some(u64::from(record.revision)) {
                                return Err("El Encargo cambió".into());
                            }
                            prepare_boss_request(&service, &record, Some(&chat), input["activate_monitoring"]==true)
                        }),
                    });
                    let service = plugins.clone();
                    let origin = chat_origin.clone();
                    assignment_tools.push(gennie_mcp::Tool {
                        definition: serde_json::json!({
                            "name":"assignments_construction_status",
                            "description":"Consulta por identificador el estado de una construcción de Ca2Web Boss iniciada desde Encargos. Es de solo lectura y no vuelve a iniciar el trabajo.",
                            "inputSchema":{"type":"object","properties":{"job_id":{"type":"integer","minimum":1}},"required":["job_id"],"additionalProperties":false}
                        }),
                        call:Box::new(move |input| {
                            origin()?.ok_or("Falta el chat de origen del Encargo")?;
                            let job=service.boss_job(input["job_id"].as_i64().ok_or("Falta el trabajo")?)?;
                            Ok(boss_progress(&job))
                        }),
                    });
                }
                if active.contains("llm") {
                    let slot = chat_executions.clone();
                    assignment_tools.extend(gennie_assignments::execution::chat::tools(
                        Arc::new(move || {
                            slot.lock()
                                .map_err(|_| "Estado del ejecutor inválido")?
                                .clone()
                                .ok_or_else(|| "El ejecutor todavía no está disponible".into())
                        }),
                        chat_origin,
                    ));
                }
                if !legacy_web {
                    for tool in &mut assignment_tools {
                        let activation =
                            tool.definition["name"] == "assignments_execution_activate";
                        if !activation
                            && !matches!(
                                tool.definition["name"].as_str(),
                                Some("assignments_prepare" | "assignments_construction_status")
                            )
                        {
                            continue;
                        }
                        let db = state.db.clone();
                        let invocation = llm.invocation_context();
                        let previous = std::mem::replace(
                            &mut tool.call,
                            Box::new(|_| Err("Preparando la herramienta".into())),
                        );
                        tool.call = Box::new(move |args| {
                            if !activation || args["target"]["kind"] == "script" {
                                require_script_control(&db, &invocation)?;
                            }
                            previous(args)
                        });
                    }
                }
                tools.register(assignment_tools)?;
                if active.contains("llm") {
                    let evaluator = guide.clone();
                    tools.register(proposal_tools(
                        assignments.clone(),
                        state.db.clone(),
                        llm.invocation_context(),
                        Arc::new(move |state, questions| evaluator.evaluate(state, questions)),
                    ))?;
                }
            }
            if active.contains("browser") {
                let invocation = llm.invocation_context();
                let permissions_invocation = invocation.clone();
                let permissions_db = state.db.clone();
                let permissions = Arc::new(move || {
                    let settings = tool_settings(&permissions_db, &permissions_invocation)?;
                    let automation = settings.local_actions && settings.run_commands;
                    Ok(gennie_browser::ChatPermissions {
                        automation,
                        read_files: settings.read_files,
                        program: automation && settings.read_files && settings.write_files,
                    })
                });
                let mut browser_tools = gennie_browser::scoped_tools(
                    browser.clone(),
                    Arc::new(move || {
                        Ok(invocation
                            .lock()
                            .map_err(|_| "Contexto emisor inválido")?
                            .as_ref()
                            .map(|thread| format!("chat:{thread}")))
                    }),
                    Some(permissions.clone()),
                );
                if !legacy_web {
                    browser_tools.retain(|tool| {
                        !matches!(
                            tool.definition["name"].as_str(),
                            Some(
                                "browser_plugins"
                                    | "browser_plugin_run"
                                    | "browser_web_attempts"
                                    | "browser_web_review"
                                    | "browser_web_close_unconfirmed"
                                    | "browser_gmail_reconcile"
                            )
                        )
                    });
                }
                let release_browser = browser.clone();
                llm.configure_invocation_finished(Arc::new(move |thread| {
                    release_browser.release_scope(&format!("chat:{thread}"))
                }))?;
                if active.contains("plugins") {
                    for tool in &mut browser_tools {
                        if tool.definition["name"] == "browser_plugins" {
                            let previous = std::mem::replace(
                                &mut tool.call,
                                Box::new(|_, _| Err("Herramienta en preparación".into())),
                            );
                            let plugins = plugins.clone();
                            let schema = tool.definition["inputSchema"].clone();
                            let permissions = permissions.clone();
                            tool.call = Box::new(move |args, context| {
                                if args["action"] == "delete" {
                                    gennie_browser::validate_arguments(&schema, &args)?;
                                    if !permissions()?.automation {
                                        return Err("El control de aplicaciones está desactivado para este asistente".into());
                                    }
                                    return plugins.request_with_context(args, context);
                                }
                                let response = previous(args.clone(), context)?;
                                plugins.catalogue_changed(&args, &response)?;
                                Ok(response)
                            });
                        }
                    }
                }
                crate::attachments::observe_browser_tools(
                    &mut browser_tools,
                    state.db.clone(),
                    llm.invocation_context(),
                    browser.clone(),
                    attachment_observations.clone(),
                );
                tools.register(browser_tools)?;
            }
            if active.contains("plugins") && active.contains("llm") {
                let mut plugin_tools = gennie_plugins::contextual_tools(plugins.clone());
                plugin_tools.retain(|tool| tool.definition["name"] != "plugin_build_wait");
                if !legacy_web || !active.contains("browser") {
                    // Las fuentes MCP no necesitan el navegador del constructor web.
                    plugin_tools.retain(|tool| {
                        matches!(
                            tool.definition["name"].as_str(),
                            Some("plugin_mcp_catalog" | "plugin_mcp_run")
                        )
                    });
                }
                if !legacy_web && active.contains("browser") {
                    plugin_tools.extend(gennie_plugins::script_tools(plugins.clone()));
                }
                let plugin_db = state.db.clone();
                let invocation = llm.invocation_context();
                tools.register(plugin_tools.into_iter().map(|tool| {
                    let db = plugin_db.clone();
                    let invocation = invocation.clone();
                    let script = tool.definition["name"].as_str().is_some_and(|name|name.starts_with("plugin_script_"));
                    gennie_mcp::ContextTool {
                        definition: tool.definition,
                        call: Box::new(move |args, context| {
                            if script {
                                require_script_control(&db,&invocation)?;
                            } else if let Some(thread) = invocation.lock().map_err(|_| "Contexto emisor inválido")?.clone() {
                                let settings = conversation_settings(&db, &thread)?;
                                if !settings.local_actions || !settings.run_commands {
                                    return Err("El control de aplicaciones está desactivado para este asistente".into());
                                }
                            }
                            (tool.call)(args, context)
                        }),
                    }
                }))?;
            }
            let server = gennie_mcp::Server::start(tools, Path::new(helper))?;
            llm.configure_tools(server.launch())?;
            mcp = Some(server);
            startup::start_all(&modules, &order, &active, &state)
                .map(|started| (started, active, execution_lock))
        })();
        let (started, active, execution_lock) = match setup {
            Ok(v) => v,
            Err(e) => {
                if let Some(mut server) = mcp.take() {
                    let _ = server.stop();
                }
                let _ = state.db.close();
                return Err(e);
            }
        };
        let local_live = host_microphone && active.contains("live");
        let mut backend = Self {
            #[cfg(test)]
            test_invocation: llm.invocation_context(),
            legacy_web,
            employee_traces,
            voice_relay,
            executions: None,
            execution_control: None,
            plugins,
            plugins_observed: 0,
            state,
            guide,
            assignments,
            assignments_observed: 0,
            assignments_enabled: active.contains("assignments"),
            mcp,
            browser,
            modules,
            started,
            llm: None,
            voice: None,
            dictation: None,
            telegram: telegram_control,
            telegram_observed: None,
            snapshot: Snapshot {
                connection: "Sin conectar".into(),
                timezone: gennie_assignments::system_timezone(),
                ..Snapshot::default()
            },
            revision,
            narration: Default::default(),
            speech_queue: Default::default(),
            narrate_turn: false,
            voice_rewrite: false,
            voice_suppressed: false,
            observed: 0,
            closed: false,
            last_completed: None,
            failed_turn: false,
            live: gennie_live::Controller::new(local_live, modes.live),
        };
        // Drop limpia los módulos ya iniciados si falla cualquiera de estos controladores.
        if active.contains("llm") {
            backend.llm = Some(llm.controller()?);
        }
        if active.contains("tts") {
            backend.voice = Some(tts.controller()?);
        }
        if host_microphone && active.contains("transcription") {
            backend.dictation = Some(transcription.controller(&backend.state)?);
        }
        backend.snapshot.general = Some(backend.general_settings()?);
        backend.snapshot.chat_available = active.contains("llm");
        backend.snapshot.browser_available = active.contains("browser");
        backend.snapshot.plugins_available = active.contains("plugins");
        backend.snapshot.tool_plugins =
            gennie_tools::ToolsModule::catalogue(active.contains("tools"), active.contains("llm"));
        backend.snapshot.live_available = backend.snapshot.chat_available && local_live;
        backend.snapshot.assignment_plugin_available = (!legacy_web || active.contains("llm"))
            && ["assignments", "plugins", "browser"]
                .iter()
                .all(|module| active.contains(*module));
        backend.snapshot.live_local = modes.live == gennie_configs::LiveMode::Local;
        backend.refresh()?;
        if let Some(lock) = execution_lock {
            backend.executions = Some(gennie_assignments::execution::Runner::start_locked(
                backend.assignments.clone(),
                Arc::new(crate::executions::Host {
                    guide: Some(backend.guide.clone()),
                    plugins: backend.plugins.clone(),
                    execution_available: active.contains("plugins"),
                    bot: backend.llm.as_ref().map(|c| c.delegations()),
                    db: backend.state.db.clone(),
                }),
                lock,
            )?);
            backend.execution_control = backend
                .executions
                .as_ref()
                .map(|runner| runner.controller());
        } else if active.contains("assignments") {
            backend.execution_control = Some(gennie_assignments::execution::Controller::view(
                backend.assignments.clone(),
                Arc::new(crate::executions::Host {
                    guide: Some(backend.guide.clone()),
                    plugins: backend.plugins.clone(),
                    execution_available: active.contains("plugins"),
                    bot: backend.llm.as_ref().map(|c| c.delegations()),
                    db: backend.state.db.clone(),
                }),
            ));
        }
        *chat_executions
            .lock()
            .map_err(|_| "Estado del ejecutor inválido")? = backend.execution_control.clone();
        backend.plugins.wake_boss();
        conversation_ready.store(true, std::sync::atomic::Ordering::Release);
        Ok(backend)
    }
    fn general_settings(&self) -> Result<GeneralSettings> {
        Ok(GeneralSettings {
            modes: gennie_configs::modes(&self.state.db)?,
            integrations: gennie_configs::integrations(
                &self.state.db,
                gennie_configs::INTEGRATIONS,
            )?,
        })
    }
    fn refresh_assistant_chats(&mut self) -> Result<()> {
        let db = &self.state.db;
        let mut active: std::collections::HashMap<_, _> =
            assistants::active_sessions(db)?.into_iter().collect();
        let mut activity: std::collections::HashMap<_, _> = assistants::latest_activity(db)?
            .into_iter()
            .map(|(id, time, text)| (id, (time, text)))
            .collect();
        self.snapshot.assistant_chats = gennie_employees::appearance::list_assistants(db)?
            .into_iter()
            .map(|(employee, enabled)| {
                let session = active.remove(&employee.id);
                let current = session.as_ref().filter(|s| !s.deleted);
                let (time, message) = activity.remove(&employee.id).unzip();
                AssistantChat {
                    id: employee.id,
                    name: employee.name,
                    enabled,
                    avatar_revision: employee.avatar_revision.map(|v| v.to_string()),
                    active_id: current.map(|s| s.id.to_string()),
                    active_session_started_at: current.map(|s| s.started_at.clone()),
                    active_session_empty: current.is_some_and(|s| s.empty),
                    active_chat_deleted: session.is_some_and(|s| s.deleted),
                    last_message: message,
                    updated_at: time,
                }
            })
            .collect();
        Ok(())
    }

    fn refresh(&mut self) -> Result<()> {
        let revision = self.revision.load(std::sync::atomic::Ordering::Acquire);
        let profile =
            gennie_employees::appearance::load(&self.state.db, assistants::DEFAULT_ASSISTANT_ID)?;
        self.snapshot.assistant_profile = Some(AssistantProfile {
            id: profile.id,
            name: profile.name,
            avatar_revision: profile.avatar_revision.map(|v| v.to_string()),
        });
        self.snapshot.history_revision = revision.to_string();
        self.refresh_assistant_chats()?;
        let selected = self
            .snapshot
            .selected_id
            .as_deref()
            .map(str::parse::<i64>)
            .transpose()?;
        let history = history::load_recent(&self.state.db, selected)?;
        self.snapshot.conversations = history
            .conversations
            .into_iter()
            .map(|c| Conversation {
                id: c.id.to_string(),
                title: c.title,
                updated_at: c.updated_at,
                last_message: c.last_message,
            })
            .collect();
        self.snapshot.messages = history
            .selected_messages
            .into_iter()
            .map(|m| Message {
                speaker: m.speaker,
                text: m.text,
                created_at: m.created_at,
                interruption: m.interruption.map(message_interruption),
            })
            .collect();
        self.snapshot.active_session_started_at =
            history::session_started_at(&self.state.db, history.active_id)?;
        self.snapshot.active_id = history.active_id.map(|id| id.to_string());
        self.snapshot.active_chat_deleted =
            self.snapshot.active_id.is_none() && history::active_is_deleted(&self.state.db)?;
        self.snapshot.selected_id = history.selected_id.map(|id| id.to_string());
        self.snapshot.assignments_enabled = self.assignments_enabled;
        let assignments_revision = self.assignments.revision();
        self.snapshot.execution_revision = Some(assignments_revision.to_string());
        let assignments = self.assignments.list(0, 100)?;
        let upcoming = self.assignments.upcoming_execution_times(
            &assignments
                .iter()
                .map(|record| record.id)
                .collect::<Vec<_>>(),
        )?;
        self.snapshot.assignments = assignments
            .into_iter()
            .map(|r| {
                let mut resolution = r
                    .method_resolution
                    .clone()
                    .unwrap_or_else(|| serde_json::json!({}));
                resolution["sources"] = serde_json::to_value(
                    self.plugins
                        .assignment_sources(&serde_json::to_value(&r)?)?,
                )?;
                Ok(AssignmentRecord {
                    next_execution_at: upcoming.get(&r.id).cloned(),
                    id: r.id.to_string(),
                    instance_id: Some(r.instance_id.clone()),
                    revision: r.revision,
                    document: serde_json::to_string(&r.document)?,
                    method_resolution: if resolution.as_object().is_some_and(|v| !v.is_empty()) {
                        Some(serde_json::to_string(&resolution)?)
                    } else {
                        None
                    },
                    created_at: r.created_at,
                    updated_at: r.updated_at,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        self.assignments_observed = assignments_revision;
        self.refresh_controls();
        self.snapshot.reduced_motion = gennie_configs::reduced_motion(&self.state.db)?;
        self.observed = revision;
        Ok(())
    }
    fn model_memory(&mut self, model: LocalModel) -> Option<u64> {
        match model {
            LocalModel::Voice => self.voice.as_ref()?.resident_bytes(),
            LocalModel::Dictation => self.dictation.as_mut()?.resident_bytes(),
        }
    }
    fn model_info(&self) -> Vec<ModelInfo> {
        let voice = self.voice.as_ref();
        let dictation = self.dictation.as_ref();
        vec![
            ModelInfo {
                model: LocalModel::Voice,
                state: voice.map_or(ModelState::Unavailable, |c| match c.model_status() {
                    gennie_tts::ModelStatus::Disabled => ModelState::Disabled,
                    gennie_tts::ModelStatus::Unloaded => ModelState::Unloaded,
                    gennie_tts::ModelStatus::Loading => ModelState::Loading,
                    gennie_tts::ModelStatus::Ready => ModelState::Ready,
                    gennie_tts::ModelStatus::Failed => ModelState::Failed,
                }),
                unload_minutes: voice
                    .and_then(|c| c.settings().unload_seconds.map(|n| (n / 60) as u32)),
                detail: None,
            },
            ModelInfo {
                model: LocalModel::Dictation,
                state: dictation.map_or(ModelState::Unavailable, |c| match c.model_status() {
                    gennie_transcription::ModelStatus::Disabled => ModelState::Disabled,
                    gennie_transcription::ModelStatus::Unloaded => ModelState::Unloaded,
                    gennie_transcription::ModelStatus::Downloading => ModelState::Downloading,
                    gennie_transcription::ModelStatus::Loading => ModelState::Loading,
                    gennie_transcription::ModelStatus::Ready => ModelState::Ready,
                    gennie_transcription::ModelStatus::Failed => ModelState::Failed,
                }),
                unload_minutes: dictation.map(|c| (c.settings.unload_seconds / 60) as u32),
                detail: None,
            },
        ]
    }
    fn employee_request(&mut self, request: &str) -> Result<String> {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use gennie_employees::{self as employees, Profile};
        #[derive(serde::Deserialize)]
        #[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
        enum Request {
            List,
            Get {
                id: String,
            },
            Traces {
                id: String,
            },
            Create {
                profile: Box<Profile>,
            },
            Remove {
                id: String,
                revision: i64,
            },
            Save {
                profile: Box<Profile>,
                avatar: Option<String>,
            },
        }
        let request: Request =
            serde_json::from_str(request).map_err(|_| "Petición de empleados no válida")?;
        let response = match request {
            Request::List => serde_json::json!({
                "profiles": employees::list(&self.state.db)?,
                "ca2web_instructions": {
                    "analysis": gennie_ca2web::INSTRUCTIONS,
                    "build": gennie_ca2web::BUILD_INSTRUCTIONS,
                    "check": gennie_ca2web::CHECK_INSTRUCTIONS,
                },
                "ca2web_boss_instructions": gennie_ca2web::BOSS_INSTRUCTIONS,
            }),
            Request::Get { id } => {
                serde_json::json!({"profile":employees::load_by_id(&self.state.db, &id)?})
            }
            Request::Traces { id } => {
                employees::load_by_id(&self.state.db, &id)?;
                serde_json::json!({"runs":self.employee_traces.for_employee(&id)})
            }
            Request::Create { profile } => {
                let created = employees::create(&self.state.db, &profile)?;
                self.refresh_assistant_chats()?;
                serde_json::json!({"profile":created})
            }
            Request::Remove { id, revision } => {
                if self.telegram.profile_in_use(&id)? {
                    return Err(
                        "Retira la asignación de Telegram antes de borrar el empleado".into(),
                    );
                }
                employees::remove(&self.state.db, &id, revision)?;
                self.employee_traces.forget(&id);
                self.refresh_assistant_chats()?;
                serde_json::json!({"removed":id})
            }
            Request::Save { profile, avatar } => {
                if avatar.is_some() && profile.role != employees::Role::Bot.as_str() {
                    return Err("La edición de imagen está disponible para los asistentes".into());
                }
                let avatar = avatar
                    .as_deref()
                    .map(|value| STANDARD.decode(value))
                    .transpose()
                    .map_err(|_| "La imagen del perfil no es válida")?;
                let saved = if profile.is_base() {
                    self.plugins.while_builder_idle(|| {
                        if profile.id == employees::Role::Bot.id()
                            && let Some(llm) = &self.llm
                        {
                            llm.save_employee(*profile, avatar)
                        } else {
                            employees::save_with_avatar(&self.state.db, &profile, avatar.as_deref())
                        }
                    })?
                } else {
                    employees::save_with_avatar(&self.state.db, &profile, avatar.as_deref())?
                };
                self.refresh()?;
                serde_json::json!({"profile":saved})
            }
        };
        Ok(serde_json::to_string(&response)?)
    }
    fn refresh_telegram(&mut self) -> bool {
        let revision = self.telegram.revision();
        if self.telegram_observed == Some(revision) {
            return false;
        }
        match self.telegram.overview() {
            Ok(overview) => {
                self.snapshot.telegram = overview;
                self.telegram_observed = Some(revision);
            }
            Err(_) => {
                self.snapshot.telegram.status =
                    "No se pudo consultar el registro de Telegram".into()
            }
        }
        true
    }

    fn refresh_controls(&mut self) {
        self.refresh_telegram();
        self.plugins.cancel_if_disallowed();
        let settings = self.llm.as_ref().map(|c| c.settings());
        configure_browser_permissions(&self.browser, settings.as_ref());
        self.snapshot.models = self.model_info();
        if let Some(progress) = self.llm.as_ref().and_then(|c| c.turn_progress()) {
            self.snapshot.turn = Some(TurnProgress {
                id: progress.id,
                stopping: progress.stopping,
            });
        }
        self.snapshot.busy =
            self.snapshot.turn.is_some() || self.llm.as_ref().is_some_and(|c| c.is_pending());
        self.snapshot.assistant = self.llm.as_ref().map(|c| {
            let s = c.settings();
            AssistantSettings {
                model: s.model,
                effort: s.effort,
                read_files: s.read_files,
                write_files: s.write_files,
                run_commands: s.run_commands,
                local_actions: s.local_actions,
            }
        });
        self.snapshot.voice = self.voice.as_ref().map(|c| {
            let s = c.settings();
            VoiceSettings {
                provider: s.provider,
                inworld_voice: s.inworld_voice,
                inworld_model: s.inworld_model,
                inworld_language: s.inworld_language,
                inworld_delivery: s.inworld_delivery,
                inworld_normalization: s.inworld_normalization,
                enabled: s.enabled,
                voice: s.voice,
                speed_percent: s.speed_percent,
                unload_minutes: s.unload_seconds.map(|n| (n / 60) as u32),
            }
        });
        if let Some(c) = &self.dictation {
            let s = &c.settings;
            self.snapshot.dictation = Some(DictationSettings {
                enabled: s.enabled,
                shortcut: s.shortcut.clone(),
                hold: s.mode == gennie_transcription::Mode::Hold,
                unload_minutes: (s.unload_seconds / 60) as u32,
                microphone: s.microphone_name.clone(),
            });
            self.snapshot.dictation_status = c.settings_status.clone();
        }
        if self.failed_turn
            && let Some(text) = &self.last_completed
        {
            let saved = self
                .snapshot
                .messages
                .iter()
                .rev()
                .take_while(|message| message.speaker != "user")
                .any(|message| message.speaker == "assistant" && message.text == *text);
            if saved {
                self.snapshot.reply.clear();
            } else {
                self.snapshot.reply = text.clone();
            }
        }
    }
    fn proposal_request(&mut self, request: &str) -> Result<String> {
        #[derive(serde::Deserialize)]
        #[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
        enum Request {
            Availability,
            Get {
                review_id: String,
            },
            List {
                assignment_id: i64,
                #[serde(default)]
                archived: bool,
                before: Option<gennie_assignments::proposals::history::Cursor>,
            },
            Begin {
                request_key: String,
                assignments: Vec<gennie_assignments::proposals::Reference>,
                instructions: String,
                use_guide: bool,
            },
            Resolve {
                proposal_id: i64,
                apply: bool,
            },
            Cancel {
                review_id: String,
            },
            Archive {
                review_id: String,
            },
        }
        if !self.assignments_enabled {
            return Err("Encargos está desactivado".into());
        }
        let mut result = match serde_json::from_str::<Request>(request)? {
            Request::Availability => {
                serde_json::json!({"guide_available":self.guide.available()?,"bot_available":self.llm.is_some()})
            }
            Request::List {
                assignment_id,
                archived,
                before,
            } => self
                .assignments
                .reviews_page(assignment_id, archived, before.as_ref())?,
            Request::Archive { review_id } => self.assignments.archive_review(&review_id)?,
            Request::Get { review_id } => self.assignments.review(&review_id)?,
            Request::Begin {
                request_key,
                assignments,
                instructions,
                use_guide,
            } => {
                let bot = self.llm.as_ref().ok_or("Conversación desactivada")?;
                if bot.is_pending() {
                    return Err("Espera a que termine la respuesta de Gennie".into());
                }
                if use_guide && !self.guide.available()? {
                    return Err(
                        "Configura y habilita la guía remota antes de solicitar su valoración"
                            .into(),
                    );
                }
                let id = history::load_recent(&self.state.db, None)?
                    .active_id
                    .ok_or("Inicia una conversación con Gennie antes de solicitar propuestas")?;
                let origin = gennie_presence::delegation::origin(&self.state.db, id)?
                    .ok_or("La conversación ya no está disponible")?;
                self.assignments
                    .begin_review(gennie_assignments::proposals::Begin {
                        request_key,
                        assignments,
                        origin: gennie_assignments::proposals::Origin {
                            conversation_id: id,
                            epoch: origin.epoch,
                        },
                        instructions,
                        use_guide,
                    })?
            }
            Request::Cancel { review_id } => self.assignments.cancel_review(&review_id)?,
            Request::Resolve { proposal_id, apply } => {
                let result = self.assignments.resolve_proposal(proposal_id, apply)?;
                self.refresh()?;
                self.publish();
                result
            }
        };
        if result.get("scope").is_some() || result.get("reviews").is_some() {
            let active = history::active_conversation(&self.state.db)?;
            let current = active
                .map(|id| gennie_presence::delegation::origin(&self.state.db, id))
                .transpose()?
                .flatten();
            let decorate = |review: &mut serde_json::Value| {
                if review.get("scope").is_some() {
                    let same = current.as_ref().is_some_and(|origin| {
                        review["scope"]["origin"]["conversation_id"] == origin.conversation_id
                            && review["scope"]["origin"]["epoch"] == origin.epoch
                    });
                    review["origin_current"] = serde_json::json!(same);
                    review["bot_available"] = serde_json::json!(self.llm.is_some());
                }
            };
            if let Some(reviews) = result["reviews"].as_array_mut() {
                for review in reviews {
                    decorate(review);
                }
            } else {
                decorate(&mut result);
            }
        }
        Ok(serde_json::to_string(&result)?)
    }
    fn submit_message(&mut self, text: String, reply_to: Option<i64>) -> Result<()> {
        self.submit_for(None, text, reply_to, false)
    }

    fn submit_for(
        &mut self,
        assistant: Option<String>,
        text: String,
        reply_to: Option<i64>,
        narrate: bool,
    ) -> Result<()> {
        if text.trim().is_empty() {
            return Err("Escribe un mensaje".into());
        }
        if text.len() > 64 * 1024 {
            return Err("El mensaje es demasiado largo".into());
        }
        let controller = self.llm.as_ref().ok_or("Conversación desactivada")?;
        if self.snapshot.turn.is_some() {
            return Err("Gennie aún está terminando la respuesta".into());
        }
        let expressive = narrate
            && self
                .voice
                .as_ref()
                .is_some_and(gennie_tts::Controller::expressive_voice_enabled);
        let id = controller.speak_for_assistant(
            assistant.clone(),
            &text,
            reply_to,
            expressive.then_some(true),
        )?;
        self.snapshot.reply_assistant_id =
            Some(assistant.unwrap_or_else(|| assistants::DEFAULT_ASSISTANT_ID.into()));
        self.narrate_turn = narrate;
        self.voice_rewrite = expressive;
        self.voice_suppressed = false;
        self.snapshot.turn = Some(TurnProgress {
            id,
            stopping: false,
        });
        self.snapshot.reply_interruption = None;
        self.snapshot.acknowledged_text = None;
        self.snapshot.reply.clear();
        self.last_completed = None;
        self.failed_turn = false;
        Ok(())
    }
    fn apply(&mut self, operation: Operation) -> Result<()> {
        match operation {
            Operation::TelegramProfile(bot, user, profile) => {
                if let Some(id) = profile.as_deref() {
                    telegram_settings(&self.state.db, Some(id))?;
                }
                self.telegram.set_profile(bot, user, profile.as_deref())?;
                self.snapshot.confirmation = Some("Perfil de Telegram actualizado".into());
            }
            Operation::TelegramAccess(bot, user, access) => {
                self.telegram.set_access(bot, user, access)?;
                self.snapshot.confirmation = Some("Acceso de Telegram actualizado".into());
            }
            Operation::Live(enabled) => {
                let c = self.llm.as_ref().ok_or("Conversación desactivada")?;
                if enabled {
                    let status = self.live.start(
                        c.is_pending() || self.snapshot.turn.is_some(),
                        self.dictation.as_mut(),
                        self.voice.as_ref(),
                        || {
                            let microphone = gennie_transcription::load_settings(&self.state.db)?
                                .microphone_name;
                            c.start_live(gennie_live::audio::codex_transport(microphone))
                        },
                    )?;
                    if self.live.owns_audio() {
                        self.speech_queue.clear();
                        self.narration.clear();
                    }
                    self.snapshot.connection = status.into();
                } else if let Some(status) =
                    self.live
                        .stop(self.dictation.as_mut(), self.voice.as_ref(), || {
                            c.stop_live()
                        })?
                {
                    self.speech_queue.clear();
                    self.narration.clear();
                    self.narrate_turn = false;
                    self.snapshot.connection = status.into();
                }
            }
            Operation::StopResponse(id) => {
                if self
                    .llm
                    .as_ref()
                    .map(|c| c.cancel_turn(&id))
                    .transpose()?
                    .unwrap_or(false)
                {
                    self.snapshot.error = None;
                    self.snapshot.error_recorded = false;
                    self.snapshot.confirmation = None;
                    if let Some(progress) = self.snapshot.turn.as_mut().filter(|t| t.id == id) {
                        progress.stopping = true;
                    }
                    self.speech_queue.clear();
                    self.narration.clear();
                    if let Some(voice) = &self.voice {
                        voice.interrupt()?;
                    }
                }
            }
            Operation::SaveAssignment(id, revision, key, document) => {
                if !self.assignments_enabled {
                    return Err("El módulo de encargos está desactivado".into());
                }
                let document = serde_json::from_str(&document)?;
                match (id, revision) {
                    (None, None) => self.assignments.create(&key, document)?,
                    (Some(id), Some(revision)) => {
                        self.assignments.update(id.parse()?, revision, document)?
                    }
                    _ => return Err("Edición de encargo incompleta".into()),
                };
                self.snapshot.confirmation = Some("Encargo guardado".into());
            }
            Operation::PrepareAssignmentPlugin(id, revision) => {
                if !self.snapshot.assignment_plugin_available {
                    return Err("El constructor de plugins web no está disponible".into());
                }
                let record = self.assignments.get(id.parse()?)?;
                if record.revision != revision {
                    return Err(
                        "El encargo cambió. Recarga su ficha antes de preparar el plugin".into(),
                    );
                }
                if !self.legacy_web {
                    let chat = self
                        .snapshot
                        .selected_id
                        .as_deref()
                        .map(str::parse)
                        .transpose()?;
                    let origin = chat
                        .map(|id| gennie_presence::delegation::origin(&self.state.db, id))
                        .transpose()?
                        .flatten();
                    prepare_boss_assignment(&self.plugins, &record, origin.as_ref())?;
                    self.snapshot.confirmation = Some(
                        "Construcción enviada a Ca2Web Boss. Consulta sus trazas en Empleados."
                            .into(),
                    );
                } else {
                    let chat = self
                        .snapshot
                        .selected_id
                        .as_deref()
                        .ok_or("Selecciona un chat para recibir los avances del constructor")?
                        .parse()?;
                    let result = self
                        .plugins
                        .prepare_assignment(&assignment_for_preparation(&record)?, Some(chat))?;
                    let sources = result["sources"]
                        .as_array()
                        .ok_or("Resultado del constructor inválido")?;
                    let status = if sources.iter().any(|source| source["status"] == "started") {
                        "Preparación iniciada. Los avances llegarán al chat seleccionado"
                    } else if sources
                        .iter()
                        .any(|source| source["status"] == "existing_job")
                    {
                        "Ya hay un trabajo para esa fuente. Consulta Plugins"
                    } else if !sources.is_empty()
                        && sources.iter().all(|source| source["status"] == "ready")
                    {
                        "El método verificado ya está disponible"
                    } else if sources.is_empty() {
                        "El encargo no requiere preparación web"
                    } else {
                        "La preparación web requiere atención. Consulta las fuentes del encargo y los trabajos de Plugins"
                    };
                    self.snapshot.confirmation = Some(status.into());
                }
            }
            Operation::DeleteAssignment(id, revision) => {
                if !self.assignments_enabled {
                    return Err("El módulo de encargos está desactivado".into());
                }
                self.assignments.delete(id.parse()?, revision)?;
            }
            Operation::Select(id) => {
                if self.snapshot.selected_id != id {
                    self.snapshot.reply.clear();
                }
                self.snapshot.selected_id = id;
            }
            Operation::Send(text) => self.submit_message(text, None)?,
            Operation::SendReply(text, id) => self.submit_message(text, Some(id.parse()?))?,
            Operation::SendToAssistant {
                assistant,
                session,
                text,
                quote,
            } => {
                if !assistant_employee(&self.state.db, &assistant)?.enabled {
                    return Err("El asistente está desactivado".into());
                }
                let active = assistants::active_session(&self.state.db, &assistant)?;
                if active.as_ref().is_some_and(|s| s.deleted) {
                    return Err(
                        "Inicia un chat nuevo para continuar después de borrar el anterior".into(),
                    );
                }
                if active.map(|s| s.id.to_string()) != session {
                    return Err("La sesión activa cambió. Revisa el destino antes de enviar".into());
                }
                self.submit_for(
                    Some(assistant),
                    text,
                    quote.map(|id| id.parse()).transpose()?,
                    false,
                )?;
            }
            operation @ (Operation::NewChat | Operation::NewAssistantChat(_)) => {
                if self.snapshot.turn.is_some() {
                    return Err("Gennie aún está terminando la respuesta".into());
                }
                let controller = self.llm.as_ref().ok_or("Conversación desactivada")?;
                let assistant = if let Operation::NewAssistantChat(assistant) = operation {
                    if !assistant_employee(&self.state.db, &assistant)?.enabled {
                        return Err("El asistente está desactivado".into());
                    }
                    controller.new_chat_for(assistant.clone())?;
                    assistant
                } else {
                    controller.new_chat()?;
                    assistants::DEFAULT_ASSISTANT_ID.into()
                };
                self.snapshot.reply_assistant_id = Some(assistant);
                self.snapshot.reply.clear();
                self.speech_queue.clear();
                self.narration.clear();
            }
            Operation::Connect => {
                self.llm
                    .as_ref()
                    .ok_or("Conversación desactivada")?
                    .connect()?;
                self.snapshot.reply_assistant_id = Some(assistants::DEFAULT_ASSISTANT_ID.into());
            }
            Operation::OpenBrowser => self.browser.open()?,
            Operation::RenameAssistant(name) => {
                gennie_employees::avatar::save_profile(
                    &self.state.db,
                    assistants::DEFAULT_ASSISTANT_ID,
                    &name,
                    None,
                )?;
                self.snapshot.confirmation = Some("Nombre del asistente guardado".into());
            }
            Operation::SaveAssistantProfile(name, avatar) => {
                gennie_employees::avatar::save_profile(
                    &self.state.db,
                    assistants::DEFAULT_ASSISTANT_ID,
                    &name,
                    avatar.as_deref(),
                )?;
                self.snapshot.confirmation = Some("Perfil del asistente guardado".into());
            }
            Operation::Rename(id, title) => {
                history::rename(&self.state.db, id.parse()?, &title)?;
                self.snapshot.confirmation = Some("Nombre guardado".into());
            }
            Operation::Delete(id) => {
                history::delete(&self.state.db, id.parse()?)?;
                self.revision
                    .fetch_add(1, std::sync::atomic::Ordering::Release);
                self.snapshot.confirmation = Some("Chat eliminado de Gennie".into());
            }
            Operation::DeleteAll => {
                if self.snapshot.turn.is_some()
                    || self.live.active()
                    || self.llm.as_ref().is_some_and(|llm| llm.is_pending())
                {
                    return Err(
                        "Termina la conversación o el modo en vivo antes de eliminar el historial"
                            .into(),
                    );
                }
                let deleted = history::delete_all(&self.state.db)?;
                self.snapshot.selected_id = None;
                self.snapshot.reply.clear();
                self.snapshot.acknowledged_text = None;
                self.snapshot.reply_assistant_id = None;
                self.snapshot.reply_interruption = None;
                self.snapshot.voice_debug_messages.clear();
                self.last_completed = None;
                self.speech_queue.clear();
                self.narration.clear();
                self.revision
                    .fetch_add(1, std::sync::atomic::Ordering::Release);
                self.snapshot.confirmation =
                    Some(format!("Conversaciones eliminadas de Gennie: {deleted}"));
            }
            Operation::General(settings) => {
                let GeneralSettings {
                    modes,
                    integrations,
                } = settings;
                let mut active: std::collections::BTreeSet<String> = self
                    .modules
                    .iter()
                    .filter(|module| !gennie_configs::INTEGRATIONS.contains(&module.name()))
                    .map(|module| module.name().to_owned())
                    .collect();
                active.extend(
                    integrations
                        .iter()
                        .filter(|(_, on)| **on)
                        .map(|(name, _)| name.clone()),
                );
                if integrations.len() != gennie_configs::INTEGRATIONS.len() {
                    return Err("Recarga la lista completa de integraciones".into());
                }
                registry::validate_active(&self.modules, &active)?;
                gennie_configs::save_general(&self.state.db, modes, &integrations)?;
                self.snapshot.general = Some(self.general_settings()?);
                self.snapshot.confirmation =
                    Some("Configuración general guardada para el próximo arranque".into());
            }
            Operation::Assistant(s) => {
                let llm = self.llm.as_ref().ok_or("Conversación desactivada")?;
                self.plugins.while_builder_idle(|| {
                    let mut bot =
                        gennie_employees::load(&self.state.db, gennie_employees::Role::Bot)?;
                    bot.model = s.model;
                    bot.effort = Some(s.effort);
                    bot.read_files = s.read_files;
                    bot.write_files = s.write_files;
                    bot.run_commands = s.run_commands;
                    bot.local_actions = s.local_actions;
                    llm.save_employee(bot, None).map(|_| ())
                })?;
            }
            Operation::Voice(s) => {
                if self.snapshot.voice_save.pending {
                    return Err("Ya se están guardando los ajustes de voz".into());
                }
                self.voice
                    .as_ref()
                    .ok_or("Voz desactivada")?
                    .save(voice_settings(s))?;
                self.snapshot.voice_save.pending = true;
            }
            Operation::Preview(s) => {
                self.voice
                    .as_ref()
                    .ok_or("Voz desactivada")?
                    .preview(voice_settings(s))?;
            }
            Operation::Dictation(s) => {
                if self.live.owns_audio() {
                    return Err("Finaliza GPT Live antes de guardar los ajustes de dictado".into());
                }
                let c = self.dictation.as_mut().ok_or("Dictado desactivado")?;
                let mut settings = c.settings.clone();
                settings.enabled = s.enabled;
                settings.shortcut = s.shortcut;
                settings.mode = if s.hold {
                    gennie_transcription::Mode::Hold
                } else {
                    gennie_transcription::Mode::Toggle
                };
                settings.unload_seconds = u64::from(s.unload_minutes) * 60;
                settings.microphone_name = s.microphone;
                c.save(settings)?;
                self.snapshot.dictation_save.pending = true;
            }
            Operation::Motion(value) => {
                gennie_configs::save_reduced_motion(&self.state.db, value)?;
                self.snapshot.confirmation = Some("Preferencia guardada".into());
            }
            Operation::Model(model, loaded) => match model {
                LocalModel::Voice => {
                    let c = self.voice.as_ref().ok_or("Voz no disponible")?;
                    if loaded {
                        if !c.settings().enabled {
                            return Err("Activa la voz en Configuración".into());
                        }
                        c.preload()?;
                    } else {
                        self.speech_queue.clear();
                        self.narration.clear();
                        c.interrupt()?;
                    }
                }
                LocalModel::Dictation => {
                    let c = self.dictation.as_mut().ok_or("Dictado no disponible")?;
                    if loaded {
                        if !c.settings.enabled {
                            return Err("Activa el dictado en Configuración".into());
                        }
                        c.prepare();
                    } else {
                        c.cancel();
                    }
                }
            },
            Operation::Prepare => self
                .dictation
                .as_mut()
                .ok_or("Dictado desactivado")?
                .prepare(),
            Operation::Release => self
                .dictation
                .as_mut()
                .ok_or("Dictado desactivado")?
                .cancel(),
            Operation::Authorize => self
                .dictation
                .as_mut()
                .ok_or("Dictado desactivado")?
                .retry_keys(),
            Operation::Stop
            | Operation::Memory(..)
            | Operation::ProposalRequest(..)
            | Operation::EmployeeRequest(..)
            | Operation::BrowserDebug(..)
            | Operation::ReadAssistantAvatar(..) => unreachable!(),
        }
        Ok(())
    }
    fn record_error(&mut self, text: String, provider_error: bool, active: bool) {
        self.snapshot.error = Some(text.clone());
        self.snapshot.error_recorded = false;
        let scoped = active
            && self
                .snapshot
                .reply_assistant_id
                .as_deref()
                .is_some_and(|id| id != assistants::DEFAULT_ASSISTANT_ID);
        let target = if scoped {
            let assistant = self
                .snapshot
                .reply_assistant_id
                .as_deref()
                .expect("ámbito comprobado");
            let Ok(Some(session)) = assistants::active_session(&self.state.db, assistant) else {
                return;
            };
            Some(session.id)
        } else if active {
            history::load_recent(&self.state.db, None)
                .ok()
                .and_then(|h| h.active_id)
                .or_else(|| self.snapshot.selected_id.as_deref()?.parse().ok())
        } else {
            self.snapshot
                .selected_id
                .as_deref()
                .and_then(|id| id.parse().ok())
        };
        match history::record_system_message(
            &self.state.db,
            target,
            &format!("Error: {text}"),
            provider_error,
        ) {
            Ok(true) => {
                self.revision
                    .fetch_add(1, std::sync::atomic::Ordering::Release);
                match self.refresh() {
                    Ok(()) => self.snapshot.error_recorded = true,
                    Err(error) => {
                        self.snapshot.error = Some(format!(
                            "{text}. No se pudo leer el aviso guardado: {error}"
                        ))
                    }
                }
            }
            Ok(false) => {}
            Err(error) => {
                self.snapshot.error = Some(format!("{text}. No se pudo guardar el aviso: {error}"))
            }
        }
    }
    fn observe_speech(
        &mut self,
        id: &str,
        event: gennie_llm::SpeechEvent,
        errors: &mut Vec<(String, bool)>,
    ) -> bool {
        if self.snapshot.turn.as_ref().is_none_or(|t| t.id != id) {
            return false;
        }
        let mut refresh = false;
        use gennie_llm::SpeechEvent;
        match event {
            SpeechEvent::Connecting => self.snapshot.connection = "Conectando…".into(),
            SpeechEvent::Connected => self.snapshot.connection = "Conectado".into(),
            SpeechEvent::Delta(text) => {
                self.snapshot.reply.push_str(&text);
                if self.narrate_turn && !self.voice_rewrite && !self.voice_suppressed {
                    self.speech_queue.extend(
                        self.narration
                            .push(&text)
                            .into_iter()
                            .map(|text| (text, false)),
                    );
                }
            }
            SpeechEvent::Complete(text) => {
                self.last_completed = Some(text.clone());
                if self.narrate_turn && !self.voice_rewrite && !self.voice_suppressed {
                    if self.snapshot.reply.is_empty() {
                        self.speech_queue.push_back((text, false));
                    } else if let Some(last) = self.narration.finish() {
                        self.speech_queue.push_back((last, false));
                    }
                }
                self.snapshot.reply.clear();
                self.snapshot.reply_interruption = None;
            }
            SpeechEvent::Spoken { text, adapted } => {
                if !self.narrate_turn || self.voice_suppressed {
                    return refresh;
                }
                if !adapted {
                    self.speech_queue.push_back((text, false));
                } else {
                    self.speech_queue.push_back((text, true));
                }
            }
            SpeechEvent::VoiceDebug { message_id, text } => {
                if self.snapshot.voice_debug_messages.len() == 64 {
                    self.snapshot.voice_debug_messages.remove(0);
                }
                self.snapshot.voice_debug_messages.push(VoiceDebugMessage {
                    message_id: message_id.to_string(),
                    text,
                });
            }
            SpeechEvent::UserSaved(text) => {
                self.snapshot.acknowledged_text = Some(text);
                self.snapshot.acknowledgement = self.snapshot.acknowledgement.wrapping_add(1);
            }
            SpeechEvent::Interrupted {
                text,
                saved,
                reason,
            } => {
                self.speech_queue.clear();
                self.narration.clear();
                if let Some(voice) = &self.voice {
                    let _ = voice.interrupt();
                }
                self.last_completed = None;
                self.failed_turn = false;
                if saved {
                    self.snapshot.reply.clear();
                    self.snapshot.reply_interruption = None;
                } else {
                    self.snapshot.reply = text;
                    self.snapshot.reply_interruption = Some(message_interruption(reason));
                    errors.push((
                        "No se pudo guardar la respuesta interrumpida; el texto sigue visible"
                            .into(),
                        false,
                    ));
                }
                refresh = true;
            }
            SpeechEvent::HistoryWarning(text) => errors.push((text, false)),
            SpeechEvent::Finished {
                cancelled,
                error,
                error_recorded,
            } => {
                self.snapshot.turn = None;
                refresh = true;
                if cancelled {
                    self.snapshot.connection = "Sin conectar".into();
                    self.snapshot.confirmation = Some("Respuesta detenida".into());
                    self.speech_queue.clear();
                    self.narration.clear();
                    if let Some(voice) = &self.voice {
                        let _ = voice.interrupt();
                    }
                } else if let Some(error) = error {
                    self.snapshot.connection = "Sin conectar".into();
                    self.failed_turn = true;
                    errors.push((error, error_recorded));
                }
            }
        }
        refresh
    }
    fn observe_dictation_event(
        &mut self,
        event: gennie_transcription::Event,
        dictated: &mut Vec<String>,
        errors: &mut Vec<(String, bool)>,
    ) {
        use gennie_transcription::Event::*;
        match event {
            Text {
                text,
                finalized: true,
            } => dictated.push(text),
            DictationRequested => {
                self.voice_suppressed = true;
                self.speech_queue.clear();
                self.narration.clear();
                if let Some(v) = &self.voice {
                    let _ = v.interrupt();
                    let _ = v.preload();
                }
            }
            NoSpeech(e) => {
                self.voice_suppressed = false;
                errors.push((e, false));
            }
            Error(e) => errors.push((e, false)),
            Saved => {
                self.snapshot.dictation_save.complete(None);
                self.snapshot.confirmation = Some("Ajustes de dictado guardados".into());
            }
            SaveFailed(error) => {
                self.snapshot.dictation_save.complete(Some(error.clone()));
                errors.push((error, false));
            }
            _ => {}
        }
    }
    fn tick(&mut self) {
        let mut dirty = self.refresh_telegram();
        let running_employees = self.employee_traces.running_employees();
        if running_employees != self.snapshot.running_employee_ids {
            self.snapshot.running_employee_ids = running_employees;
            dirty = true;
        }
        dirty |= self.snapshot.models != self.model_info();
        let mut refresh_history = false;
        let mut errors = Vec::new();
        let mut dictated = Vec::new();
        if self.browser.take_restore_warning() {
            errors.push(("No se pudo restaurar la ventana de Gennie Web. Abre el navegador para intentar recuperarla.".into(), false));
            dirty = true;
        }
        if self.browser.take_cleanup_warning() {
            errors.push(("Hay una tarea web pendiente de cerrar; Gennie Web se restaurará cuando pueda liberarse.".into(), false));
            dirty = true;
        }
        if !self.live.owns_audio()
            && let Some(c) = &mut self.dictation
        {
            let events = c.tick();
            if self.snapshot.dictation_status != c.settings_status {
                dirty = true;
            }
            for event in events {
                self.observe_dictation_event(event, &mut dictated, &mut errors);
                dirty = true;
            }
        }
        for text in dictated {
            if let Err(error) = self.submit_for(None, text, None, self.live.narrates_locally()) {
                errors.push((error.to_string(), false));
            }
        }
        if let Some(c) = &self.llm {
            let events = c.poll();
            let pending = c.is_pending();
            for event in events {
                use gennie_llm::Event::*;
                match event {
                    LiveStatus(status) => {
                        self.snapshot.connection = status;
                        refresh_history = true;
                    }
                    Connected => self.snapshot.connection = "Conectado".into(),
                    Connecting => self.snapshot.connection = "Conectando…".into(),
                    Disconnected(_) => {
                        self.snapshot.connection = "Sin conectar".into();
                    }
                    DelegationMessage { .. } => {}
                    Speech { id, event } => {
                        refresh_history |= self.observe_speech(&id, event, &mut errors);
                    }
                    NewChatReady => {
                        if self
                            .snapshot
                            .reply_assistant_id
                            .as_deref()
                            .is_none_or(|id| id == assistants::DEFAULT_ASSISTANT_ID)
                        {
                            self.snapshot.selected_id = None;
                        }
                        self.snapshot.confirmation = Some("Nuevo chat preparado".into());
                        refresh_history = true;
                    }
                    SettingsSaved(_) => {
                        self.snapshot.confirmation = Some("Ajustes del asistente guardados".into())
                    }
                    Failed(e) => {
                        errors.push((e, true));
                        self.failed_turn = true;
                    }
                    HistoryWarning(e) | SettingsSaveFailed(e) => {
                        errors.push((e, false));
                    }
                }
                dirty = true;
            }
            if self.live.reconcile(pending) {
                refresh_history = true;
                dirty = true;
            }
            if (pending || self.snapshot.turn.is_some()) != self.snapshot.busy {
                dirty = true;
            }
        }
        if self.live.owns_audio() {
            self.speech_queue.clear();
            self.narration.clear();
        }
        if self.voice.is_none() {
            self.speech_queue.clear();
        }
        if let Some(c) = &self.voice {
            while let Some((text, adapted)) = self.speech_queue.front() {
                let speech = if *adapted {
                    text.clone()
                } else {
                    gennie_tts::speech_text(text)
                };
                match c.speak(&speech) {
                    Ok(_) => {
                        self.speech_queue.pop_front();
                    }
                    Err(_) => break,
                }
            }
            for event in c.poll() {
                use gennie_tts::Event::*;
                match event {
                    Saved(_) => {
                        self.snapshot.voice_save.complete(None);
                        self.snapshot.confirmation = Some("Ajustes de voz guardados".into());
                    }
                    SaveFailed(e) => {
                        self.snapshot.voice_save.complete(Some(e.clone()));
                        errors.push((e, false));
                    }
                    Failed(_, e) | PreloadFailed(e) => {
                        errors.push((e, false));
                    }
                    _ => {}
                }
                dirty = true;
            }
            let status = format!("{:?}", c.model_status());
            if status != self.snapshot.voice_status {
                self.snapshot.voice_status = status;
                dirty = true;
            }
        }
        for (error, provider_error) in errors {
            self.record_error(error, provider_error, true);
        }
        let history_changed =
            self.observed != self.revision.load(std::sync::atomic::Ordering::Acquire);
        let assignments_changed = self.assignments_observed != self.assignments.revision();
        let plugins_changed = self.plugins_observed != self.plugins.revision();
        self.plugins_observed = self.plugins.revision();
        dirty |= history_changed || assignments_changed || plugins_changed;
        if dirty {
            if history_changed || assignments_changed || refresh_history || plugins_changed {
                if let Err(e) = self.refresh() {
                    self.snapshot.error = Some(e.to_string());
                    self.snapshot.error_recorded = false;
                }
            } else {
                self.refresh_controls();
            }
            self.publish();
        }
    }
    fn publish(&mut self) {
        self.snapshot.live_active = self.live.active();
        if let Ok(mut current) = CURRENT.lock() {
            *current = Some(Arc::new(self.snapshot.clone()));
        }
    }
    fn close(&mut self) -> Result<()> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        if let Some(control) = &self.execution_control {
            control.request_stop();
        }
        if let Some(mut c) = self.dictation.take() {
            c.cancel();
        }
        self.llm.take();
        self.voice.take();
        if let Some(runner) = &self.executions {
            runner.wait_for_running_execution(Duration::from_secs(5));
        }
        let result = startup::stop_all(&self.modules, &self.started, &self.state);
        let mcp_result = self.mcp.take().map(|mut mcp| mcp.stop()).unwrap_or(Ok(()));
        let ingress = self
            .execution_control
            .take()
            .map(|c| c.close_ingress())
            .unwrap_or(Ok(()));
        let executions = self
            .executions
            .take()
            .map(|mut r| r.join())
            .unwrap_or(Ok(()));
        ingress
            .and(result)
            .and(executions)
            .and(mcp_result)
            .and(self.state.db.close())
    }
}
impl Drop for Backend {
    fn drop(&mut self) {
        if let Err(e) = self.close() {
            eprintln!("event=backend_shutdown_failed error={e}");
        }
    }
}
pub(crate) fn telegram_settings(
    db: &Database,
    profile: Option<&str>,
) -> Result<gennie_llm::Settings> {
    if let Some(id) = profile {
        let selected = gennie_employees::load_by_id(db, id)?;
        if selected.is_base() {
            return Err("Selecciona un empleado dedicado a Telegram".into());
        }
        gennie_employees::runtime_settings_by_id(db, id)
    } else {
        gennie_employees::runtime_settings(db, gennie_employees::Role::Bot)
    }
}

fn voice_settings(s: VoiceSettings) -> gennie_tts::Settings {
    gennie_tts::Settings {
        provider: s.provider,
        inworld_voice: s.inworld_voice,
        inworld_model: s.inworld_model,
        inworld_language: s.inworld_language,
        inworld_delivery: s.inworld_delivery,
        inworld_normalization: s.inworld_normalization,
        enabled: s.enabled,
        voice: s.voice,
        speed_percent: s.speed_percent,
        unload_seconds: s.unload_minutes.map(|n| u64::from(n) * 60),
    }
}

// La distribución usa datos de usuario; el lanzador de desarrollo pasa el .env del checkout.
fn desktop_config(env_file: &str) -> Result<gennie_config::Config> {
    if !env_file.is_empty() || std::env::var_os("GENNIE_DATABASE_PATH").is_some() {
        return gennie_config::Config::load(Path::new(env_file))
            .map(|(config, _)| resolve_config_path(config, env_file));
    }
    let home = std::env::var_os("HOME").ok_or("No se pudo localizar el directorio de usuario")?;
    let root = if cfg!(target_os = "macos") {
        Path::new(&home).join("Library/Application Support/Gennie")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|path| Path::new(path).is_absolute())
            .map_or_else(
                || Path::new(&home).join(".local/share"),
                std::path::PathBuf::from,
            )
            .join("gennie")
    };
    let path = root.join("gennie.sqlite3");
    let mut values = std::collections::BTreeMap::new();
    values.insert(
        "GENNIE_DATABASE_PATH".into(),
        path.to_string_lossy().into_owned(),
    );
    if let Ok(timeout) = std::env::var("GENNIE_DB_BUSY_TIMEOUT_MS") {
        values.insert("GENNIE_DB_BUSY_TIMEOUT_MS".into(), timeout);
    }
    gennie_config::Config::from_values(&values)
}

fn resolve_config_path(mut config: gennie_config::Config, env_file: &str) -> gennie_config::Config {
    if !env_file.is_empty()
        && config.database_path.is_relative()
        && let Some(parent) = Path::new(env_file).parent()
    {
        config.database_path = parent.join(&config.database_path);
    }
    config
}

fn assignment_for_preparation(record: &gennie_assignments::Record) -> Result<serde_json::Value> {
    let mut value = serde_json::to_value(record)?;
    if let Some(plan) = &record.document.monitoring {
        value["monitoring_fields"] = serde_json::to_value(plan.required_fields())?;
    }
    Ok(value)
}

fn boss_assignment_source(
    record: &gennie_assignments::Record,
    index: usize,
) -> Result<gennie_plugins::BossAssignment> {
    use gennie_assignments::{AppKind, Route, Status};
    let scope = record
        .document
        .authorization
        .as_ref()
        .filter(|auth| auth.allowed_routes.contains(&Route::Web))
        .ok_or("El Encargo necesita autorización web")?;
    if record.document.status != Status::Active {
        return Err("El Encargo debe estar activo".into());
    }
    let app = record
        .document
        .applications
        .get(index)
        .filter(|app| app.kind == AppKind::Web)
        .ok_or("No existe esa fuente web en el Encargo")?;
    let (origin, entry) = app
        .url
        .as_deref()
        .and_then(gennie_plugins::BossAssignment::web_source)
        .ok_or("Falta la dirección oficial de la aplicación web")?;
    let mut objective = format!(
        "Encargo: {}\nResultado solicitado: {}\nFuente: {}\nPunto de entrada: {entry}\nAlcance autorizado: {}",
        record.document.title, record.document.description, app.name, scope.scope
    );
    if let Some(monitoring) = &record.document.monitoring {
        use std::fmt::Write;
        let _ = write!(
            objective,
            "\nPara el seguimiento, delega una lectura completa con contrato monitoring, identidad estable por {} y campos {}. La rutina devuelve items y complete. No declare cobertura completa si no pudo observar todo el ámbito.",
            monitoring.source.identity_field,
            monitoring
                .required_fields()
                .into_iter()
                .collect::<Vec<_>>()
                .join(", ")
        );
        for condition in &monitoring.conditions {
            if let gennie_assignments::monitoring::Condition::Deadline {
                due_at_field,
                status_field,
                pending_value,
                ..
            } = condition
            {
                let pending = serde_json::to_string(pending_value)?;
                let _ = write!(
                    objective,
                    "\nPara los vencimientos, {status_field} debe valer exactamente {pending} en los elementos pendientes. En {due_at_field} devuelve null si no hay fecha, {{\"date\":\"AAAA-MM-DD\"}} para día completo, o fecha y hora ISO 8601 con la precisión observada. La hora sin desplazamiento se interpreta en {}. Consulta la ficha si el listado solo muestra fechas relativas.",
                    record.document.timezone
                );
            }
        }
    }
    Ok(gennie_plugins::BossAssignment {
        instance_id: record.instance_id.clone(),
        assignment_id: record.id,
        revision: record.revision,
        source: u32::try_from(index)?,
        origin,
        objective,
    })
}

// Incluso una preparación repetida puede devolver un trabajo terminado. El chat solo
// necesita su recibo y el estado, sin trazas, candidatos ni actividad del navegador.
fn boss_progress(job: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "job_id":job["job_id"], "assignment_id":job["assignment_id"],
        "revision":job["revision"], "source":job["source"], "plugin_id":job["plugin_id"],
        "status":job["status"], "check":job["generation"]["check"]["status"], "detail":job["detail"]
    })
}

fn prepare_boss_assignment(
    plugins: &gennie_plugins::Controller,
    record: &gennie_assignments::Record,
    chat: Option<&gennie_llm::delegation::Origin>,
) -> Result<serde_json::Value> {
    prepare_boss_request(plugins, record, chat, false)
}
fn prepare_boss_request(
    plugins: &gennie_plugins::Controller,
    record: &gennie_assignments::Record,
    chat: Option<&gennie_llm::delegation::Origin>,
    activate: bool,
) -> Result<serde_json::Value> {
    if activate {
        boss_monitoring::requested(record)?;
    }
    let sources = record
        .document
        .applications
        .iter()
        .enumerate()
        .filter(|(_, app)| app.kind == gennie_assignments::AppKind::Web)
        .map(|(index, _)| boss_assignment_source(record, index))
        .collect::<Result<Vec<_>>>()?;
    if sources.is_empty() {
        return Err("El Encargo necesita una aplicación web".into());
    }
    let jobs = sources
        .iter()
        .map(|source| {
            plugins
                .enqueue_boss_with_monitoring(source, chat, activate)
                .map(|job| boss_progress(&job))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(
        serde_json::json!({"builder":"ca2web_boss","jobs":jobs,"execution_enabled":false,"activation_pending":activate && jobs.iter().any(|j|j["status"]=="queued" || j["status"]=="running")}),
    )
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;
