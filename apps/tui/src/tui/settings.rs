use super::*;
use serde::Serialize;
use serde_json::json;

pub(super) struct Form {
    pub title: &'static str,
    pub fields: Vec<Field>,
    pub selected: usize,
    pub editing: Option<Editor>,
    values: Value,
    original: Value,
    pub save: Save,
    notice: Option<String>,
}

pub(super) struct Field {
    key: &'static str,
    pub label: &'static str,
    kind: Kind,
}
enum Kind {
    Text,
    Number { optional: bool },
    Choice(Vec<(String, Value)>),
    Toggle,
}

impl Field {
    fn text(key: &'static str, label: &'static str) -> Self {
        Self {
            key,
            label,
            kind: Kind::Text,
        }
    }
    fn number(key: &'static str, label: &'static str, optional: bool) -> Self {
        Self {
            key,
            label,
            kind: Kind::Number { optional },
        }
    }
    fn choice(key: &'static str, label: &'static str, choices: &[(&str, &str)]) -> Self {
        Self {
            key,
            label,
            kind: Kind::Choice(
                choices
                    .iter()
                    .map(|(text, value)| ((*text).into(), Value::from(*value)))
                    .collect(),
            ),
        }
    }
    fn toggle(key: &'static str, label: &'static str) -> Self {
        Self {
            key,
            label,
            kind: Kind::Toggle,
        }
    }
}

impl Form {
    fn new(title: &'static str, source: impl Serialize, fields: Vec<Field>, save: Save) -> Self {
        let values = serde_json::to_value(source).expect("ajustes serializables");
        Self {
            title,
            fields,
            selected: 0,
            editing: None,
            original: values.clone(),
            values,
            save,
            notice: None,
        }
    }

    pub fn general(source: api::GeneralSettings, save: Save) -> Self {
        const TOGGLES: &[(&str, &str)] = &[
            ("llm", "Conversación"),
            ("transcription", "Transcripción"),
            ("tts", "Voz de salida"),
            ("live", "Modo en vivo"),
            ("assignments", "Encargos"),
            ("plugins", "Plugins"),
            ("browser", "Gennie Web"),
            ("proactivity", "Proactividad"),
            ("telegram", "Telegram"),
        ];
        let mut values = json!(source.integrations);
        values["live_mode"] = json!(source.modes.live);
        let mut fields = vec![Field::choice(
            "live_mode",
            "Motor de voz en vivo",
            &[
                ("GPT Live (Codex)", "codex"),
                ("Dictado y voz de Gennie", "local"),
            ],
        )];
        fields.extend(
            TOGGLES
                .iter()
                .map(|&(key, label)| Field::toggle(key, label)),
        );
        let mut form = Self::new(
            "Modos e integraciones",
            values,
            fields,
            Arc::new(move |text| {
                let mut values: serde_json::Map<String, Value> =
                    serde_json::from_str(&text).map_err(|err| err.to_string())?;
                let live =
                    serde_json::from_value(values.remove("live_mode").unwrap_or(Value::Null))
                        .map_err(|err| err.to_string())?;
                let mut updated = source.clone();
                updated.modes.live = live;
                updated.integrations =
                    serde_json::from_value(Value::Object(values)).map_err(|err| err.to_string())?;
                save(serde_json::to_string(&updated).map_err(|err| err.to_string())?)
            }),
        );
        form.notice = Some("Los cambios se aplican al volver a abrir Gennie.".into());
        form
    }

    pub fn assistant(source: api::AssistantSettings, save: Save) -> Self {
        Self::new(
            "Conversación y permisos",
            source,
            vec![
                Field::text("model", "Modelo"),
                Field::choice(
                    "effort",
                    "Esfuerzo",
                    &[
                        ("Bajo", "low"),
                        ("Medio", "medium"),
                        ("Alto", "high"),
                        ("Muy alto", "xhigh"),
                        ("Máximo", "max"),
                        ("Ultra", "ultra"),
                    ],
                ),
                Field::toggle("read_files", "Leer archivos"),
                Field::toggle("write_files", "Editar archivos"),
                Field::toggle("run_commands", "Ejecutar comandos"),
                Field::toggle("local_actions", "Controlar aplicaciones"),
            ],
            save,
        )
    }

    pub fn plugin_builder(source: Value, save: Save) -> Self {
        let mut form = Self::new(
            "Constructor de plugins",
            source,
            vec![
                Field::text("model", "Modelo"),
                Field::choice(
                    "effort",
                    "Esfuerzo",
                    &[
                        ("Bajo", "low"),
                        ("Medio", "medium"),
                        ("Alto", "high"),
                        ("Muy alto", "xhigh"),
                        ("Máximo", "max"),
                        ("Ultra", "ultra"),
                    ],
                ),
            ],
            save,
        );
        form.notice = Some(
            "Se aplica a las próximas construcciones. El modelo del chat se configura por separado."
                .into(),
        );
        form
    }

    pub fn voice(source: api::VoiceSettings, save: Save) -> Self {
        Self::new(
            "Voz de salida",
            source,
            vec![
                Field::toggle("enabled", "Habilitar voz"),
                Field::choice(
                    "provider",
                    "Proveedor",
                    &[
                        ("Kokoro · local", "kokoro"),
                        ("Inworld · remoto", "inworld"),
                    ],
                ),
                Field::choice(
                    "voice",
                    "Voz Kokoro",
                    &[
                        ("Dora", "ef_dora"),
                        ("Álex", "em_alex"),
                        ("Santa", "em_santa"),
                    ],
                ),
                Field::number("unload_minutes", "Liberar Kokoro tras (min)", true),
                Field::text("inworld_voice", "ID de voz de Inworld"),
                Field::text("inworld_language", "Idioma de Inworld"),
                Field::choice(
                    "inworld_model",
                    "Modelo Inworld",
                    &[
                        ("TTS 2 Flash", "inworld-tts-2-flash"),
                        ("TTS 2", "inworld-tts-2"),
                    ],
                ),
                Field::choice(
                    "inworld_delivery",
                    "Interpretación",
                    &[
                        ("Estable", "STABLE"),
                        ("Equilibrada", "BALANCED"),
                        ("Creativa", "CREATIVE"),
                    ],
                ),
                Field::choice(
                    "inworld_normalization",
                    "Normalización",
                    &[
                        ("Automática", "AUTO"),
                        ("Activada", "ON"),
                        ("Desactivada", "OFF"),
                    ],
                ),
                Field::number("speed_percent", "Velocidad (%)", false),
            ],
            save,
        )
    }

    pub fn dictation(
        source: api::DictationSettings,
        devices: Result<Vec<String>>,
        save: Save,
    ) -> Self {
        let (devices, notice) = match devices {
            Ok(names) if names.is_empty() => (names, Some("No se detectaron micrófonos.".into())),
            Ok(names) => (names, None),
            Err(error) => (
                Vec::new(),
                Some(format!("No se pudieron enumerar los micrófonos: {error}")),
            ),
        };
        let mut options = vec![("Entrada del sistema".into(), Value::Null)];
        for name in source.microphone.iter().cloned().chain(devices) {
            let value = Value::from(name.clone());
            if !options.iter().any(|(_, current)| current == &value) {
                options.push((name, value));
            }
        }
        let mut form = Self::new(
            "Dictado y micrófono",
            source,
            vec![
                Field::toggle("enabled", "Habilitar dictado"),
                Field::text("shortcut", "Atajo global"),
                Field::toggle("hold", "Mantener pulsado para dictar"),
                Field {
                    key: "microphone",
                    label: "Micrófono",
                    kind: Kind::Choice(options),
                },
                Field::number("unload_minutes", "Liberar Nemotron tras (min)", false),
            ],
            save,
        );
        form.notice = notice;
        form
    }

    pub fn visible(&self) -> Vec<usize> {
        let inworld = self.values["provider"] == "inworld";
        self.fields
            .iter()
            .enumerate()
            .filter_map(|(index, field)| {
                let display = match field.key {
                    "voice" => !inworld,
                    "unload_minutes" if self.values.get("provider").is_some() => !inworld,
                    "inworld_delivery" => {
                        inworld && self.values["inworld_model"] == "inworld-tts-2-flash"
                    }
                    key if key.starts_with("inworld_") => inworld,
                    _ => true,
                };
                display.then_some(index)
            })
            .collect()
    }

    pub fn note(&self) -> &str {
        if let Some(notice) = &self.notice {
            notice
        } else if self.values["provider"] == "inworld" {
            "Inworld recibe el texto de la respuesta y puede generar cargos."
        } else if self.values.get("provider").is_some() {
            "Deja vacío el plazo para mantener Kokoro cargado."
        } else {
            ""
        }
    }

    pub fn display(&self, index: usize) -> String {
        let field = &self.fields[index];
        let value = &self.values[field.key];
        match &field.kind {
            Kind::Toggle => {
                if value == true {
                    "Sí".into()
                } else {
                    "No".into()
                }
            }
            Kind::Choice(choices) => choices
                .iter()
                .find(|(_, candidate)| candidate == value)
                .map(|(label, _)| label.clone())
                .unwrap_or_else(|| value.as_str().unwrap_or("").into()),
            Kind::Number { optional: true } if value.is_null() => "Mantener cargado".into(),
            Kind::Number { .. } => value.to_string(),
            Kind::Text => value.as_str().unwrap_or("").into(),
        }
    }

    pub fn change(&mut self, forward: bool, edit: bool) {
        let field = &self.fields[self.visible()[self.selected]];
        let value = &mut self.values[field.key];
        match &field.kind {
            Kind::Toggle => *value = Value::from(*value != true),
            Kind::Choice(options) => {
                let index = options.iter().position(|(_, option)| option == value);
                let next = match index {
                    None => 0,
                    Some(index) if forward => (index + 1) % options.len(),
                    Some(index) => (index + options.len() - 1) % options.len(),
                };
                *value = options[next].1.clone();
                if field.key == "provider" {
                    let speed = self.values["speed_percent"].as_u64().unwrap_or(100);
                    if self.values["provider"] == "kokoro" {
                        self.values["speed_percent"] = Value::from(speed.clamp(70, 130));
                    }
                }
            }
            _ if edit => {
                let initial = if let Some(text) = value.as_str() {
                    text.into()
                } else if value.is_null() {
                    String::new()
                } else {
                    value.to_string()
                };
                let mut input = Editor::new(initial);
                input.key(KeyEvent::from(KeyCode::End), false);
                self.editing = Some(input);
            }
            _ => {}
        }
    }

    pub fn finish_field(&mut self) -> Result<()> {
        let Some(input) = &self.editing else {
            return Ok(());
        };
        let field = &self.fields[self.visible()[self.selected]];
        let text = input.text.trim();
        self.values[field.key] = match field.kind {
            Kind::Number { optional: true } if text.is_empty() => Value::Null,
            Kind::Number { .. } => Value::from(
                text.parse::<u32>()
                    .map_err(|_| format!("{} requiere un número entero.", field.label))?,
            ),
            _ => Value::from(text),
        };
        self.editing = None;
        Ok(())
    }

    pub fn dirty(&self) -> bool {
        self.editing.is_some() || self.values != self.original
    }

    pub fn payload(&self) -> String {
        self.values.to_string()
    }
}
