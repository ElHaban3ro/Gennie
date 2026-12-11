//! Perfiles, configuración y permisos efectivos de los empleados.
pub mod appearance;
pub mod avatar;
pub mod traces;
use gennie_configs::conversation::validate_text;
pub use gennie_configs::conversation::{Provider, Settings};
use gennie_core::{AppModule, AppState, Migration};

pub const CATALOG_MIGRATION: Migration = Migration {
    version: 17,
    sql: include_str!("../migrations/catalog.sql"),
};

pub struct EmployeesModule;
impl AppModule for EmployeesModule {
    fn name(&self) -> &'static str {
        "employees"
    }
    fn optional_dependencies(&self) -> &'static [&'static str] {
        &["llm", "presence"]
    }
    fn migrations(&self) -> &'static [Migration] {
        &[
            Migration {
                version: 1,
                sql: include_str!("../migrations/0001_import_appearance.sql"),
            },
            Migration {
                version: 2,
                sql: include_str!("../migrations/0002_ca2web.sql"),
            },
            Migration {
                version: 3,
                sql: include_str!("../migrations/0003_ca2web_boss.sql"),
            },
            Migration {
                version: 4,
                sql: include_str!("../migrations/0004_enable_builtin_profiles.sql"),
            },
        ]
    }
    fn start(&self, _: &AppState) -> Result<()> {
        Ok(())
    }
    fn stop(&self, _: &AppState) -> Result<()> {
        Ok(())
    }
}
use gennie_core::Result;
use gennie_db::{Database, SqliteConnection, params};
use serde::{Deserialize, Serialize};

/// Estado esperado de habilitación, separado de fallos de lectura o validación.
#[derive(Debug)]
pub struct HelperDisabled;
impl std::fmt::Display for HelperDisabled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("El helper está desactivado")
    }
}
impl std::error::Error for HelperDisabled {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Bot,
    Helper,
    Guide,
}
impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bot => "bot",
            Self::Helper => "helper",
            Self::Guide => "guide",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Bot => "gennie",
            Self::Helper => "plugin_builder",
            Self::Guide => "proactivity_guide",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub role: String,
    pub revision: i64,
    pub enabled: bool,
    pub provider: String,
    pub model: String,
    pub effort: Option<String>,
    pub personality: String,
    pub instructions: String,
    pub read_files: bool,
    pub write_files: bool,
    pub run_commands: bool,
    pub local_actions: bool,
}
impl Profile {
    pub fn is_base(&self) -> bool {
        [Role::Bot, Role::Helper, Role::Guide]
            .iter()
            .any(|role| role.id() == self.id)
    }
    pub fn validate(&self) -> Result<()> {
        if self.id.is_empty() || self.id.len() > 100 || self.revision < 1 {
            return Err("Identidad o proveedor de empleado inválido".into());
        }
        validate_label(&self.name, 200)?;
        validate_label(&self.role, 80)?;
        if let Some(role) = [Role::Bot, Role::Helper, Role::Guide]
            .into_iter()
            .find(|role| role.id() == self.id)
            && self.role != role.as_str()
        {
            return Err("No se puede cambiar el tipo de un empleado base".into());
        }
        let llm = Provider::from_id(&self.provider).is_some();
        let decisions = matches!(
            self.provider.as_str(),
            "openrouter_decisions" | "openai_decisions"
        );
        let provider_supported = match self.role.as_str() {
            "bot" | "helper" => llm,
            "guide" => decisions,
            _ => llm || decisions,
        };
        if !provider_supported {
            return Err("Tipo y proveedor de empleado incompatibles".into());
        }
        validate_text(&self.personality, 4000)?;
        validate_text(&self.instructions, 64000)?;
        if decisions {
            let model_supported = matches!(
                (self.provider.as_str(), self.model.as_str()),
                (
                    "openrouter_decisions",
                    "typesafe/jev-1.14" | "openai/gpt-6-luna-decisions"
                ) | ("openai_decisions", "gpt-6-luna")
            );
            if !model_supported {
                return Err("El modelo no está disponible para el proveedor del Guía".into());
            }
            if self.effort.is_some()
                || self.read_files
                || self.write_files
                || self.run_commands
                || self.local_actions
            {
                return Err("La guía solo admite clasificación remota sin herramientas".into());
            }
        } else {
            if self.id == Role::Bot.id() && !self.enabled {
                return Err("El bot se desactiva desde el módulo de conversación".into());
            }
            self.settings().validate()?;
        }
        Ok(())
    }
    pub fn settings(&self) -> Settings {
        Settings {
            read_files: self.read_files,
            write_files: self.write_files,
            run_commands: self.run_commands,
            local_actions: self.local_actions,
            provider: self.provider.clone(),
            model: self.model.clone(),
            effort: self.effort.clone().unwrap_or_default(),
            personality: self.personality.clone(),
            instructions: self.instructions.clone(),
        }
    }
}
fn validate_label(text: &str, max: usize) -> Result<()> {
    if text.trim().is_empty()
        || text.trim() != text
        || text.chars().count() > max
        || text.chars().any(char::is_control)
    {
        return Err("Nombre o tipo de empleado vacío, demasiado largo o inválido".into());
    }
    Ok(())
}

fn read(connection: &SqliteConnection, id: &str) -> Result<Profile> {
    let profile = connection.query_row(
        "SELECT p.id,p.revision,p.enabled,p.provider,p.model,p.effort,p.personality,p.instructions,p.read_files,p.write_files,p.run_commands,p.local_actions,p.name,p.role FROM employees p WHERE p.id=?1",
        params![id],
        |r| Ok(Profile {id:r.get(0)?, revision:r.get(1)?, enabled:r.get(2)?,provider:r.get(3)?,model:r.get(4)?,effort:r.get(5)?,personality:r.get(6)?,instructions:r.get(7)?,read_files:r.get(8)?,write_files:r.get(9)?,run_commands:r.get(10)?,local_actions:r.get(11)?,name:r.get(12)?,role:r.get(13)?}),
    )?;
    profile.validate()?;
    Ok(profile)
}
pub fn load(db: &Database, role: Role) -> Result<Profile> {
    load_by_id(db, role.id())
}
/// Las integraciones pueden referenciar cualquier instancia sin reemplazar las bases.
pub fn load_by_id(db: &Database, id: &str) -> Result<Profile> {
    db.with_connection(|c| read(c, id))
}
pub fn list(db: &Database) -> Result<Vec<Profile>> {
    db.with_connection(|c| {
        let mut statement = c.prepare("SELECT id FROM employees ORDER BY CASE id WHEN 'gennie' THEN 0 WHEN 'plugin_builder' THEN 1 WHEN 'proactivity_guide' THEN 2 ELSE 3 END, updated_at, id")?;
        let ids = statement.query_map([], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        ids.iter().map(|id| read(c, id))
            .collect()
    })
}

pub fn retire_legacy_builder(db: &Database) -> Result<()> {
    db.with_connection(|c| {
        c.execute("DELETE FROM employees WHERE id='plugin_builder'", [])?;
        Ok(())
    })
}
/// Lee perfil y límite del bot bajo el mismo lock; no añade permisos a una delegación.
pub fn runtime_settings(db: &Database, role: Role) -> Result<Settings> {
    runtime_settings_by_id(db, role.id())
}
/// Ajustes reutilizables, siempre limitados por los permisos del bot principal.
pub fn runtime_settings_by_id(db: &Database, id: &str) -> Result<Settings> {
    db.with_connection(|c| {
        let profile = read(c, id)?;
        if Provider::from_id(&profile.provider).is_none() {
            return Err("Este empleado no ejecuta sesiones de conversación".into());
        }
        if !profile.enabled {
            return Err(Box::new(HelperDisabled));
        }
        let mut settings = profile.settings();
        let ceiling = read(c, Role::Bot.id())?;
        settings.read_files &= ceiling.read_files;
        settings.write_files &= ceiling.write_files;
        settings.run_commands &= ceiling.run_commands;
        settings.local_actions &= ceiling.local_actions;
        settings.validate()?;
        Ok(settings)
    })
}
/// El revision recibido es la revisión esperada; devuelve el perfil confirmado.
pub fn save(db: &Database, profile: &Profile) -> Result<Profile> {
    save_with_avatar(db, profile, None)
}

/// Confirma la configuración y el cambio de imagen sobre la misma revisión.
pub fn save_with_avatar(
    db: &Database,
    profile: &Profile,
    avatar: Option<&[u8]>,
) -> Result<Profile> {
    profile.validate()?;
    let image = avatar::prepare_update(avatar)?;
    db.with_connection(|c| {
        let tx = c.transaction()?;
        let changed = tx.execute(
            "UPDATE employees SET revision=revision+1,enabled=?1,model=?2,effort=?3,read_files=?4,write_files=?5,run_commands=?6,local_actions=?7,name=?8,role=?9,provider=?10,personality=?13,instructions=?14,
             avatar_png=CASE WHEN ?15 THEN ?16 ELSE avatar_png END,avatar_revision=avatar_revision+?15,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?11 AND revision=?12",
            params![profile.enabled,profile.model,profile.effort,profile.read_files,profile.write_files,profile.run_commands,profile.local_actions,profile.name,profile.role,profile.provider,profile.id,profile.revision,profile.personality,profile.instructions,avatar.is_some(),image],
        )?;
        if changed != 1 { return Err("El empleado cambió. Recarga su configuración antes de guardar".into()); }
        let saved = read(&tx, &profile.id)?;
        tx.commit()?;
        Ok(saved)
    })
}

/// Crear no activa trabajos, chats o consumidores; la identidad la genera el host.
pub fn create(db: &Database, draft: &Profile) -> Result<Profile> {
    db.with_connection(|c| {
        let tx = c.transaction()?;
        let mut profile = draft.clone();
        profile.id = tx.query_row("SELECT 'employee_' || lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        profile.revision = 1;
        profile.validate()?;
        tx.execute("INSERT INTO employees (id,name,role,provider,revision,enabled,model,effort,read_files,write_files,run_commands,local_actions,personality,instructions) VALUES (?1,?2,?3,?4,1,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![profile.id,profile.name,profile.role,profile.provider,profile.enabled,profile.model,profile.effort,profile.read_files,profile.write_files,profile.run_commands,profile.local_actions,profile.personality,profile.instructions])?;
        let saved = read(&tx, &profile.id)?;
        tx.commit()?;
        Ok(saved)
    })
}

pub fn remove(db: &Database, id: &str, revision: i64) -> Result<()> {
    db.with_connection(|c| {
        let tx = c.transaction()?;
        let changed = tx.execute(
            "DELETE FROM employees WHERE id=?1 AND revision=?2 AND id NOT IN ('gennie','plugin_builder','proactivity_guide')",
            params![id, revision],
        )?;
        if changed != 1 {
            return Err(
                "No se puede eliminar una base o una instancia modificada; recarga el catálogo"
                    .into(),
            );
        }
        tx.commit()?;
        Ok(())
    })
}
