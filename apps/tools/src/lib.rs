//! Herramientas del equipo local servidas por el host MCP de Gennie.
mod screen;

use gennie_core::{AppModule, AppState, Result};
use std::sync::Mutex;

#[derive(Clone, Debug, serde::Serialize)]
pub struct CatalogueEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub available: bool,
    pub requirement: &'static str,
}

impl ToolsModule {
    pub fn catalogue(tools_enabled: bool, chat_enabled: bool) -> Vec<CatalogueEntry> {
        let supported = screen::screen_capture_supported();
        vec![CatalogueEntry {
            id: screen::SCREEN_CAPTURE,
            name: "Captura de pantalla",
            description: "Captura un monitor o una región del escritorio del equipo donde se ejecuta Gennie.",
            available: supported && tools_enabled && chat_enabled,
            requirement: if !supported {
                "Requiere macOS."
            } else if !tools_enabled || !chat_enabled {
                "Requiere los módulos de Herramientas y Conversación activos."
            } else {
                "Solicítala desde un chat con permiso de Control de aplicaciones."
            },
        }]
    }
}

#[derive(Default)]
pub struct ToolsModule {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    active: bool,
    captures: Option<screen::CaptureDirectory>,
}

impl AppModule for ToolsModule {
    fn name(&self) -> &'static str {
        "tools"
    }

    fn start(&self, _: &AppState) -> Result<()> {
        self.state
            .lock()
            .map_err(|_| "Estado de herramientas inválido")?
            .active = true;
        Ok(())
    }

    fn stop(&self, _: &AppState) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Estado de herramientas inválido")?;
        *state = State::default();
        Ok(())
    }
}
