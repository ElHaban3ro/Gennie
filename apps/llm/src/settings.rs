use gennie_core::Result;
use gennie_db::Database;
pub use gennie_employees::Settings;

pub(crate) fn load(db: &Database) -> Result<Settings> {
    gennie_employees::runtime_settings(db, gennie_employees::Role::Bot)
}

pub(crate) fn save(db: &Database, settings: &Settings) -> Result<Settings> {
    settings.validate()?;
    let mut bot = gennie_employees::load(db, gennie_employees::Role::Bot)?;
    bot.read_files = settings.read_files;
    bot.write_files = settings.write_files;
    bot.run_commands = settings.run_commands;
    bot.local_actions = settings.local_actions;
    bot.provider = settings.provider.clone();
    bot.model = settings.model.clone();
    bot.effort = Some(settings.effort.clone());
    // La API anterior solo edita esos seis campos; conserva la personalización avanzada.
    Ok(gennie_employees::save(db, &bot)?.settings())
}
