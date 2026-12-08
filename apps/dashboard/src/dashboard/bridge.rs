use gennie_backend::api::{self, ChatCursor, MessageInterruption, Snapshot, TelegramAccess};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use tao::event_loop::EventLoopProxy;

#[derive(Deserialize)]
pub(super) struct Request {
    pub(super) id: u32,
    command: Command,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Command {
    Snapshot,
    History {
        before: Option<Cursor>,
    },
    SelectChat {
        id: String,
    },
    NewChat,
    Send {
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
    RenameAssistant {
        name: String,
    },
    SetTelegramAccess {
        bot: String,
        user: String,
        access: Access,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Access {
    Approved,
    Blocked,
}

#[derive(Serialize, Deserialize)]
struct Cursor {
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

#[derive(Serialize)]
pub(super) struct Reply {
    id: u32,
    #[serde(flatten)]
    result: Outcome,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Outcome {
    Success { data: Value },
    Failure { error: String },
}

impl Reply {
    pub(super) fn new(id: u32, result: Result<Value, String>) -> Self {
        let result = match result {
            Ok(data) => Outcome::Success { data },
            Err(error) => Outcome::Failure { error },
        };
        Self { id, result }
    }
}

pub(super) fn serve(
    receiver: mpsc::Receiver<Request>,
    updates: EventLoopProxy<Reply>,
    closing: Arc<AtomicBool>,
) -> Result<(), String> {
    let startup = initialize();
    if startup.is_err() {
        eprintln!(
            "event=backend_start_failed module=dashboard version={}",
            env!("CARGO_PKG_VERSION")
        );
    }

    while !closing.load(Ordering::Relaxed) {
        let request = match receiver.recv_timeout(Duration::from_millis(200)) {
            Ok(request) if !closing.load(Ordering::Relaxed) => request,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            _ => break,
        };
        let result = startup
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|()| dispatch(request.command));
        if updates.send_event(Reply::new(request.id, result)).is_err() {
            break;
        }
    }
    if startup.is_ok() {
        api::shutdown()
    } else {
        Ok(())
    }
}

fn initialize() -> Result<(), String> {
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
    api::initialize(env, helper)?;
    Ok(())
}

fn dispatch(command: Command) -> Result<Value, String> {
    match command {
        Command::Snapshot => api::snapshot().map(|snapshot| dashboard_state(&snapshot)),
        Command::History { before } => {
            let selected = api::snapshot()?.selected_id.clone();
            let page = api::load_chat_page(before.map(ChatCursor::from))?;
            let messages = page.messages.into_iter().map(|entry| json!({
                "id": entry.id,
                "speaker": entry.message.speaker,
                "text": entry.message.text,
                "created_at": entry.message.created_at,
                "interruption": interruption(entry.message.interruption),
                "starts_session": entry.starts_session,
                "quote": entry.quote.map(|quote| json!({"speaker": quote.speaker, "text": quote.text})),
                "tools": entry.tools.into_iter().map(|tool| {
                    json!({"id": tool.call_id, "name": tool.display_name.unwrap_or(tool.tool),
                            "outcome": format!("{:?}", tool.outcome).to_ascii_lowercase()})
                }).collect::<Vec<_>>(),
            })).collect::<Vec<_>>();
            Ok(
                json!({"messages": messages, "before": page.before.map(Cursor::from), "selected": selected}),
            )
        }
        Command::SelectChat { id } => {
            api::select_conversation(Some(id)).map(|s| dashboard_state(&s))
        }
        Command::NewChat => api::new_chat().map(|s| dashboard_state(&s)),
        Command::Send {
            text,
            quote,
            selected,
        } => {
            let snapshot = api::snapshot()?;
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
        Command::RenameAssistant { name } => {
            api::rename_assistant(name).map(|s| dashboard_state(&s))
        }
        Command::SetTelegramAccess { bot, user, access } => {
            let id = |value: String| {
                value
                    .parse()
                    .map_err(|_| "Identificador de Telegram inválido".to_string())
            };
            let access = match access {
                Access::Approved => TelegramAccess::Approved,
                Access::Blocked => TelegramAccess::Blocked,
            };
            api::set_telegram_access(id(bot)?, id(user)?, access).map(|s| dashboard_state(&s))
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
                "id": item.id, "title": doc["title"], "description": doc["description"],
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
    let models = snapshot.models.iter().map(|model| json!({
        "kind": match model.model { api::LocalModel::Voice => "voice", api::LocalModel::Dictation => "dictation" },
        "state": format!("{:?}", model.state).to_ascii_lowercase(), "detail": model.detail,
    })).collect::<Vec<_>>();
    let accounts = snapshot.telegram.accounts.iter().map(|account| json!({
        "id": account.user_id.to_string(), "name": account.name, "username": account.username,
        "access": account.access, "profile": account.profile_id,
    })).collect::<Vec<_>>();
    json!({
        "active_id": snapshot.active_id, "selected_id": snapshot.selected_id,
        "history_revision": snapshot.history_revision, "assignments_enabled": snapshot.assignments_enabled,
        "assignments": assignments, "conversations": conversations,
        "connection": snapshot.connection, "busy": snapshot.busy, "reply": snapshot.reply,
        "turn": snapshot.turn.as_ref().map(|turn| json!({"id": turn.id, "stopping": turn.stopping})),
        "error": snapshot.error, "confirmation": snapshot.confirmation,
        "acknowledgement": snapshot.acknowledgement, "acknowledged_text": snapshot.acknowledged_text,
        "assistant": snapshot.assistant_profile.as_ref().map(|profile| &profile.name),
        "model": snapshot.assistant.as_ref().map(|settings| &settings.model),
        "effort": snapshot.assistant.as_ref().map(|settings| &settings.effort),
        "dictation_status": snapshot.dictation_status, "voice_status": snapshot.voice_status,
        "voice_provider": snapshot.voice.as_ref().map(|settings| &settings.provider),
        "dictation_enabled": snapshot.dictation.as_ref().map(|settings| settings.enabled),
        "voice_enabled": snapshot.voice.as_ref().map(|settings| settings.enabled),
        "telegram": {
            "id": snapshot.telegram.bot_id.map(|id| id.to_string()), "username": snapshot.telegram.username,
            "status": snapshot.telegram.status, "accounts": accounts, "uncertain": snapshot.telegram.uncertain,
        },
        "models": models, "general": snapshot.general, "timezone": snapshot.timezone,
        "reduced_motion": snapshot.reduced_motion,
    })
}

#[cfg(test)]
mod tests {
    use super::{Command, Request};

    #[test]
    fn chat_selection_preserves_both_ipc_and_conversation_ids() {
        let request: Request =
            serde_json::from_str(r#"{"id":4,"command":{"action":"select_chat","id":"738"}}"#)
                .unwrap();
        assert_eq!(request.id, 4);
        assert!(matches!(request.command, Command::SelectChat { id } if id == "738"));
    }
}
