//! Coordinación de la interacción por voz y transporte de audio en tiempo real.
pub mod audio;

use gennie_configs::LiveMode;
use gennie_core::{AppModule, AppState, Result};

pub struct LiveModule;
impl AppModule for LiveModule {
    fn name(&self) -> &'static str {
        "live"
    }
    fn start(&self, _: &AppState) -> Result<()> {
        Ok(())
    }
    fn stop(&self, _: &AppState) -> Result<()> {
        Ok(())
    }
}

pub struct Controller {
    enabled: bool,
    mode: LiveMode,
    active: bool,
}

impl Controller {
    pub fn new(enabled: bool, mode: LiveMode) -> Self {
        Self {
            enabled,
            mode,
            active: false,
        }
    }
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn owns_audio(&self) -> bool {
        self.active && self.mode == LiveMode::Codex
    }
    pub fn narrates_locally(&self) -> bool {
        self.active && self.mode == LiveMode::Local
    }
    pub fn start(
        &mut self,
        busy: bool,
        dictation: Option<&mut gennie_transcription::Controller>,
        voice: Option<&gennie_tts::Controller>,
        codex: impl FnOnce() -> Result<()>,
    ) -> Result<&'static str> {
        if !self.enabled {
            return Err("Modo en vivo desactivado".into());
        }
        if self.active {
            return Err("Ya hay una sesión en vivo".into());
        }
        if busy {
            return Err("Gennie está ocupado".into());
        }
        let status = match self.mode {
            LiveMode::Codex => {
                if let Some(voice) = voice {
                    voice.interrupt()?;
                }
                if let Some(dictation) = dictation {
                    dictation.cancel();
                }
                codex()?;
                "Preparando GPT Live…"
            }
            LiveMode::Local => {
                if !dictation.is_some_and(|c| c.settings.enabled)
                    || !voice.is_some_and(|c| c.settings().enabled)
                {
                    return Err("Activa el dictado y la voz para iniciar el modo local".into());
                }
                "Modo en vivo local · usa tu atajo de dictado"
            }
        };
        self.active = true;
        Ok(status)
    }
    pub fn stop(
        &mut self,
        dictation: Option<&mut gennie_transcription::Controller>,
        voice: Option<&gennie_tts::Controller>,
        codex: impl FnOnce(),
    ) -> Result<Option<&'static str>> {
        if !self.active {
            return Ok(None);
        }
        match self.mode {
            LiveMode::Codex => {
                codex();
                Ok(Some("Cerrando GPT Live…"))
            }
            LiveMode::Local => {
                if let Some(voice) = voice {
                    voice.interrupt()?;
                }
                if let Some(dictation) = dictation {
                    dictation.cancel();
                }
                self.active = false;
                Ok(Some("Modo en vivo local cerrado"))
            }
        }
    }
    pub fn reconcile(&mut self, pending: bool) -> bool {
        if self.owns_audio() && !pending {
            self.active = false;
            return true;
        }
        false
    }
}
