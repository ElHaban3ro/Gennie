use super::*;
use gennie_backend::api::{AssignmentRecord, LocalModel, ModelState};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

type Request = fn(String) -> Result<String>;

fn call(request: Request, data: Value) -> Result<Value> {
    decode(&request(data.to_string())?)
}

fn decode<T: DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|e| format!("JSON inválido: {e}"))
}
fn pretty(value: &impl Serialize) -> String {
    serde_json::to_string_pretty(value).expect("datos serializables")
}
fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}
fn first<'a>(value: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter()
        .find_map(|key| value[*key].as_str().filter(|s| !s.is_empty()))
        .unwrap_or_default()
}
fn request_key() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("tui-{}-{stamp}-{count}", std::process::id())
}
fn done<T>(result: Result<T>) -> Result<Output> {
    result.map(|_| Output::Done)
}
fn wait_saved(
    accepted: Snapshot,
    receipt: fn(&Snapshot) -> &api::SettingsReceipt,
) -> Result<Output> {
    let previous = receipt(&accepted).revision;
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    loop {
        let snapshot = api::snapshot()?;
        let current = receipt(&snapshot);
        if current.revision != previous {
            return current.error.clone().map_or(Ok(Output::Done), Err);
        }
        if std::time::Instant::now() >= deadline {
            return Err(
                "El guardado sigue sin confirmación. Revisa los ajustes antes de repetir.".into(),
            );
        }
        thread::sleep(Duration::from_millis(25));
    }
}
fn run<T>(task: impl FnOnce() -> Result<T> + Send + 'static) -> Action {
    Action::Run(Box::new(move || done(task())))
}
fn edit(
    title: &str,
    initial: String,
    multiline: bool,
    save: impl Fn(String) -> Result<Output> + Send + Sync + 'static,
) -> Action {
    Action::Edit {
        title: title.into(),
        initial,
        multiline,
        save: Arc::new(save),
    }
}
fn document<T: Serialize + DeserializeOwned>(
    title: &str,
    value: T,
    save: impl Fn(T) -> Result<Output> + Send + Sync + 'static,
) -> Action {
    edit(title, pretty(&value), true, move |text| {
        save(decode(&text)?)
    })
}
fn confirm(
    title: impl Into<String>,
    task: impl FnOnce() -> Result<Output> + Send + 'static,
) -> Action {
    Action::Confirm(title.into(), Box::new(task))
}
fn query(title: &str, request: Request, data: Value) -> Result<Output> {
    let value = call(request, data)?;
    Ok(Output::Reader(title.into(), pretty(&value)))
}
fn inspect(title: &str, request: Request, data: Value) -> Action {
    let title = title.to_owned();
    Action::Run(Box::new(move || query(&title, request, data)))
}
fn request_form(title: &str, request: Request, mut data: Value) -> Action {
    let operation = data
        .as_object_mut()
        .and_then(|v| v.remove("action"))
        .expect("operación");
    let heading = title.to_owned();
    document(title, data, move |mut value: Value| {
        value
            .as_object_mut()
            .ok_or("La petición debe ser un objeto JSON")?
            .insert("action".into(), operation.clone());
        query(&heading, request, value)
    })
}
fn refresh(page: Page) -> Action {
    Action::Run(Box::new(move || {
        catalogue(page).map(|v| Output::Catalogue(page, v))
    }))
}
pub(super) fn catalogue(page: Page) -> Result<Value> {
    match page {
        Page::Plugins => call(api::plugin_request, json!({"action":"list"})),
        Page::Employees | Page::Settings => call(api::employee_request, json!({"action":"list"})),
        _ => unreachable!("la pantalla no tiene catálogo"),
    }
}
fn add(menu: &mut Menu, label: &str, action: Action) {
    menu.push((label.into(), action));
}

impl App {
    pub(super) fn rows(&self) -> Vec<Row> {
        let rows = match self.page {
            Page::Chat => self
                .snapshot
                .conversations
                .iter()
                .map(|c| Row {
                    kind: RowKind::Chat,
                    id: c.id.clone(),
                    label: format!(
                        "{}{}",
                        c.title,
                        if self.snapshot.active_id.as_ref() == Some(&c.id) {
                            "  [activa]"
                        } else {
                            ""
                        }
                    ),
                    data: json!({"actualizado":c.updated_at,"último mensaje":c.last_message}),
                })
                .collect(),
            Page::Assignments => self
                .snapshot
                .assignments
                .iter()
                .map(|a| {
                    let data = decode::<Value>(&a.document).unwrap_or_default();
                    let title = field(&data, "title");
                    let label = match &a.next_execution_at {
                        Some(date) => format!("{title} · Prevista {date}"),
                        None => title.into(),
                    };
                    Row {
                        kind: RowKind::Assignment,
                        id: a.id.clone(),
                        label,
                        data,
                    }
                })
                .collect(),
            Page::Plugins => self.catalogues[0]
                .as_ref()
                .map(plugin_rows)
                .unwrap_or_default(),
            Page::Employees => self.catalogues[1]
                .as_ref()
                .and_then(|v| v["profiles"].as_array())
                .into_iter()
                .flatten()
                .map(|v| Row {
                    kind: RowKind::Employee,
                    id: field(v, "id").into(),
                    label: first(v, &["name", "id"]).into(),
                    data: v.clone(),
                })
                .collect(),
            Page::Settings => {
                let mut rows = vec![
                    setting(
                        "profile",
                        "Perfil del asistente",
                        json!({
                            "nombre":self.snapshot.assistant_profile.as_ref().map(|p| &p.name),
                            "imagen":self.snapshot.assistant_profile.as_ref().and_then(|p| p.avatar_revision.as_ref()).is_some(),
                        }),
                    ),
                    setting("general", "Modos e integraciones", json!(self.snapshot.general)),
                    setting(
                        "assistant",
                        "Conversación y permisos",
                        json!(self.snapshot.assistant),
                    ),
                    setting(
                        "plugin_builder",
                        "Constructor de plugins",
                        self.catalogues[1]
                            .as_ref()
                            .and_then(|value| value["profiles"].as_array())
                            .and_then(|profiles| profiles.iter().find(|profile| profile["id"] == "plugin_builder"))
                            .cloned()
                            .unwrap_or_else(|| json!({"detalle":"Configuración pendiente de cargar. Abre la edición para volver a consultarla."})),
                    ),
                    setting("voice", "Voz de salida", json!(self.snapshot.voice)),
                    setting(
                        "dictation",
                        "Dictado y micrófono",
                        json!(self.snapshot.dictation),
                    ),
                ];
                rows.push(setting("telegram", "Telegram", json!({
                    "estado": self.snapshot.telegram.status,
                    "bot": self.snapshot.telegram.username.as_ref().map(|name| format!("@{name}")),
                    "usuarios": self.snapshot.telegram.accounts.len(),
                    "pendientes": self.snapshot.telegram.accounts.iter().filter(|account| account.access == api::TelegramAccess::Pending).count(),
                    "inciertas": self.snapshot.telegram.uncertain,
                })));
                rows.extend(self.snapshot.models.iter().map(|m| {
                    let id = model_id(m.model);
                    setting(id, &format!("{id} · {}", model_state(m.state)), json!({
                        "estado":model_state(m.state), "inactividad (min)":m.unload_minutes, "detalle":m.detail,
                    }))
                }));
                rows
            }
        };
        let filter = self.filter.text.to_lowercase();
        rows.into_iter()
            .filter(|r| {
                r.label.to_lowercase().contains(&filter) || r.id.to_lowercase().contains(&filter)
            })
            .collect()
    }

    pub(super) fn actions(&self) -> Menu {
        let mut menu = Menu::new();
        let row = self.selected_row();
        let raw = row
            .as_ref()
            .filter(|_| self.page != Page::Chat)
            .map(|row| (row.label.clone(), pretty(&row.data)));
        match self.page {
            Page::Chat => self.chat_actions(&mut menu, row),
            Page::Assignments => self.assignment_actions(&mut menu, row),
            Page::Plugins => plugin_actions(&mut menu, row, self.snapshot.active_id.as_deref()),
            Page::Employees => employee_actions(&mut menu, row),
            Page::Settings => self.settings_actions(&mut menu, row),
        }
        if let Some((title, details)) = raw {
            add(
                &mut menu,
                "Ver datos completos",
                Action::Run(Box::new(move || Ok(Output::Reader(title, details)))),
            );
        }
        menu
    }

    fn chat_actions(&self, menu: &mut Menu, row: Option<Row>) {
        if self.focus == Focus::Detail
            && let Some(entry) = self
                .messages
                .iter()
                .find(|e| Some(&e.id) == self.message.as_ref())
                .or_else(|| self.messages.last())
        {
            let snippet = entry.message.text.chars().take(140).collect();
            add(
                menu,
                "Responder con cita",
                Action::Local(Local::Reply(entry.id.clone(), snippet)),
            );
            if let Some(id) = entry
                .quote
                .as_ref()
                .and_then(|q| q.source_message_id.clone())
            {
                add(menu, "Ir al mensaje citado", Action::Local(Local::Find(id)));
            }
            if !entry.tools.is_empty() {
                let text = entry
                    .tools
                    .iter()
                    .map(|tool| {
                        let state = match tool.outcome {
                            api::ToolCallOutcome::Running => "En curso",
                            api::ToolCallOutcome::Completed => "Completada",
                            api::ToolCallOutcome::Failed => "Fallida",
                            api::ToolCallOutcome::Unknown => "Resultado desconocido",
                        };
                        format!(
                            "{} · {} · {}\n{}",
                            tool.server,
                            tool.display_name.as_deref().unwrap_or(&tool.tool),
                            state,
                            tool.detail.as_deref().unwrap_or("")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                add(
                    menu,
                    "Ver actividad de herramientas",
                    Action::Run(Box::new(move || {
                        Ok(Output::Reader("Herramientas".into(), text))
                    })),
                );
                if let Some(plugin) = entry.tools.iter().find_map(|tool| {
                    (tool.server == "gennie" && tool.tool == "browser_plugin_run")
                        .then(|| tool.plugin_id.clone())
                        .flatten()
                }) {
                    add(
                        menu,
                        "Consultar intentos del plugin web",
                        inspect(
                            "Intentos web",
                            api::plugin_request,
                            json!({"action":"web_attempts","plugin_id":plugin}),
                        ),
                    );
                }
                if let Some(server_id) = entry
                    .tools
                    .iter()
                    .find_map(|t| t.server.strip_prefix("mcp:").map(str::to_owned))
                {
                    add(
                        menu,
                        "Consultar fuente MCP",
                        inspect(
                            "Fuente MCP",
                            api::plugin_request,
                            json!({"action":"mcp_get","server_id":server_id}),
                        ),
                    );
                }
            }
            for (label, url) in message_links(&entry.message.text) {
                add(menu, &label, run(move || open_link(&url)));
            }
            if let Some(voice) = self
                .snapshot
                .voice_debug_messages
                .iter()
                .find(|v| v.message_id == entry.id)
            {
                let text = voice.text.clone();
                add(
                    menu,
                    "Ver texto de narración",
                    Action::Run(Box::new(move || {
                        Ok(Output::Reader("Narración".into(), text))
                    })),
                );
            }
            if let Some(job) = &entry.delegation {
                add(
                    menu,
                    "Abrir trabajo del constructor",
                    inspect(
                        "Trabajo",
                        api::plugin_request,
                        json!({"action":"get_job","job_id":job.job_id.parse::<i64>().ok()}),
                    ),
                );
            }
            if let Some(execution) = &entry.execution {
                add(
                    menu,
                    "Ver ejecución del encargo",
                    inspect(
                        "Ejecución",
                        api::execution_request,
                        json!({"action":"run_details","run_id":execution.run_id.parse::<i64>().ok()}),
                    ),
                );
            }
        }
        add(menu, "Ver conversaciones", Action::Local(Local::Sessions));
        add(menu, "Nuevo chat", run(api::new_chat));
        add(menu, "Conectar conversación", run(api::connect));
        add(menu, "Abrir Gennie Web", run(api::open_browser));
        if self.snapshot.live_active {
            add(menu, "Finalizar modo en vivo", run(|| api::set_live(false)));
        } else if self.snapshot.live_available && !self.snapshot.busy && self.snapshot.live_local {
            add(
                menu,
                "Iniciar modo en vivo local",
                run(|| api::set_live(true)),
            );
        } else if self.snapshot.live_available && !self.snapshot.busy {
            add(
                menu,
                "Iniciar GPT Live",
                confirm(
                    "GPT Live envía audio a OpenAI y puede consumir cuota o generar cargos. Usa auriculares. ¿Iniciar voz?",
                    || done(api::set_live(true)),
                ),
            );
        }
        if let Some(turn) = self.snapshot.turn.as_ref().filter(|t| !t.stopping) {
            let id = turn.id.clone();
            add(
                menu,
                "Detener respuesta",
                run(move || api::stop_response(id)),
            );
        }
        if self.quote.is_some() {
            add(
                menu,
                "Quitar cita del borrador",
                Action::Local(Local::ClearReply),
            );
        }
        add(
            menu,
            "Recargar historial",
            Action::Run(Box::new(|| {
                api::load_chat_page(None).map(|page| Output::History(page, HistoryRequest::Latest))
            })),
        );
        if let Some(before) = self.before.clone() {
            add(
                menu,
                "Cargar mensajes anteriores",
                Action::Run(Box::new(move || {
                    api::load_chat_page(Some(before))
                        .map(|page| Output::History(page, HistoryRequest::Older))
                })),
            );
        }
        if let Some(row) = row
            && let Some(conversation) = self.snapshot.conversations.iter().find(|c| c.id == row.id)
        {
            let id = row.id.clone();
            add(
                menu,
                "Renombrar sesión seleccionada",
                edit(
                    "Nombre de la sesión",
                    conversation.title.clone(),
                    false,
                    move |title| done(api::rename_conversation(id.clone(), title)),
                ),
            );
            add(
                menu,
                "Borrar sesión seleccionada",
                confirm(
                    format!("¿Borrar «{}» y su historial?", conversation.title),
                    move || done(api::delete_conversation(row.id)),
                ),
            );
        }
    }

    fn assignment_actions(&self, menu: &mut Menu, row: Option<Row>) {
        if !self.snapshot.assignments_enabled {
            return;
        }
        let key = request_key();
        add(
            menu,
            "Crear encargo",
            document(
                "Nuevo encargo",
                json!({
                    "title":"","description":"","context":null,"reason":null,"kind":"goal",
                    "priority":"normal","status":"active","timezone":self.snapshot.timezone,
                    "notify_at":null,"recurrence":null,"applications":[]
                }),
                move |value: Value| {
                    done(api::save_assignment(
                        None,
                        None,
                        key.clone(),
                        value.to_string(),
                    ))
                },
            ),
        );
        let Some(row) = row else {
            return;
        };
        let Some(record) = self.snapshot.assignments.iter().find(|a| a.id == row.id) else {
            return;
        };
        let (id, revision) = (row.id.clone(), record.revision);
        add(
            menu,
            "Editar encargo",
            document("Editar encargo", row.data.clone(), move |value: Value| {
                done(api::save_assignment(
                    Some(id.clone()),
                    Some(revision),
                    String::new(),
                    value.to_string(),
                ))
            }),
        );
        let record_id = row.id.clone();
        add(
            menu,
            "Borrar encargo",
            confirm(format!("¿Borrar «{}»?", row.label), move || {
                done(api::delete_assignment(record_id, revision))
            }),
        );
        if self.snapshot.assignment_plugin_available
            && row.data["applications"]
                .as_array()
                .is_some_and(|apps| apps.iter().any(|app| app["kind"] == "web"))
        {
            let id = record.id.clone();
            add(
                menu,
                "Preparar plugin web",
                run(move || api::prepare_assignment_plugin(id, revision)),
            );
        }
        assignment_requests(menu, record);
    }

    pub(super) fn primary_setting(&self) -> Option<(String, Action)> {
        let mut menu = Vec::new();
        self.settings_actions(&mut menu, self.selected_row());
        menu.into_iter().next()
    }

    pub(super) fn edit_selected_settings(&mut self) {
        self.status.clear();
        self.focus = Focus::Detail;
        self.scroll = 0;
        if let Some((_, action)) = self.primary_setting() {
            self.apply(action);
        }
    }

    fn settings_actions(&self, menu: &mut Menu, row: Option<Row>) {
        let Some(row) = row else {
            return;
        };
        match row.id.as_str() {
            "telegram" => {
                let Some(bot) = self.snapshot.telegram.bot_id else {
                    return;
                };
                if self.snapshot.telegram.accounts.is_empty() {
                    add(
                        menu,
                        "Cómo invitar a un usuario",
                        Action::Run(Box::new(|| {
                            Ok(Output::Reader("Telegram".into(), "Pide al usuario que abra el bot y envíe /start. Su solicitud aparecerá en Ajustes → Telegram.".into()))
                        })),
                    );
                    return;
                }
                let accounts: Menu = self
                    .snapshot
                    .telegram
                    .accounts
                    .iter()
                    .map(|account| {
                        let name = if account.name.is_empty() {
                            account.user_id.to_string()
                        } else {
                            account.name.clone()
                        };
                        let handle = account
                            .username
                            .as_ref()
                            .map_or(String::new(), |username| format!(" @{username}"));
                        let label = format!(
                            "{} · {name}{handle} · {}",
                            account.access.label(),
                            account.user_id
                        );
                        let user = account.user_id;
                        let mut choices = Menu::new();
                        if account.access != api::TelegramAccess::Approved {
                            add(
                                &mut choices,
                                "Aprobar usuario",
                                confirm(format!("¿Aprobar a {name} ({user})?"), move || {
                                    done(api::set_telegram_access(
                                        bot,
                                        user,
                                        api::TelegramAccess::Approved,
                                    ))
                                }),
                            );
                        }
                        if account.access != api::TelegramAccess::Blocked {
                            add(
                                &mut choices,
                                "Bloquear usuario",
                                confirm(format!("¿Bloquear a {name} ({user})?"), move || {
                                    done(api::set_telegram_access(
                                        bot,
                                        user,
                                        api::TelegramAccess::Blocked,
                                    ))
                                }),
                            );
                        }
                        if account.access == api::TelegramAccess::Approved {
                            let current = account.profile_id.clone();
                            add(
                                &mut choices,
                                "Cambiar perfil de respuesta",
                                Action::Run(Box::new(move || {
                                    let catalogue =
                                        call(api::employee_request, json!({"action":"list"}))?;
                                    let default = if current.is_none() {
                                        "Predeterminado · activo"
                                    } else {
                                        "Predeterminado"
                                    };
                                    let mut profiles = vec![(
                                        default.into(),
                                        run(move || api::set_telegram_profile(bot, user, None)),
                                    )];
                                    for profile in
                                        catalogue["profiles"].as_array().into_iter().flatten()
                                    {
                                        let id = field(profile, "id");
                                        if matches!(
                                            id,
                                            "gennie" | "plugin_builder" | "proactivity_guide"
                                        ) || profile["enabled"] != true
                                            || profile["provider"] != "codex_chatgpt"
                                        {
                                            continue;
                                        }
                                        let name = first(profile, &["name", "id"]);
                                        let label = if current.as_deref() == Some(id) {
                                            format!("{name} · activo")
                                        } else {
                                            name.to_owned()
                                        };
                                        let id = id.to_owned();
                                        profiles.push((
                                            label,
                                            run(move || {
                                                api::set_telegram_profile(bot, user, Some(id))
                                            }),
                                        ));
                                    }
                                    Ok(Output::Open(Box::new(Action::Menu(
                                        "Perfil de respuesta",
                                        profiles,
                                    ))))
                                })),
                            );
                        }
                        (label, Action::Menu("Acceso de Telegram", choices))
                    })
                    .collect();
                add(
                    menu,
                    "Gestionar usuarios",
                    Action::Menu("Usuarios de Telegram", accounts),
                );
            }
            "general" => {
                if let Some(settings) = self.snapshot.general.clone() {
                    add(
                        menu,
                        "Editar modos e integraciones",
                        Action::Form(settings::Form::general(
                            settings,
                            Arc::new(|text| done(api::save_general(decode(&text)?))),
                        )),
                    );
                }
            }
            "profile" => {
                let Some(profile) = &self.snapshot.assistant_profile else {
                    return;
                };
                let name = profile.name.clone();
                add(
                    menu,
                    "Cambiar nombre del asistente",
                    edit("Nombre del asistente", name.clone(), false, |text| {
                        done(api::rename_assistant(text))
                    }),
                );
                let new_name = name.clone();
                add(
                    menu,
                    "Importar imagen del perfil",
                    edit(
                        "Ruta de imagen (PNG, JPEG o WebP)",
                        String::new(),
                        false,
                        move |path| {
                            let file =
                                std::fs::File::open(path.trim()).map_err(|e| e.to_string())?;
                            let mut bytes = Vec::new();
                            file.take(gennie_employees::avatar::MAX_SOURCE_BYTES as u64 + 1)
                                .read_to_end(&mut bytes)
                                .map_err(|e| e.to_string())?;
                            let image = api::prepare_assistant_avatar(bytes)?;
                            done(api::save_assistant_profile(new_name.clone(), Some(image)))
                        },
                    ),
                );
                if profile.avatar_revision.is_some() {
                    add(
                        menu,
                        "Restaurar imagen original",
                        confirm("¿Restaurar la imagen original del perfil?", move || {
                            done(api::save_assistant_profile(name, Some(Vec::new())))
                        }),
                    );
                }
            }
            "assistant" => {
                if let Some(s) = self.snapshot.assistant.clone() {
                    add(
                        menu,
                        "Editar conversación y permisos",
                        Action::Form(settings::Form::assistant(
                            s,
                            Arc::new(|text| done(api::save_assistant(decode(&text)?))),
                        )),
                    );
                }
            }
            "plugin_builder" => add(
                menu,
                "Editar constructor de plugins",
                plugin_builder_settings(api::employee_request),
            ),
            "voice" => {
                if let Some(s) = self.snapshot.voice.clone() {
                    add(
                        menu,
                        "Editar voz",
                        Action::Form(settings::Form::voice(
                            s.clone(),
                            Arc::new(|text| {
                                let accepted = api::save_voice(decode(&text)?)?;
                                wait_saved(accepted, |snapshot| &snapshot.voice_save)
                            }),
                        )),
                    );
                    add(
                        menu,
                        "Previsualizar voz",
                        run(move || api::preview_voice(s)),
                    );
                }
            }
            "dictation" => {
                if let Some(s) = self.snapshot.dictation.clone() {
                    add(
                        menu,
                        "Editar dictado y micrófono",
                        Action::Run(Box::new(move || {
                            let devices = api::microphones();
                            let form = settings::Form::dictation(
                                s,
                                devices,
                                Arc::new(|text| {
                                    let accepted = api::save_dictation(decode(&text)?)?;
                                    wait_saved(accepted, |snapshot| &snapshot.dictation_save)
                                }),
                            );
                            Ok(Output::Open(Box::new(Action::Form(form))))
                        })),
                    );
                    add(
                        menu,
                        "Enumerar micrófonos",
                        Action::Run(Box::new(|| {
                            api::microphones()
                                .map(|m| Output::Reader("Micrófonos".into(), m.join("\n")))
                        })),
                    );
                    add(
                        menu,
                        "Autorizar atajo de dictado",
                        run(api::authorize_shortcut),
                    );
                    add(menu, "Preparar Nemotron", run(api::prepare_dictation));
                    add(
                        menu,
                        "Descargar Nemotron de la memoria",
                        run(api::release_dictation),
                    );
                }
            }
            _ => {
                if let Some(info) = self
                    .snapshot
                    .models
                    .iter()
                    .find(|m| model_id(m.model) == row.id)
                {
                    let model = info.model;
                    let loaded = matches!(
                        info.state,
                        ModelState::Ready | ModelState::Loading | ModelState::Downloading
                    );
                    if !matches!(info.state, ModelState::Disabled | ModelState::Unavailable) {
                        let label = if loaded {
                            "Descargar modelo de la memoria"
                        } else {
                            "Cargar modelo"
                        };
                        add(
                            menu,
                            label,
                            run(move || api::set_model_loaded(model, !loaded)),
                        );
                    }
                    add(
                        menu,
                        "Consultar memoria del proceso",
                        Action::Run(Box::new(move || {
                            let usage = api::model_memory_bytes(model)?
                                .map_or("Sin medición disponible".into(), |bytes| {
                                    format!("{:.1} MiB", bytes as f64 / 1_048_576.0)
                                });
                            Ok(Output::Reader(model_id(model).into(), usage))
                        })),
                    );
                }
            }
        }
    }
}

fn message_links(text: &str) -> Vec<(String, String)> {
    use pulldown_cmark::{Event, Options, Parser, Tag};
    let mut seen = std::collections::BTreeSet::new();
    Parser::new_ext(text, Options::empty())
        .filter_map(|event| match event {
            Event::Start(Tag::Link { dest_url, .. })
                if (dest_url.starts_with("https://") || dest_url.starts_with("http://"))
                    && !dest_url.chars().any(char::is_control)
                    && seen.insert(dest_url.to_string()) =>
            {
                let display: String = dest_url.chars().take(58).collect();
                Some((format!("Abrir enlace · {display}"), dest_url.to_string()))
            }
            _ => None,
        })
        .collect()
}

fn open_link(url: &str) -> Result<()> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let status = std::process::Command::new(opener)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|error| format!("No se pudo abrir el enlace: {error}"))?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| "No se pudo abrir el enlace".into())
}

fn setting(id: &str, label: &str, data: Value) -> Row {
    Row {
        kind: RowKind::Settings,
        id: id.into(),
        label: label.into(),
        data,
    }
}
fn model_id(model: LocalModel) -> &'static str {
    match model {
        LocalModel::Voice => "Kokoro",
        LocalModel::Dictation => "Nemotron",
    }
}
fn model_state(state: ModelState) -> &'static str {
    match state {
        ModelState::Unavailable => "No disponible",
        ModelState::Disabled => "Desactivado",
        ModelState::Unloaded => "Fuera de memoria",
        ModelState::Downloading => "Descargando",
        ModelState::Loading => "Cargando",
        ModelState::Ready => "Listo",
        ModelState::Failed => "Falló",
    }
}
fn assignment_requests(menu: &mut Menu, record: &AssignmentRecord) {
    let id = record.id.parse::<i64>().ok();
    let reference = json!({"id":id,"instance_id":record.instance_id,"revision":record.revision});
    let execution = api::execution_request;
    let proposals = api::assignment_proposal_request;
    add(
        menu,
        "Consultar políticas y horarios",
        inspect(
            "Políticas y horarios",
            execution,
            json!({"action":"list","assignment_id":id}),
        ),
    );
    add(
        menu,
        "Consultar sesión para recibir resultados",
        inspect(
            "Sesión de entrega",
            execution,
            json!({"action":"notice_origin"}),
        ),
    );
    for (label, data) in [
        (
            "Configurar política de ejecución",
            json!({"action":"configure","configuration":{
                "assignment":reference,"expected_policy_revision":0,"trigger":"delivery",
                "dst":{"repeated":"earlier","missing":"skip"},"target":{"kind":"web","plugin_id":"","function":"","revision":1},
                "arguments":{},"misfire":"skip_missed","max_lateness_minutes":30,"until":null,"enabled":false
            }}),
        ),
        (
            "Pausar política",
            json!({"action":"pause","policy_id":"","expected_revision":0}),
        ),
        (
            "Retirar valoración contextual",
            json!({"action":"revoke_guide","policy_id":"","expected_revision":0}),
        ),
        (
            "Consultar diario de ejecuciones",
            json!({"action":"runs","policy_id":"","before":null}),
        ),
        (
            "Consultar ejecución",
            json!({"action":"run_details","run_id":0}),
        ),
        (
            "Registrar resolución de ejecución",
            json!({"action":"reconcile","run_id":0,"resolution":""}),
        ),
    ] {
        add(menu, label, request_form(label, execution, data));
    }
    add(
        menu,
        "Consultar disponibilidad de revisión",
        inspect(
            "Disponibilidad",
            proposals,
            json!({"action":"availability"}),
        ),
    );
    for (label, data) in [
        (
            "Consultar propuestas e historial",
            json!({"action":"list","assignment_id":id,"archived":false,"before":null}),
        ),
        (
            "Preparar propuesta de cambio",
            json!({"action":"begin","request_key":request_key(),"assignments":[reference],"instructions":"","use_guide":false}),
        ),
        ("Leer revisión", json!({"action":"get","review_id":""})),
        (
            "Aplicar o rechazar propuesta",
            json!({"action":"resolve","proposal_id":0,"apply":false}),
        ),
        (
            "Cancelar revisión",
            json!({"action":"cancel","review_id":""}),
        ),
        (
            "Archivar revisión",
            json!({"action":"archive","review_id":""}),
        ),
    ] {
        add(menu, label, request_form(label, proposals, data));
    }
}
fn plugin_builder_settings(request: Request) -> Action {
    Action::Run(Box::new(move || {
        let response = call(request, json!({"action":"get","id":"plugin_builder"}))?;
        let profile = response["profile"].clone();
        if !profile.is_object() {
            return Err("No se pudo cargar la configuración del constructor de plugins".into());
        }
        Ok(Output::Open(Box::new(Action::Form(
            settings::Form::plugin_builder(
                profile,
                Arc::new(move |text| {
                    call(
                        request,
                        json!({"action":"save","profile":decode::<Value>(&text)?}),
                    )?;
                    Ok(Output::Refresh(Page::Settings))
                }),
            ),
        ))))
    }))
}

fn employee_actions(menu: &mut Menu, row: Option<Row>) {
    let request = api::employee_request;
    add(menu, "Recargar empleados", refresh(Page::Employees));
    let template = json!({
        "id":"","name":"","role":"","revision":1,"enabled":false,"provider":"codex_chatgpt",
        "model":"","effort":"medium","personality":"","instructions":"",
        "read_files":false,"write_files":false,"run_commands":false,"local_actions":false
    });
    add(
        menu,
        "Crear empleado",
        document("Nuevo empleado", template, move |profile: Value| {
            call(request, json!({"action":"create","profile":profile}))?;
            Ok(Output::Refresh(Page::Employees))
        }),
    );
    if let Some(row) = row {
        let id = row.id.clone();
        let revision = row.data["revision"].clone();
        let immutable_id = id.clone();
        let immutable_revision = revision.clone();
        add(
            menu,
            "Editar perfil del empleado",
            document(
                "Perfil del empleado",
                row.data,
                move |mut profile: Value| {
                    let fields = profile
                        .as_object_mut()
                        .ok_or("El perfil debe ser un objeto JSON")?;
                    fields.insert("id".into(), json!(immutable_id));
                    fields.insert("revision".into(), immutable_revision.clone());
                    call(request, json!({"action":"save","profile":profile}))?;
                    Ok(Output::Refresh(Page::Employees))
                },
            ),
        );
        if !["bot", "helper", "guide"].contains(&id.as_str()) {
            add(
                menu,
                "Borrar empleado",
                confirm(format!("¿Borrar «{}»?", row.label), move || {
                    call(
                        request,
                        json!({"action":"remove","id":id,"revision":revision}),
                    )?;
                    Ok(Output::Refresh(Page::Employees))
                }),
            );
        }
    }
}
fn plugin_rows(catalogue: &Value) -> Vec<Row> {
    [
        ("plugins", RowKind::Web),
        ("jobs", RowKind::Job),
        ("mcp_sources", RowKind::Mcp),
    ]
    .into_iter()
    .flat_map(|(key, kind)| {
        catalogue[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter(move |item| {
                if item["hidden"] == true {
                    return false;
                }
                kind != RowKind::Job
                    || item["state"] != "completed"
                    || catalogue["catalogue_status"] != "ready"
                    || catalogue["plugins"].as_array().is_none_or(|plugins| {
                        plugins
                            .iter()
                            .any(|plugin| plugin["manifest"]["id"] == item["plugin_id"])
                    })
            })
            .map(move |item| {
                let data = if kind == RowKind::Mcp && item["server"].is_object() {
                    &item["server"]
                } else {
                    item
                };
                let (id, label) = match kind {
                    RowKind::Web => {
                        let id = first(&data["manifest"], &["id", "plugin_id"]);
                        let id = if id.is_empty() {
                            first(data, &["id", "plugin_id"])
                        } else {
                            id
                        };
                        let name = first(&data["manifest"], &["name", "title", "display_name"]);
                        (
                            id.into(),
                            format!("Web · {}", if name.is_empty() { id } else { name }),
                        )
                    }
                    RowKind::Job => (
                        data["id"].to_string(),
                        format!(
                            "Trabajo · {} · {}",
                            field(data, "plugin_id"),
                            field(data, "state")
                        ),
                    ),
                    _ => {
                        let id = field(data, "id");
                        let name = first(data, &["label", "name", "id"]);
                        (id.into(), format!("MCP · {name}"))
                    }
                };
                Row {
                    kind,
                    id,
                    label,
                    data: data.clone(),
                }
            })
    })
    .collect()
}

fn plugin_actions(menu: &mut Menu, row: Option<Row>, active: Option<&str>) {
    let request = api::plugin_request;
    add(menu, "Recargar catálogo", refresh(Page::Plugins));
    add(
        menu,
        "Solicitar construcción de plugin web",
        request_form(
            "Construir plugin web",
            request,
            json!({
                "action":"build","request":{"request_key":request_key(),"plugin_id":"","origin":"","objective":""},
                "trigger_conversation_id": active.and_then(|v| v.parse::<i64>().ok()),
            }),
        ),
    );
    add(
        menu,
        "Añadir fuente MCP",
        request_form(
            "Conexión MCP",
            request,
            json!({
                "action":"mcp_save","specification":{"id":"","name":"","connection":{"type":"stdio","command":"","args":[]},"timeout_seconds":30},
                "expected_revision":0
            }),
        ),
    );
    let Some(row) = row else {
        return;
    };
    match row.kind {
        RowKind::Mcp => mcp_actions(menu, row),
        RowKind::Web => web_actions(menu, row),
        RowKind::Job => job_actions(menu, row),
        _ => {}
    }
}
fn mcp_actions(menu: &mut Menu, row: Row) {
    let request = api::plugin_request;
    let selected = row.id.clone();
    add(
        menu,
        "Editar fuente MCP",
        Action::Run(Box::new(move || {
            let source = call(request, json!({"action":"mcp_get","server_id":selected}))?;
            let action = request_form(
                "Editar fuente MCP",
                request,
                json!({
                    "action":"mcp_save","specification":source["server"]["specification"],
                    "expected_revision":source["server"]["revision"]
                }),
            );
            Ok(Output::Open(Box::new(action)))
        })),
    );
    let selected = row.id.clone();
    add(
        menu,
        "Guardar permisos MCP",
        Action::Run(Box::new(move || {
            let source = call(request, json!({"action":"mcp_get","server_id":selected}))?;
            let server = &source["server"];
            let action = request_form(
                "Guardar permisos MCP",
                request,
                json!({
                    "action":"mcp_permissions","server_id":selected,"expected_revision":server["revision"],
                    "allowed_tools":server["allowed_tools"],"enabled":server["enabled"]
                }),
            );
            Ok(Output::Open(Box::new(action)))
        })),
    );
    let revision = &row.data["revision"];
    add(
        menu,
        "Consultar ficha MCP",
        inspect(
            "Fuente MCP",
            request,
            json!({"action":"mcp_get","server_id":row.id}),
        ),
    );
    for (label, data) in [
        (
            "Conectar y descubrir herramientas",
            json!({"action":"mcp_connect","server_id":row.id,"expected_revision":revision}),
        ),
        (
            "Desconectar fuente",
            json!({"action":"mcp_disconnect","server_id":row.id}),
        ),
        (
            "Preparar llamada MCP",
            json!({"action":"mcp_prepare","server_id":row.id,"expected_revision":revision,"tool":"","arguments":{}}),
        ),
        (
            "Ejecutar herramienta MCP manualmente",
            json!({"action":"mcp_run","server_id":row.id,"expected_revision":revision,"tool":"","arguments":{}}),
        ),
        (
            "Consultar intentos MCP",
            json!({"action":"mcp_attempts","server_id":row.id,"after":null}),
        ),
        (
            "Resolver intento MCP",
            json!({"action":"mcp_reconcile","server_id":row.id,"expected_revision":revision,"attempt_id":0,"resolution":""}),
        ),
    ] {
        add(menu, label, request_form(label, request, data));
    }
    let payload = json!({"action":"mcp_delete","server_id":row.id,"expected_revision":revision});
    add(
        menu,
        "Borrar fuente MCP",
        confirm(format!("¿Borrar «{}»?", row.label), move || {
            call(request, payload)?;
            Ok(Output::Refresh(Page::Plugins))
        }),
    );
}
fn web_actions(menu: &mut Menu, row: Row) {
    let request = api::plugin_request;
    let revision = &row.data["revision"];
    for (label, data) in [
        (
            "Editar manifiesto",
            json!({"action":"save","manifest":row.data["manifest"],"expected_revision":revision}),
        ),
        (
            "Preparar función web",
            json!({"action":"prepare","plugin_id":row.id,"expected_revision":revision,"function_name":"","arguments":{}}),
        ),
        (
            "Verificar función web",
            json!({"action":"verify","plugin_id":row.id,"expected_revision":revision,"function_name":"","arguments":{}}),
        ),
        (
            "Ejecutar función web manualmente",
            json!({"action":"run","plugin_id":row.id,"expected_revision":revision,"function_name":"","arguments":{}}),
        ),
        (
            "Consultar intentos web",
            json!({"action":"web_attempts","plugin_id":row.id,"after":null}),
        ),
        (
            "Resolver intento web",
            json!({"action":"web_reconcile","plugin_id":row.id,"attempt_id":0,"expected_revision":0,"resolution":""}),
        ),
        (
            "Cerrar intento web sin confirmación",
            json!({"action":"web_close_unconfirmed","plugin_id":row.id,"attempt_id":0,"expected_revision":0}),
        ),
    ] {
        add(menu, label, request_form(label, request, data));
    }
    add(
        menu,
        "Abrir acceso en Gennie Web",
        inspect(
            "Acceso web",
            request,
            json!({"action":"connect","plugin_id":row.id}),
        ),
    );
    let payload = json!({"action":"delete","plugin_id":row.id,"expected_revision":revision});
    add(
        menu,
        "Borrar plugin web",
        confirm(format!("¿Borrar «{}»?", row.label), move || {
            call(request, payload)?;
            Ok(Output::Refresh(Page::Plugins))
        }),
    );
}
fn job_actions(menu: &mut Menu, row: Row) {
    let request = api::plugin_request;
    let id = row.id.parse::<i64>().ok();
    add(
        menu,
        "Consultar trabajo y mensajes",
        inspect("Trabajo", request, json!({"action":"get_job","job_id":id})),
    );
    add(
        menu,
        "Abrir acceso en Gennie Web",
        inspect(
            "Acceso web",
            request,
            json!({"action":"connect","job_id":id}),
        ),
    );
    for (label, action) in [
        ("Continuar trabajo", "resume"),
        ("Cancelar trabajo", "cancel"),
        ("Ocultar trabajo cancelado", "hide_cancelled_job"),
    ] {
        add(
            menu,
            label,
            confirm(format!("¿{label}?"), move || {
                call(request, json!({"action":action,"job_id":id}))?;
                Ok(Output::Refresh(Page::Plugins))
            }),
        );
    }
    add(
        menu,
        "Registrar revisión de mensaje",
        request_form(
            "Revisar mensaje",
            request,
            json!({
                "action":"review_builder_message","job_id":id,"message_id":0,"resolution":""
            }),
        ),
    );
}

#[cfg(test)]
mod builder_settings_tests {
    use super::*;

    fn profile() -> Value {
        json!({
            "id":"plugin_builder", "name":"Constructor de plugins", "role":"helper",
            "provider":"codex_chatgpt", "revision":7, "enabled":true,
            "model":"gpt-6.1-terra", "effort":"medium",
            "personality":"Personalidad guardada", "instructions":"Instrucciones guardadas",
            "read_files":true, "write_files":false, "run_commands":true, "local_actions":true
        })
    }

    fn request(text: String) -> Result<String> {
        let value: Value = decode(&text)?;
        match value["action"].as_str() {
            Some("get") => {
                assert_eq!(value["id"], "plugin_builder");
                Ok(json!({"profile":profile()}).to_string())
            }
            Some("save") => {
                let mut expected = profile();
                expected["model"] = json!("gpt-6.2-sol");
                expected["effort"] = json!("high");
                assert_eq!(value["profile"], expected);
                Ok(json!({"profile":expected}).to_string())
            }
            _ => Err("Petición no esperada".into()),
        }
    }

    #[test]
    fn edits_builder_model_and_effort_preserving_the_rest_of_its_profile() {
        let Action::Run(load) = plugin_builder_settings(request) else {
            panic!("La configuración debe cargarse fuera del bucle de entrada");
        };
        let Output::Open(action) = load().unwrap() else {
            panic!("Debe abrir el formulario");
        };
        let Action::Form(mut form) = *action else {
            panic!("No debe abrir un editor JSON");
        };
        assert_eq!(form.display(0), "gpt-6.1-terra");
        assert_eq!(form.display(1), "Medio");
        assert!(
            form.note()
                .contains("El modelo del chat se configura por separado")
        );
        form.change(true, true);
        form.editing = Some(Editor::new("gpt-6.2-sol".into()));
        form.finish_field().unwrap();
        form.selected = 1;
        form.change(true, false);
        assert!(matches!(
            (form.save)(form.payload()),
            Ok(Output::Refresh(Page::Settings))
        ));
    }

    #[test]
    fn offers_builder_configuration_directly_in_settings() {
        let mut app = App::new(Arc::new(api::Snapshot::default()));
        app.page = Page::Settings;
        app.selected = app
            .rows()
            .iter()
            .position(|row| row.id == "plugin_builder")
            .unwrap();
        let (label, action) = app.primary_setting().unwrap();
        assert_eq!(label, "Editar constructor de plugins");
        assert!(matches!(action, Action::Run(_)));
    }
    #[test]
    fn plugin_catalogue_hides_archived_history_without_inventing_an_empty_catalogue() {
        let jobs = json!([{"id":1,"plugin_id":"gone","state":"completed"},{"id":2,"plugin_id":"pending","state":"waiting_user"},{"id":3,"plugin_id":"cancelled","state":"cancelled","hidden":true}]);
        let ready = json!({"catalogue_status":"ready","plugins":[],"jobs":jobs});
        let rows = plugin_rows(&ready);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "2");
        let busy = json!({"catalogue_status":"busy","plugins":null,"jobs":[{"id":1,"plugin_id":"gone","state":"completed"}]});
        assert_eq!(plugin_rows(&busy).len(), 1);
        let published = json!({"catalogue_status":"ready","plugins":[{"manifest":{"id":"live","name":"Plugin"}}],"jobs":[{"id":1,"plugin_id":"live","state":"completed"}]});
        assert_eq!(plugin_rows(&published).len(), 2);
    }
}
