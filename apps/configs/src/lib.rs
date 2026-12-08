//! Configuración general y selección de integraciones para el siguiente arranque.
pub mod conversation;
pub mod voice;
use gennie_core::{AppModule, AppState, Migration, Result};
use gennie_db::{Database, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        sql: include_str!("../migrations/0001_modules.sql"),
    },
    Migration {
        version: 2,
        sql: include_str!("../migrations/0002_system_modes.sql"),
    },
];

pub const INTEGRATIONS: &[&str] = &[
    "assignments",
    "browser",
    "live",
    "llm",
    "plugins",
    "proactivity",
    "telegram",
    "transcription",
    "tts",
];

pub struct ConfigsModule;
impl AppModule for ConfigsModule {
    fn name(&self) -> &'static str {
        "configs"
    }
    fn migration_namespace(&self) -> &'static str {
        "bootstrap"
    }
    fn migrations(&self) -> &'static [Migration] {
        MIGRATIONS
    }
    fn start(&self, _: &AppState) -> Result<()> {
        Ok(())
    }
    fn stop(&self, _: &AppState) -> Result<()> {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatMode {
    Codex,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptionMode {
    Nemotron,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceMode {
    Kokoro,
    Inworld,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveMode {
    Codex,
    Local,
}
impl LiveMode {
    fn key(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Local => "local",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Modes {
    pub chat: ChatMode,
    pub transcription: TranscriptionMode,
    pub live: LiveMode,
}
pub fn modes(db: &Database) -> Result<Modes> {
    let (chat, transcription, live): (String, String, String) = db.with_connection(|c| {
        Ok(c.query_row(
            "SELECT chat,transcription,live FROM system_modes WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?)
    })?;
    Ok(Modes {
        chat: serde_json::from_value(chat.into())?,
        transcription: serde_json::from_value(transcription.into())?,
        live: serde_json::from_value(live.into())?,
    })
}
pub fn live_enabled(db: &Database) -> Result<bool> {
    db.with_connection(|c| {
        Ok(c.query_row(
            "SELECT coalesce((SELECT active FROM modules WHERE name='live'),1)",
            [],
            |r| r.get(0),
        )?)
    })
}

pub fn integrations(db: &Database, names: &[&str]) -> Result<BTreeMap<String, bool>> {
    db.with_connection(|c| {
        let mut query = c.prepare("SELECT active FROM modules WHERE name=?1")?;
        let mut values = BTreeMap::new();
        for name in names {
            values.insert((*name).to_owned(), query.query_row([name], |r| r.get(0))?);
        }
        Ok(values)
    })
}
pub fn save_general(
    db: &Database,
    modes: Modes,
    integrations: &BTreeMap<String, bool>,
) -> Result<()> {
    db.with_connection(|c| {
        let tx = c.transaction()?;
        tx.execute(
            "UPDATE system_modes SET chat=?1,transcription=?2,live=?3 WHERE id=1",
            params![
                match modes.chat {
                    ChatMode::Codex => "codex",
                },
                match modes.transcription {
                    TranscriptionMode::Nemotron => "nemotron",
                },
                modes.live.key()
            ],
        )?;
        for (name, active) in integrations {
            if !INTEGRATIONS.contains(&name.as_str()) {
                return Err("La integración no admite cambios de activación".into());
            }
            if tx.execute(
                "UPDATE modules SET active=?1 WHERE name=?2",
                params![active, name],
            )? != 1
            {
                return Err("La integración ya no está disponible".into());
            }
        }
        tx.commit()?;
        Ok(())
    })
}

pub fn register(db: &Database, modules: &[Arc<dyn AppModule>]) -> Result<BTreeSet<String>> {
    db.migrate("bootstrap", MIGRATIONS)?;
    db.with_connection(|connection| {
        let tx = connection.transaction()?;
        if modules.iter().any(|module| module.name() == "llm") {
            // Conserva la elección del módulo anterior al renombrarlo.
            tx.execute(
                "INSERT INTO modules(name,active) SELECT 'llm',active FROM modules WHERE name='codex' ON CONFLICT(name) DO NOTHING",
                [],
            )?;
        }
        if modules.iter().any(|module| module.name() == "assignments") {
            // Conserva la elección anterior y retira solo la identidad de módulo sustituida.
            tx.execute("INSERT INTO modules(name,active) SELECT 'assignments',active FROM modules WHERE name='events' ON CONFLICT(name) DO NOTHING", [])?;
            tx.execute("DELETE FROM modules WHERE name='events'", [])?;
        }
        let mut active = BTreeSet::new();
        for module in modules {
            tx.execute(
                "INSERT INTO modules(name,active) VALUES(?1,?2) ON CONFLICT(name) DO NOTHING",
                gennie_db::params![module.name(), module.active_by_default()],
            )?;
            let enabled: bool = tx.query_row(
                "SELECT active FROM modules WHERE name=?1",
                [module.name()],
                |row| row.get(0),
            )?;
            if enabled {
                active.insert(module.name().into());
            }
        }
        tx.commit()?;
        Ok(active)
    })
}

pub fn reduced_motion(db: &gennie_db::Database) -> Result<bool> {
    db.with_connection(|c| {
        Ok(c.query_row(
            "SELECT reduced_motion FROM presence_preferences WHERE id=1",
            [],
            |r| r.get(0),
        )?)
    })
}
pub fn save_reduced_motion(db: &gennie_db::Database, value: bool) -> Result<()> {
    db.with_connection(|c|{c.execute("UPDATE presence_preferences SET reduced_motion=?1,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=1",[value])?;Ok(())})
}
