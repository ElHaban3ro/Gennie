use gennie_core::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Codex,
    OpenAi,
    OpenRouter,
}
impl Provider {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex_chatgpt",
            Self::OpenAi => "openai_responses",
            Self::OpenRouter => "openrouter_responses",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        [Self::Codex, Self::OpenAi, Self::OpenRouter]
            .into_iter()
            .find(|provider| provider.id() == id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub read_files: bool,
    pub write_files: bool,
    pub run_commands: bool,
    pub local_actions: bool,
    pub provider: String,
    pub model: String,
    pub effort: String,
    pub personality: String,
    pub instructions: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            read_files: true,
            write_files: true,
            run_commands: true,
            local_actions: true,
            provider: Provider::Codex.id().into(),
            model: "gpt-6-luna".into(),
            effort: "low".into(),
            personality: String::new(),
            instructions: String::new(),
        }
    }
}

impl Settings {
    pub fn provider(&self) -> Result<Provider> {
        Provider::from_id(&self.provider)
            .ok_or_else(|| "Proveedor de conversación no admitido".into())
    }

    pub fn validate(&self) -> Result<()> {
        let provider = self.provider()?;
        validate_text(&self.personality, 4000)?;
        validate_text(&self.instructions, 64000)?;
        if self.model.trim() != self.model
            || self.model.is_empty()
            || self.model.len() > 100
            || !self.model.chars().all(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(c, '-' | '_' | '.')
                    || (provider == Provider::OpenRouter && matches!(c, '/' | ':'))
            })
            || (provider == Provider::OpenRouter
                && !self.model.split_once('/').is_some_and(|(namespace, name)| {
                    !namespace.is_empty()
                        && !namespace.contains(':')
                        && !name.is_empty()
                        && !name.contains('/')
                }))
        {
            return Err("Identificador de modelo inválido".into());
        }
        if !["low", "medium", "high", "xhigh", "max", "ultra"].contains(&self.effort.as_str()) {
            return Err("Esfuerzo de razonamiento inválido".into());
        }
        if self.write_files && !self.read_files {
            return Err("Para escribir archivos también debe estar activada la lectura".into());
        }
        if self.local_actions && !self.run_commands {
            return Err("El control de otras apps requiere activar los comandos locales".into());
        }
        Ok(())
    }
}

impl Settings {
    /// Texto propio y editable de la instancia, sin sumar un rol oculto.
    pub fn agent_instructions(&self) -> String {
        format!(
            "Personalidad:\n{}\n\nInstrucciones:\n{}",
            self.personality, self.instructions
        )
    }
    /// Las sesiones auxiliares añaden el contrato de la operación al mismo perfil.
    pub fn role_instructions(&self, base: &str) -> String {
        format!(
            "{}\n\nContrato de esta operación:\n{base}",
            self.agent_instructions()
        )
    }
}

pub fn validate_text(text: &str, max: usize) -> Result<()> {
    if text.chars().count() > max
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
    {
        return Err("Texto demasiado largo o con caracteres no admitidos".into());
    }
    Ok(())
}
