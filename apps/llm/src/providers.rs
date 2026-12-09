use gennie_configs::conversation::Provider;
use gennie_core::Result;
use std::{process::Command, sync::Arc};

const OPENAI_CHILD_KEY: &str = "GENNIE_CODEX_OPENAI_KEY";
const OPENROUTER_CHILD_KEY: &str = "GENNIE_CODEX_OPENROUTER_KEY";

#[derive(Clone, Default)]
pub struct ModelCredentials(Arc<Keys>);

#[derive(Default)]
struct Keys {
    openai: Option<String>,
    openrouter: Option<String>,
}

pub(crate) fn codex_id(provider: Provider) -> &'static str {
    match provider {
        Provider::Codex => "openai",
        Provider::OpenAi => "gennie_openai",
        Provider::OpenRouter => "gennie_openrouter",
    }
}

impl ModelCredentials {
    pub fn new(openai: Option<String>, openrouter: Option<String>) -> Self {
        Self(Arc::new(Keys { openai, openrouter }))
    }

    pub(crate) fn configure(&self, command: &mut Command, provider: Provider) -> Result<()> {
        for name in [
            "OPENAI_API_KEY",
            "OPENROUTER_API_KEY",
            "GENNIE_OPENROUTER_API_KEY",
            OPENAI_CHILD_KEY,
            OPENROUTER_CHILD_KEY,
        ] {
            command.env_remove(name);
        }
        let selected = codex_id(provider);
        command.args(["-c", &format!("model_provider=\"{selected}\"")]);
        for (kind, name, url, env, key, missing) in [
            (
                Provider::OpenAi,
                "OpenAI directo",
                "https://api.openai.com/v1",
                OPENAI_CHILD_KEY,
                self.0.openai.as_deref(),
                "Falta configurar OPENAI_API_KEY para OpenAI directo",
            ),
            (
                Provider::OpenRouter,
                "OpenRouter",
                "https://openrouter.ai/api/v1",
                OPENROUTER_CHILD_KEY,
                self.0.openrouter.as_deref(),
                "Falta configurar GENNIE_OPENROUTER_API_KEY para OpenRouter",
            ),
        ] {
            // Al reanudar, app-server consulta la definición del proveedor anterior.
            // Solo el proveedor seleccionado recibe una credencial en el proceso.
            let id = codex_id(kind);
            for setting in [
                format!("model_providers.{id}.name=\"{name}\""),
                format!("model_providers.{id}.base_url=\"{url}\""),
                format!("model_providers.{id}.env_key=\"{env}\""),
                format!("model_providers.{id}.wire_api=\"responses\""),
                format!("model_providers.{id}.requires_openai_auth=false"),
                format!("model_providers.{id}.supports_websockets=false"),
            ] {
                command.arg("-c").arg(setting);
            }
            if kind == provider {
                command.env(env, key.ok_or(missing)?);
            }
        }
        command.args(["-c", &format!("shell_environment_policy.exclude=[\"{OPENAI_CHILD_KEY}\",\"{OPENROUTER_CHILD_KEY}\"]")]);
        if provider == Provider::OpenRouter {
            // Las herramientas web de Gennie siguen disponibles por MCP.
            command.args(["-c", "web_search=\"disabled\""]);
        }
        Ok(())
    }
}
