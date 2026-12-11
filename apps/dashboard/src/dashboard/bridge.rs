use base64::{Engine as _, engine::general_purpose::STANDARD};
use gennie_backend::api::{self, ChatCursor, MessageInterruption, Snapshot, TelegramAccess};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum Command {
    Snapshot,
    SourceLogo {
        source: super::logos::Source,
    },
    History {
        assistant: Option<String>,
        before: Option<Cursor>,
    },
    SelectChat {
        id: String,
    },
    NewChat {
        assistant: Option<String>,
    },
    RenameChat {
        id: String,
        title: String,
    },
    DeleteChat {
        id: String,
    },
    DeleteAllChats {
        confirmed: bool,
    },
    SaveAssignment {
        id: Option<String>,
        revision: Option<u32>,
        request_key: String,
        document: Value,
    },
    DeleteAssignment {
        id: String,
        revision: u32,
    },
    PrepareAssignment {
        id: String,
        revision: u32,
    },
    SaveGeneral {
        settings: api::GeneralSettings,
    },
    SaveVoice {
        settings: api::VoiceSettings,
    },
    PreviewVoice {
        settings: api::VoiceSettings,
    },
    SetModel {
        model: Model,
        loaded: bool,
    },
    SaveMotion {
        enabled: bool,
    },
    SetTelegramProfile {
        bot: String,
        user: String,
        profile: Option<String>,
    },
    EmployeeChange {
        change: EmployeeChange,
    },
    PluginChange {
        change: PluginChange,
    },
    AssignmentPolicyChange {
        change: Value,
    },
    AssignmentProposalChange {
        change: Value,
    },
    AssignmentPolicies {
        id: String,
    },
    ProactivityActivity,
    AssignmentProposals {
        id: String,
        archived: bool,
    },
    Send {
        assistant: Option<String>,
        text: String,
        quote: Option<String>,
        selected: Option<String>,
    },
    Stop {
        turn: String,
    },
    Connect,
    Plugins,
    Employees,
    OpenBrowser,
    BrowserDebug {
        request: api::BrowserDebugRequest,
    },
    AssistantAvatar {
        assistant: Option<String>,
        revision: String,
    },
    SetTelegramAccess {
        bot: String,
        user: String,
        access: Access,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Model {
    Voice,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum EmployeeChange {
    Create {
        profile: Value,
    },
    Save {
        profile: Value,
        avatar: Option<String>,
    },
    Remove {
        id: String,
        revision: i64,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum PluginChange {
    Delete {
        plugin_id: String,
        expected_revision: i64,
    },
    Save {
        manifest: Value,
        expected_revision: i64,
    },
    Export {
        plugin_id: String,
        expected_revision: i64,
    },
    Import {
        package: Value,
        new_id: String,
    },
    McpGet {
        server_id: String,
    },
    McpDelete {
        server_id: String,
        expected_revision: i64,
    },
    McpSave {
        specification: Value,
        expected_revision: i64,
    },
    McpPermissions {
        server_id: String,
        expected_revision: i64,
        allowed_tools: Vec<String>,
        enabled: bool,
    },
    McpConnect {
        server_id: String,
        expected_revision: i64,
    },
    McpDisconnect {
        server_id: String,
    },
    Prepare {
        plugin_id: String,
        expected_revision: i64,
        function_name: String,
        arguments: Value,
    },
    Verify {
        plugin_id: String,
        expected_revision: i64,
        function_name: String,
        arguments: Value,
    },
    Run {
        plugin_id: String,
        expected_revision: i64,
        function_name: String,
        arguments: Value,
    },
    WebReconcile {
        plugin_id: String,
        attempt_id: i64,
        expected_revision: i64,
        resolution: String,
    },
    WebCloseUnconfirmed {
        plugin_id: String,
        attempt_id: i64,
        expected_revision: i64,
    },
    McpPrepare {
        server_id: String,
        expected_revision: i64,
        tool: String,
        arguments: Value,
    },
    McpRun {
        server_id: String,
        expected_revision: i64,
        tool: String,
        arguments: Value,
    },
    McpReconcile {
        server_id: String,
        attempt_id: i64,
        expected_revision: i64,
        resolution: String,
    },
    ReviewBuilderMessage {
        job_id: i64,
        message_id: i64,
        resolution: String,
    },
    Build {
        request: Value,
        trigger_conversation_id: Option<i64>,
    },
    Connect {
        plugin_id: Option<String>,
        job_id: Option<i64>,
    },
    WebAttempts {
        plugin_id: String,
        after: Option<i64>,
    },
    McpAttempts {
        server_id: String,
        after: Option<i64>,
    },
    GetJob {
        job_id: i64,
    },
    Resume {
        job_id: i64,
    },
    Cancel {
        job_id: i64,
    },
    HideCancelledJob {
        job_id: i64,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Access {
    Approved,
    Blocked,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Cursor {
    message_id: String,
    created_at: String,
}
impl From<ChatCursor> for Cursor {
    fn from(cursor: ChatCursor) -> Self {
        Self {
            message_id: cursor.message_id,
            created_at: cursor.created_at,
        }
    }
}
impl From<Cursor> for ChatCursor {
    fn from(cursor: Cursor) -> Self {
        Self {
            message_id: cursor.message_id,
            created_at: cursor.created_at,
        }
    }
}

pub(super) fn initialize() -> Result<
    (
        gennie_auth::Auth,
        Option<std::sync::Arc<api::TelegramVoiceRelay>>,
    ),
    String,
> {
    let env = std::env::var("GENNIE_ENV").unwrap_or_else(|_| {
        if Path::new(".env").is_file() {
            ".env".into()
        } else {
            String::new()
        }
    });
    let helper = std::env::current_exe()
        .map_err(|error| error.to_string())?
        .into_os_string()
        .into_string()
        .map_err(|_| "Ruta de ejecutable inválida")?;
    eprintln!(
        "event=starting module=dashboard version={}",
        env!("CARGO_PKG_VERSION")
    );
    api::initialize_web(env, helper)?;
    (|| Ok((api::web_auth()?, api::web_voice_relay()?)))().inspect_err(|_| {
        let _ = api::shutdown();
    })
}

pub(super) fn dispatch(command: Command) -> Result<Value, String> {
    match command {
        Command::BrowserDebug { request } => api::browser_debug(request),
        Command::SourceLogo { .. } => {
            Err("El recurso visual pertenece al servidor del dashboard".into())
        }
        Command::Snapshot => api::snapshot().map(|snapshot| dashboard_state(&snapshot)),
        Command::History { assistant, before } => {
            let selected = api::snapshot()?.selected_id.clone();
            let page =
                api::load_assistant_chat_page(assistant.clone(), before.map(ChatCursor::from))?;
            let messages = page.messages.into_iter().map(|entry| json!({
                "id": entry.id,
                "speaker": entry.message.speaker,
                "text": entry.message.text,
                "created_at": entry.message.created_at,
                "interruption": interruption(entry.message.interruption),
                "starts_session": entry.starts_session,
                "external_channel": entry.external_channel,
                "conversation_id": entry.conversation_id,
                "session_started_at": entry.session_started_at,
                "quote": entry.quote.map(|quote| json!({"speaker": quote.speaker, "text": quote.text})),
                "assignment_notice": entry.execution.and_then(|execution| execution.novelty.map(|fact| json!({
                    "kind":fact.kind,"id":fact.id.to_string(),"asked":fact.asked,
                    "run_id":execution.run_id,"assignment_id":execution.assignment_id,
                }))),
                "tools": entry.tools.into_iter().map(|tool| {
                    json!({"id": tool.call_id, "name": tool.display_name.unwrap_or(tool.tool),
                            "outcome": format!("{:?}", tool.outcome).to_ascii_lowercase()})
                }).collect::<Vec<_>>(),
            })).collect::<Vec<_>>();
            Ok(
                json!({"messages": messages, "before": page.before.map(Cursor::from), "selected": selected, "assistant": assistant}),
            )
        }
        Command::SelectChat { id } => {
            api::select_conversation(Some(id)).map(|s| dashboard_state(&s))
        }
        Command::NewChat {
            assistant: Some(id),
        } => snapshot_result(api::new_assistant_chat(id)),
        Command::NewChat { assistant: None } => snapshot_result(api::new_chat()),
        Command::RenameChat { id, title } => snapshot_result(api::rename_conversation(id, title)),
        Command::DeleteChat { id } => snapshot_result(api::delete_conversation(id)),
        Command::DeleteAllChats { confirmed: true } => {
            snapshot_result(api::delete_all_conversations())
        }
        Command::DeleteAllChats { confirmed: false } => {
            Err("Confirma la eliminación de las conversaciones".into())
        }
        Command::SaveAssignment {
            id,
            revision,
            request_key,
            document,
        } => snapshot_result(api::save_assignment(
            id,
            revision,
            request_key,
            document.to_string(),
        )),
        Command::DeleteAssignment { id, revision } => {
            snapshot_result(api::delete_assignment(id, revision))
        }
        Command::PrepareAssignment { id, revision } => {
            snapshot_result(api::prepare_assignment_plugin(id, revision))
        }
        Command::SaveGeneral { settings } => snapshot_result(api::save_general(settings)),
        Command::SaveVoice { settings } => snapshot_result(api::save_voice(settings)),
        Command::PreviewVoice { settings } => snapshot_result(api::preview_voice(settings)),
        Command::SetModel { model, loaded } => snapshot_result(api::set_model_loaded(
            match model {
                Model::Voice => api::LocalModel::Voice,
            },
            loaded,
        )),
        Command::SaveMotion { enabled } => snapshot_result(api::save_reduced_motion(enabled)),
        Command::SetTelegramProfile { bot, user, profile } => snapshot_result(
            api::set_telegram_profile(telegram_id(bot)?, telegram_id(user)?, profile),
        ),
        Command::EmployeeChange { change } => {
            catalogue_result(api::employee_request, json!(change))
        }
        Command::PluginChange { change } => {
            let expected = match change {
                PluginChange::Save { .. } | PluginChange::Import { .. } => Some("saved"),
                PluginChange::Delete { .. } => Some("deleted"),
                PluginChange::Export { .. } => Some("exported"),
                _ => None,
            };
            let importing = matches!(change, PluginChange::Import { .. });
            let source_details = matches!(change, PluginChange::McpGet { .. });
            let mut result = catalogue_result(api::plugin_request, json!(change))?;
            if source_details {
                let spec = &result["server"]["specification"];
                let id = spec["id"].clone();
                let name = spec["name"].clone();
                result["server"]["id"] = id;
                result["server"]["name"] = name;
            }
            if let Some(expected) = expected
                && result["status"] != expected
            {
                return Err(match result["status"].as_str() {
                    Some("revision_conflict") if importing => {
                        "Ya existe un plugin con ese identificador. Elige otro para importar una copia."
                    }
                    Some("review_required") if importing => {
                        "Ese identificador tiene un intento pendiente. Revísalo en Plugins o elige otro identificador."
                    }
                    Some("revision_conflict") => {
                        "El plugin cambió. Actualiza el catálogo antes de continuar."
                    }
                    Some("plugin_not_found") => "El plugin ya no está disponible.",
                    _ => "Gennie no pudo completar la operación del plugin.",
                }
                .into());
            }
            Ok(result)
        }
        Command::AssignmentPolicyChange { change } => assignment_change(
            api::execution_request,
            change,
            &[
                "configure",
                "pause",
                "revoke_guide",
                "runs",
                "run_details",
                "reconcile",
                "notice_origin",
            ],
        ),
        Command::AssignmentProposalChange { change } => assignment_change(
            api::assignment_proposal_request,
            change,
            &[
                "availability",
                "begin",
                "get",
                "resolve",
                "cancel",
                "archive",
            ],
        ),
        Command::AssignmentPolicies { id } => catalogue_result(
            api::execution_request,
            json!({"action":"list", "assignment_id": id.parse::<i64>().map_err(|_| "Encargo inválido")?}),
        ),
        Command::ProactivityActivity => catalogue_result(
            api::execution_request,
            json!({"action":"proactivity_activity"}),
        ),
        Command::AssignmentProposals { id, archived } => catalogue_result(
            api::assignment_proposal_request,
            json!({"action":"list", "assignment_id": id.parse::<i64>().map_err(|_| "Encargo inválido")?, "archived": archived, "before": null}),
        ),
        Command::Send {
            assistant: Some(id),
            text,
            quote,
            selected,
        } => snapshot_result(api::send_to_assistant(id, selected, text, quote)),
        Command::Send {
            assistant: None,
            text,
            quote,
            selected,
        } => {
            let snapshot = api::snapshot()?;
            if snapshot.active_chat_deleted {
                return Err(
                    "Inicia un nuevo chat para continuar después de borrar el anterior".into(),
                );
            }
            if snapshot.selected_id != selected || snapshot.active_id != selected {
                return Err(
                    "La conversación activa cambió. Revisa el destino antes de enviar".into(),
                );
            }
            match quote {
                Some(id) => api::reply_to_message(text, id),
                None => api::send_message(text),
            }
            .map(|s| dashboard_state(&s))
        }
        Command::Stop { turn } => api::stop_response(turn).map(|()| Value::Null),
        Command::Connect => api::connect().map(|s| dashboard_state(&s)),
        Command::OpenBrowser => api::open_browser().map(|s| dashboard_state(&s)),
        Command::AssistantAvatar {
            assistant,
            revision,
        } => api::load_employee_avatar(assistant, revision)
            .map(|bytes| json!(STANDARD.encode(bytes))),
        Command::SetTelegramAccess { bot, user, access } => {
            let access = match access {
                Access::Approved => TelegramAccess::Approved,
                Access::Blocked => TelegramAccess::Blocked,
            };
            api::set_telegram_access(telegram_id(bot)?, telegram_id(user)?, access)
                .map(|s| dashboard_state(&s))
        }
        Command::Plugins => {
            let catalogue = api::plugin_request(r#"{"action":"list"}"#.into())?;
            serde_json::from_str(&catalogue)
                .map_err(|_| "El catálogo de Plugins no se pudo leer".into())
        }
        Command::Employees => {
            let catalogue = api::employee_request(r#"{"action":"list"}"#.into())?;
            serde_json::from_str(&catalogue)
                .map_err(|_| "El catálogo de Empleados no se pudo leer".into())
        }
    }
}

fn telegram_id(value: String) -> Result<i64, String> {
    value
        .parse()
        .map_err(|_| "Identificador de Telegram inválido".into())
}

fn snapshot_result(result: Result<Snapshot, String>) -> Result<Value, String> {
    result.map(|snapshot| dashboard_state(&snapshot))
}

fn catalogue_result(
    request: fn(String) -> Result<String, String>,
    data: Value,
) -> Result<Value, String> {
    serde_json::from_str(&request(data.to_string())?)
        .map_err(|_| "No se pudo leer la respuesta de Gennie".into())
}

fn assignment_change(
    request: fn(String) -> Result<String, String>,
    change: Value,
    actions: &[&str],
) -> Result<Value, String> {
    let action = change["action"]
        .as_str()
        .ok_or("Falta la operación del encargo")?;
    if !actions.contains(&action) {
        return Err("La operación no está disponible para el dashboard".into());
    }
    catalogue_result(request, change)
}

fn interruption(value: Option<MessageInterruption>) -> Option<&'static str> {
    value.map(|state| match state {
        MessageInterruption::Cancelled => "cancelled",
        MessageInterruption::Failed => "failed",
    })
}

fn dashboard_state(snapshot: &Snapshot) -> Value {
    let assignments = snapshot
        .assignments
        .iter()
        .map(|item| {
            let doc = serde_json::from_str::<Value>(&item.document).unwrap_or(Value::Null);
            let resolution = item
                .method_resolution
                .as_deref()
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
            json!({
                "id": item.id, "instance_id": item.instance_id, "revision": item.revision, "document": doc, "title": doc["title"], "description": doc["description"],
                "status": doc["status"], "priority": doc["priority"], "kind": doc["kind"],
                "next": item.next_execution_at, "updated_at": item.updated_at,
                "method_status": resolution.as_ref().and_then(|value| value.get("status")),
                "applications": doc["applications"].as_array().into_iter().flatten()
                    .filter_map(|app| app["name"].as_str()).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    let conversations = snapshot.conversations.iter().map(|chat| json!({
        "id": chat.id, "title": chat.title, "updated_at": chat.updated_at, "last_message": chat.last_message,
    })).collect::<Vec<_>>();
    let models = snapshot
        .models
        .iter()
        .filter(|model| matches!(model.model, api::LocalModel::Voice))
        .map(|model| {
            json!({
                "kind": "voice",
                "state": format!("{:?}", model.state).to_ascii_lowercase(), "detail": model.detail,
            })
        })
        .collect::<Vec<_>>();
    let accounts = snapshot.telegram.accounts.iter().map(|account| json!({
        "id": account.user_id.to_string(), "name": account.name, "username": account.username,
        "access": account.access, "profile": account.profile_id,
    })).collect::<Vec<_>>();
    json!({
        "active_id": snapshot.active_id, "selected_id": snapshot.selected_id, "active_chat_deleted": snapshot.active_chat_deleted,
        "history_revision": snapshot.history_revision, "assignments_enabled": snapshot.assignments_enabled,
        "assignment_plugin_available": snapshot.assignment_plugin_available,
        "chat_available": snapshot.chat_available, "browser_available": snapshot.browser_available,
        "plugins_available": snapshot.plugins_available,
        "voice_settings": snapshot.voice,
        "voice_save": snapshot.voice_save,
        "assignments": assignments, "conversations": conversations,
        "assistant_chats": snapshot.assistant_chats, "reply_assistant_id": snapshot.reply_assistant_id,
        "connection": snapshot.connection, "busy": snapshot.busy, "reply": snapshot.reply,
        "turn": snapshot.turn.as_ref().map(|turn| json!({"id": turn.id, "stopping": turn.stopping})),
        "error": snapshot.error, "confirmation": snapshot.confirmation,
        "acknowledgement": snapshot.acknowledgement, "acknowledged_text": snapshot.acknowledged_text,
        "assistant": snapshot.assistant_profile.as_ref().map(|profile| &profile.name),
        "avatar_revision": snapshot.assistant_profile.as_ref().and_then(|profile| profile.avatar_revision.as_ref()),
        "model": snapshot.assistant.as_ref().map(|settings| &settings.model),
        "voice_status": snapshot.voice_status,
        "voice_provider": snapshot.voice.as_ref().map(|settings| &settings.provider),
        "voice_enabled": snapshot.voice.as_ref().map(|settings| settings.enabled),
        "telegram": {
            "id": snapshot.telegram.bot_id.map(|id| id.to_string()), "username": snapshot.telegram.username,
            "status": snapshot.telegram.status, "accounts": accounts, "uncertain": snapshot.telegram.uncertain,
        },
        "models": models, "general": snapshot.general, "timezone": snapshot.timezone,
        "reduced_motion": snapshot.reduced_motion,
    })
}
