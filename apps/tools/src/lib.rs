//! Herramientas del equipo local servidas por el host MCP de Gennie.
mod screen;

use gennie_core::{AppModule, AppState, Result};
use std::sync::Mutex;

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
