//! Contrato del escritorio: datos propios, sin objetos UI ni conexiones SQL.
use crate::runtime::{self, Operation};
pub use gennie_telegram::{Access as TelegramAccess, Overview as TelegramOverview};
use std::sync::Arc;

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct AssistantSettings {
    pub model: String,
    pub effort: String,
    pub read_files: bool,
    pub write_files: bool,
    pub run_commands: bool,
    pub local_actions: bool,
}
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct VoiceSettings {
    pub provider: String,
    pub inworld_voice: String,
    pub inworld_model: String,
    pub inworld_language: String,
    pub inworld_delivery: String,
    pub inworld_normalization: String,
    pub enabled: bool,
    pub voice: String,
    pub speed_percent: u32,
    pub unload_minutes: Option<u32>,
}
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct DictationSettings {
    pub enabled: bool,
    pub shortcut: String,
    pub hold: bool,
    pub unload_minutes: u32,
    pub microphone: Option<String>,
}
#[derive(Clone, Debug, Default)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub updated_at: String,
    pub last_message: Option<String>,
}
#[derive(Clone, Debug, Default)]
pub struct AssistantProfile {
    pub id: String,
    pub name: String,
    pub avatar_revision: Option<String>,
}
#[derive(Clone, Debug, serde::Serialize)]
pub struct AssistantChat {
    pub id: String,
    pub name: String,
    pub avatar_revision: Option<String>,
    pub enabled: bool,
    pub active_id: Option<String>,
    pub active_session_started_at: Option<String>,
    pub active_session_empty: bool,
    pub active_chat_deleted: bool,
    pub last_message: Option<String>,
    pub updated_at: Option<String>,
}
#[derive(Clone, Debug)]
pub struct ChatCursor {
    pub message_id: String,
    pub created_at: String,
}
#[derive(Clone, Debug)]
pub struct ReplyQuote {
    pub source_message_id: Option<String>,
    pub speaker: String,
    pub text: String,
    pub created_at: String,
    pub truncated: bool,
}
#[derive(Clone, Debug)]
pub struct ToolCall {
    pub call_id: String,
    pub server: String,
    pub tool: String,
    pub plugin_id: Option<String>,
    pub function_name: Option<String>,
    pub display_name: Option<String>,
    pub operation: Option<String>,
    pub outcome: ToolCallOutcome,
    pub detail: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Clone, Copy, Debug)]
pub enum ToolCallOutcome {
    Running,
    Completed,
    Failed,
    Unknown,
}
#[derive(Clone, Debug)]
pub struct DelegationCall {
    pub job_id: String,
    pub source_sequence: String,
    pub plugin_id: String,
}
#[derive(Clone, Debug)]
pub struct ExecutionCall {
    pub state: String,
    pub assignment_id: String,
    pub instance_id: String,
    pub policy_id: String,
    pub policy_revision: u32,
    pub run_id: String,
    pub novelty: Option<gennie_llm::notices::Novelty>,
}
#[derive(Clone, Debug)]
pub struct ChatEntry {
    pub id: String,
    pub conversation_id: String,
    pub session_started_at: String,
    pub starts_session: bool,
    pub external_channel: bool,
    pub quote: Option<ReplyQuote>,
    pub tools: Vec<ToolCall>,
    pub delegation: Option<DelegationCall>,
    pub execution: Option<ExecutionCall>,
    pub message: Message,
}
#[derive(Clone, Debug)]
pub struct ChatPage {
    pub messages: Vec<ChatEntry>,
    pub before: Option<ChatCursor>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageInterruption {
    Cancelled,
    Failed,
}
#[derive(Clone, Debug)]
pub struct TurnProgress {
    pub id: String,
    pub stopping: bool,
}
#[derive(Clone, Debug, Default)]
pub struct Message {
    pub interruption: Option<MessageInterruption>,
    pub speaker: String,
    pub text: String,
    pub created_at: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalModel {
    Voice,
    Dictation,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelState {
    Unavailable,
    Disabled,
    Unloaded,
    Downloading,
    Loading,
    Ready,
    Failed,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelInfo {
    pub model: LocalModel,
    pub state: ModelState,
    pub unload_minutes: Option<u32>,
    pub detail: Option<String>,
}

#[derive(Clone, Debug)]
pub struct AssignmentRecord {
    /// Fecha persistida más cercana de una política activa y vigente; no garantiza ejecución.
    pub next_execution_at: Option<String>,
    pub instance_id: Option<String>,
    /// Resolución técnica actual; no forma parte del documento editable ni prueba ejecución.
    pub method_resolution: Option<String>,
    pub id: String,
    pub revision: u32,
    /// Documento JSON validado por el módulo assignments; el frontend solo lo presenta/edita.
    pub document: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct SettingsReceipt {
    pub revision: u64,
    pub pending: bool,
    pub error: Option<String>,
}
impl SettingsReceipt {
    pub(crate) fn complete(&mut self, error: Option<String>) {
        self.revision = self.revision.wrapping_add(1);
        self.pending = false;
        self.error = error;
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneralSettings {
    pub modes: gennie_configs::Modes,
    pub integrations: std::collections::BTreeMap<String, bool>,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub general: Option<GeneralSettings>,
    pub chat_available: bool,
    pub browser_available: bool,
    pub plugins_available: bool,
    pub tool_plugins: Vec<gennie_tools::CatalogueEntry>,
    pub running_employee_ids: Vec<String>,
    pub live_available: bool,
    pub live_local: bool,
    pub turn: Option<TurnProgress>,
    pub live_active: bool,
    pub reply_interruption: Option<MessageInterruption>,
    pub execution_revision: Option<String>,
    pub assignments: Vec<AssignmentRecord>,
    pub timezone: String,
    pub assignments_enabled: bool,
    pub assignment_plugin_available: bool,
    pub models: Vec<ModelInfo>,
    pub assistant_profile: Option<AssistantProfile>,
    pub history_revision: String,
    pub assistant_chats: Vec<AssistantChat>,
    pub reply_assistant_id: Option<String>,
    pub conversations: Vec<Conversation>,
    pub messages: Vec<Message>,
    pub selected_id: Option<String>,
    pub active_id: Option<String>,
    pub active_chat_deleted: bool,
    pub active_session_started_at: Option<String>,
    pub busy: bool,
    pub connection: String,
    pub reply: String,
    pub error: Option<String>,
    pub error_recorded: bool,
    pub confirmation: Option<String>,
    pub acknowledged_text: Option<String>,
    pub acknowledgement: u32,
    pub dictation_save: SettingsReceipt,
    pub voice_save: SettingsReceipt,
    pub telegram: TelegramOverview,
    pub dictation_status: String,
    pub voice_status: String,
    pub voice_debug_messages: Vec<VoiceDebugMessage>,
    pub assistant: Option<AssistantSettings>,
    pub dictation: Option<DictationSettings>,
    pub voice: Option<VoiceSettings>,
    pub reduced_motion: bool,
}

#[derive(Clone, Debug)]
pub struct VoiceDebugMessage {
    pub message_id: String,
    pub text: String,
}

pub fn initialize(env_file: String, helper_path: String) -> Result<Snapshot, String> {
    runtime::start(env_file, helper_path, true)
}
pub fn initialize_web(env_file: String, helper_path: String) -> Result<Snapshot, String> {
    runtime::start(env_file, helper_path, false)
}
pub use gennie_telegram::live_relay::{
    PeerAction as TelegramVoiceAction, Relay as TelegramVoiceRelay,
    RelayError as TelegramVoiceError,
};
pub fn web_voice_relay() -> Result<Option<Arc<TelegramVoiceRelay>>, String> {
    runtime::web_voice_relay()
}
/// Compone el acceso del dashboard con la misma conexión del coordinador.
pub fn web_auth() -> Result<gennie_auth::Auth, String> {
    runtime::web_auth()
}
pub fn snapshot() -> Result<Arc<Snapshot>, String> {
    runtime::snapshot()
}
pub fn select_conversation(id: Option<String>) -> Result<Snapshot, String> {
    runtime::request(Operation::Select(id))
}
/// Lectura acotada independiente de la selección y del contexto del proveedor.
pub fn load_chat_page(before: Option<ChatCursor>) -> Result<ChatPage, String> {
    load_assistant_chat_page(None, before)
}
pub fn load_assistant_chat_page(
    assistant: Option<String>,
    before: Option<ChatCursor>,
) -> Result<ChatPage, String> {
    runtime::read_chat_page(assistant, before)
}
pub fn rename_assistant(name: String) -> Result<Snapshot, String> {
    runtime::request(Operation::RenameAssistant(name))
}
/// None conserva la imagen; bytes vacíos restauran el pingüino. Guardado atómico.
pub fn save_assistant_profile(name: String, avatar: Option<Vec<u8>>) -> Result<Snapshot, String> {
    runtime::request(Operation::SaveAssistantProfile(name, avatar))
}
pub fn load_assistant_avatar(revision: String) -> Result<Vec<u8>, String> {
    load_employee_avatar(None, revision)
}
pub fn load_employee_avatar(
    assistant: Option<String>,
    revision: String,
) -> Result<Vec<u8>, String> {
    runtime::read_assistant_avatar(assistant, revision)
}
/// Prepara una previsualización local sin modificar datos ni abrir archivos.
pub fn prepare_assistant_avatar(image: Vec<u8>) -> Result<Vec<u8>, String> {
    gennie_employees::avatar::normalize(&image).map_err(|e| e.to_string())
}
pub fn send_message(text: String) -> Result<Snapshot, String> {
    runtime::request(Operation::Send(text))
}
pub fn reply_to_message(text: String, source_message_id: String) -> Result<Snapshot, String> {
    runtime::request(Operation::SendReply(text, source_message_id))
}
/// Solicita detener únicamente esta identidad; el resultado llega en el próximo estado publicado.
pub fn stop_response(turn_id: String) -> Result<(), String> {
    if turn_id.is_empty() || turn_id.len() > 200 {
        return Err("Identidad de respuesta inválida".into());
    }
    runtime::request(Operation::StopResponse(turn_id)).map(|_| ())
}
pub fn new_chat() -> Result<Snapshot, String> {
    runtime::request(Operation::NewChat)
}
pub fn new_assistant_chat(assistant: String) -> Result<Snapshot, String> {
    runtime::request(Operation::NewAssistantChat(assistant))
}
pub fn send_to_assistant(
    assistant: String,
    session: Option<String>,
    text: String,
    quote: Option<String>,
) -> Result<Snapshot, String> {
    runtime::request(Operation::SendToAssistant {
        assistant,
        session,
        text,
        quote,
    })
}
pub fn connect() -> Result<Snapshot, String> {
    runtime::request(Operation::Connect)
}
pub fn open_browser() -> Result<Snapshot, String> {
    runtime::request(Operation::OpenBrowser)
}

#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum BrowserDebugRequest {
    List {
        failures: bool,
        plugin: Option<String>,
        job: Option<i64>,
    },
    Set {
        enabled: bool,
    },
    Image {
        id: String,
    },
}

pub fn browser_debug(request: BrowserDebugRequest) -> Result<serde_json::Value, String> {
    runtime::browser_debug(request)
}
pub fn rename_conversation(id: String, title: String) -> Result<Snapshot, String> {
    runtime::request(Operation::Rename(id, title))
}
pub fn delete_conversation(id: String) -> Result<Snapshot, String> {
    runtime::request(Operation::Delete(id))
}
pub fn delete_all_conversations() -> Result<Snapshot, String> {
    runtime::request(Operation::DeleteAll)
}
pub fn set_telegram_access(
    bot_id: i64,
    user_id: i64,
    access: TelegramAccess,
) -> Result<Snapshot, String> {
    runtime::request(Operation::TelegramAccess(bot_id, user_id, access))
}

pub fn set_telegram_profile(
    bot_id: i64,
    user_id: i64,
    profile_id: Option<String>,
) -> Result<Snapshot, String> {
    runtime::request(Operation::TelegramProfile(bot_id, user_id, profile_id))
}

pub fn save_assistant(settings: AssistantSettings) -> Result<Snapshot, String> {
    runtime::request(Operation::Assistant(settings))
}
pub fn save_voice(settings: VoiceSettings) -> Result<Snapshot, String> {
    runtime::request(Operation::Voice(settings))
}
pub fn preview_voice(settings: VoiceSettings) -> Result<Snapshot, String> {
    runtime::request(Operation::Preview(settings))
}
pub fn save_dictation(settings: DictationSettings) -> Result<Snapshot, String> {
    runtime::request(Operation::Dictation(settings))
}
pub fn save_reduced_motion(value: bool) -> Result<Snapshot, String> {
    runtime::request(Operation::Motion(value))
}
pub fn prepare_dictation() -> Result<Snapshot, String> {
    runtime::request(Operation::Prepare)
}
pub fn release_dictation() -> Result<Snapshot, String> {
    runtime::request(Operation::Release)
}
pub fn authorize_shortcut() -> Result<Snapshot, String> {
    runtime::request(Operation::Authorize)
}
pub fn microphones() -> Result<Vec<String>, String> {
    gennie_transcription::input_devices().map_err(|e| e.to_string())
}
pub fn shutdown() -> Result<(), String> {
    runtime::stop()
}

pub fn set_model_loaded(model: LocalModel, loaded: bool) -> Result<Snapshot, String> {
    runtime::request(Operation::Model(model, loaded))
}

/// RSS del proceso propio del modelo. Solo se consulta por petición explícita.
pub fn model_memory_bytes(model: LocalModel) -> Result<Option<u64>, String> {
    runtime::model_memory(model)
}

/// Registra o sustituye un plan. No programa ejecuciones ni notificaciones.
pub fn save_assignment(
    id: Option<String>,
    expected_revision: Option<u32>,
    request_key: String,
    document: String,
) -> Result<Snapshot, String> {
    runtime::request(Operation::SaveAssignment(
        id,
        expected_revision,
        request_key,
        document,
    ))
}

/// Elimina el encargo únicamente si su revisión sigue vigente.
pub fn prepare_assignment_plugin(id: String, revision: u32) -> Result<Snapshot, String> {
    runtime::request(runtime::Operation::PrepareAssignmentPlugin(id, revision))
}

pub fn delete_assignment(id: String, expected_revision: u32) -> Result<Snapshot, String> {
    runtime::request(Operation::DeleteAssignment(id, expected_revision))
}

/// Selección humana y revisión de borradores; no ejecuta ni activa encargos.
pub fn assignment_proposal_request(request: String) -> Result<String, String> {
    runtime::proposal_request(request)
}

/// Configuración humana y consulta del diario de ejecuciones explícitas.
pub fn execution_request(request: String) -> Result<String, String> {
    runtime::execution_request(request)
}

/// Catálogo, constructor aislado y pruebas manuales; sin ejecución periódica.
pub fn plugin_request(request: String) -> Result<String, String> {
    runtime::plugin_request(request)
}

/// Configuración de instancias por rol; no inicia modelos ni trabajos.
pub fn employee_request(request: String) -> Result<String, String> {
    runtime::employee_request(request)
}

/// Inicia o cierra la conversación Live con audio enviado a OpenAI.
pub fn save_general(settings: GeneralSettings) -> Result<Snapshot, String> {
    runtime::request(runtime::Operation::General(settings))
}

pub fn set_live(enabled: bool) -> Result<Snapshot, String> {
    runtime::request(Operation::Live(enabled))
}
