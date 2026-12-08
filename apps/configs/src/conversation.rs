use gennie_core::Result;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub read_files: bool,
    pub write_files: bool,
    pub run_commands: bool,
    pub local_actions: bool,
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
            model: "gpt-6-luna".into(),
            effort: "low".into(),
            personality: String::new(),
            instructions: String::new(),
        }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<()> {
        validate_text(&self.personality, 4000)?;
        validate_text(&self.instructions, 64000)?;
        if self.model.trim() != self.model
            || self.model.is_empty()
            || self.model.len() > 100
            || !self
                .model
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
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
