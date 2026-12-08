use gennie_core::Result;
use gennie_db::{Database, SqliteConnection, params};
use gennie_employees::{
    Profile, Role, Settings, create, list, load_by_id, remove, runtime_settings,
    runtime_settings_by_id,
};

fn has_catalog(db: &Database) -> bool {
    db.with_connection(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='employees')",
            [],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

fn load(db: &Database, role: Role) -> Result<Profile> {
    if has_catalog(db) {
        return gennie_employees::load(db, role);
    }
    db.with_connection(|c| legacy_read(c, role.id()))
}

fn save(db: &Database, profile: &Profile) -> Result<Profile> {
    if has_catalog(db) {
        return gennie_employees::save(db, profile);
    }
    legacy_save(db, profile)
}
fn legacy_read(connection: &SqliteConnection, id: &str) -> Result<Profile> {
    let profile = connection.query_row(
        "SELECT p.id,p.revision,p.enabled,p.provider,p.model,p.effort,c.personality,c.instructions,p.read_files,p.write_files,p.run_commands,p.local_actions,p.name,p.role FROM llm_architect_profiles p JOIN llm_architect_prompts c ON c.architect_id=p.id WHERE p.id=?1",
        params![id],
        |r| Ok(Profile {id:r.get(0)?, revision:r.get(1)?, enabled:r.get(2)?,provider:r.get(3)?,model:r.get(4)?,effort:r.get(5)?,personality:r.get(6)?,instructions:r.get(7)?,read_files:r.get(8)?,write_files:r.get(9)?,run_commands:r.get(10)?,local_actions:r.get(11)?,name:r.get(12)?,role:r.get(13)?}),
    )?;
    profile.validate()?;
    Ok(profile)
}
fn legacy_save(db: &Database, profile: &Profile) -> Result<Profile> {
    profile.validate()?;
    db.with_connection(|c| {
        let tx = c.transaction()?;
        let table = if profile.is_base() { "llm_architects" } else { "llm_architect_instances" };
        let changed = tx.execute(
            &format!("UPDATE {table} SET revision=revision+1,enabled=?1,model=?2,effort=?3,read_files=?4,write_files=?5,run_commands=?6,local_actions=?7,name=?8,role=?9,provider=?10,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?11 AND revision=?12"),
            params![profile.enabled,profile.model,profile.effort,profile.read_files,profile.write_files,profile.run_commands,profile.local_actions,profile.name,profile.role,profile.provider,profile.id,profile.revision],
        )?;
        if changed != 1 { return Err("El arquitecto cambió. Recarga su configuración antes de guardar".into()); }
        let changed = tx.execute("UPDATE llm_architect_prompts SET personality=?1,instructions=?2 WHERE architect_id=?3", params![profile.personality, profile.instructions, profile.id])?;
        if changed != 1 { return Err("No existe la configuración del arquitecto".into()); }
        if profile.id == Role::Bot.id() {
            let changed = tx.execute("UPDATE llm_preferences SET read_files=?1,write_files=?2,run_commands=?3,local_actions=?4,model=?5,effort=?6,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=1",params![profile.read_files,profile.write_files,profile.run_commands,profile.local_actions,profile.model,profile.effort])?;
            if changed != 1 { return Err("No existe la fila de ajustes de conversación".into()); }
        }
        let saved = legacy_read(&tx, &profile.id)?;
        tx.commit()?;
        Ok(saved)
    })
}

use crate::LlmModule;
use gennie_core::AppModule;

fn database() -> Database {
    let db = Database::memory().unwrap();
    let module = LlmModule::default();
    db.migrate(module.name(), module.migrations()).unwrap();
    db
}

#[test]
fn background_contract_preserves_profile_preferences_and_does_not_reseed_edits() {
    let module = LlmModule::default();
    for full in [false, true] {
        let db = Database::memory().unwrap();
        db.migrate(module.name(), &module.migrations()[..15])
            .unwrap();
        let mut bot = load(&db, Role::Bot).unwrap();
        bot.model = "kept-model".into();
        bot.effort = Some("medium".into());
        bot.personality = "Mi tono".into();
        bot.instructions = if full {
            "x".repeat(64000)
        } else {
            "Mi instrucción propia".into()
        };
        let saved = save(&db, &bot).unwrap();
        let helper = load(&db, Role::Helper).unwrap();
        db.migrate(module.name(), module.migrations()).unwrap();
        let mut migrated = load(&db, Role::Bot).unwrap();
        assert_eq!(migrated.model, saved.model);
        assert_eq!(migrated.effort, saved.effort);
        assert_eq!(migrated.personality, saved.personality);
        assert_eq!(migrated.run_commands, saved.run_commands);
        assert_eq!(migrated.local_actions, saved.local_actions);
        assert_eq!(load(&db, Role::Helper).unwrap(), helper);
        if full {
            assert_eq!(migrated, saved);
        } else {
            assert!(migrated.instructions.starts_with(&saved.instructions));
            assert!(
                migrated
                    .instructions
                    .contains("No esperes con plugin_build_wait")
            );
        }
        migrated.instructions = "Edición posterior".into();
        let edited = save(&db, &migrated).unwrap();
        db.migrate(module.name(), module.migrations()).unwrap();
        assert_eq!(load(&db, Role::Bot).unwrap(), edited);
    }
}

#[test]
fn builder_integration_guidance_preserves_settings_and_custom_instructions() {
    let module = LlmModule::default();
    let db = Database::memory().unwrap();
    db.migrate(module.name(), &module.migrations()[..13])
        .unwrap();
    let mut helper = load(&db, Role::Helper).unwrap();
    helper.model = "gpt-6.2-sol".into();
    helper.effort = Some("medium".into());
    helper
        .instructions
        .push_str("\nPreferencia propia conservada.");
    let saved = save(&db, &helper).unwrap();
    let bot = load(&db, Role::Bot).unwrap();
    db.migrate(module.name(), &module.migrations()[..14])
        .unwrap();
    let migrated = load(&db, Role::Helper).unwrap();
    assert!(
        migrated
            .instructions
            .starts_with("## Comprobaciones generales de integración")
    );
    assert!(migrated.instructions.ends_with(&saved.instructions));
    assert_eq!(migrated.model, saved.model);
    assert_eq!(migrated.effort, saved.effort);
    assert_eq!(migrated.personality, saved.personality);
    assert_eq!(migrated.read_files, saved.read_files);
    assert_eq!(migrated.write_files, saved.write_files);
    assert_eq!(migrated.run_commands, saved.run_commands);
    assert_eq!(migrated.local_actions, saved.local_actions);
    assert_eq!(migrated.revision, saved.revision + 1);
    assert_eq!(load(&db, Role::Bot).unwrap(), bot);
    db.migrate(module.name(), &module.migrations()[..14])
        .unwrap();
    assert_eq!(load(&db, Role::Helper).unwrap(), migrated);
}

#[test]
fn builder_integration_guidance_does_not_truncate_a_full_custom_prompt() {
    let module = LlmModule::default();
    let db = Database::memory().unwrap();
    db.migrate(module.name(), &module.migrations()[..13])
        .unwrap();
    let mut helper = load(&db, Role::Helper).unwrap();
    helper.instructions = "x".repeat(64000);
    let saved = save(&db, &helper).unwrap();
    db.migrate(module.name(), module.migrations()).unwrap();
    assert_eq!(load(&db, Role::Helper).unwrap(), saved);
}

#[test]
fn builder_migration_removes_obsolete_execution_contract_and_preserves_custom_text() {
    let module = LlmModule::default();
    let db = Database::memory().unwrap();
    db.migrate(module.name(), &module.migrations()[..12])
        .unwrap();
    let mut helper = load(&db, Role::Helper).unwrap();
    helper
        .instructions
        .push_str("\n\nPreferencia propia conservada.");
    let saved = save(&db, &helper).unwrap();
    db.migrate(module.name(), module.migrations()).unwrap();
    let migrated = load(&db, Role::Helper).unwrap();
    assert!(
        !migrated
            .instructions
            .contains("Para cualquier lógica de lectura o escritura usa transport=program")
    );
    assert!(
        !migrated
            .instructions
            .contains("reintenta hasta tres veces solo timeouts")
    );
    assert!(migrated.instructions.contains("postcondition"));
    assert!(
        migrated
            .instructions
            .ends_with("Preferencia propia conservada.")
    );
    assert_eq!(migrated.personality, saved.personality);
    db.migrate(module.name(), module.migrations()).unwrap();
    assert_eq!(load(&db, Role::Helper).unwrap(), migrated);
}

#[test]
fn discovery_migration_preserves_existing_prompt_and_respects_length_limit() {
    let module = LlmModule::default();
    for full in [false, true] {
        let db = Database::memory().unwrap();
        db.migrate(module.name(), &module.migrations()[..11])
            .unwrap();
        let original = if full {
            "x".repeat(64_000)
        } else {
            "Instrucción propia 🐧".into()
        };
        db.with_connection(|c| {
            c.execute(
                "UPDATE llm_architect_prompts SET instructions=?1 WHERE architect_id='gennie'",
                [&original],
            )?;
            Ok(())
        })
        .unwrap();
        let helper = load(&db, Role::Helper).unwrap();
        db.migrate(module.name(), &module.migrations()[..12])
            .unwrap();
        let bot = load(&db, Role::Bot).unwrap();
        if full {
            assert_eq!(bot.instructions, original);
        } else {
            assert!(bot.instructions.starts_with(&original));
            assert!(
                bot.instructions.contains("antes de preguntar")
                    || bot.instructions.contains("Antes de preguntar")
            );
            assert!(bot.instructions.contains("assignments_list"));
            assert!(bot.instructions.contains("browser_plugins"));
        }
        assert_eq!(load(&db, Role::Helper).unwrap(), helper);
        db.migrate(module.name(), &module.migrations()[..12])
            .unwrap();
        assert_eq!(load(&db, Role::Bot).unwrap(), bot);
    }
}
#[test]
fn profiles_expose_their_real_instructions_and_personality() {
    let db = database();
    let bot = load(&db, Role::Bot).unwrap();
    let helper = load(&db, Role::Helper).unwrap();
    let guide = load(&db, Role::Guide).unwrap();
    assert!(bot.personality.contains("Habla en español"));
    assert!(bot.instructions.contains("Eres Gennie"));
    assert!(
        bot.instructions
            .contains("Encargos dispone de un ejecutor local")
    );
    assert!(helper.personality.contains("ingeniero de automatización"));
    assert!(
        helper
            .instructions
            .contains("Ciclo de trabajo y recuperación")
    );
    assert!(guide.instructions.contains("propuesta para el bot"));
}

#[test]
fn saving_bot_and_builder_replaces_their_own_config_without_hidden_defaults() {
    let db = database();
    for role in [Role::Bot, Role::Helper] {
        let mut profile = load(&db, role).unwrap();
        let previous = profile.instructions.clone();
        profile.personality = format!("Personalidad propia {}", role.as_str());
        profile.instructions = format!("Instrucciones completas {}", role.as_str());
        let saved = save(&db, &profile).unwrap();
        assert_eq!(load_by_id(&db, &saved.id).unwrap(), saved);
        let settings = runtime_settings(&db, role).unwrap();
        assert_eq!(settings.personality, saved.personality);
        assert_eq!(settings.instructions, saved.instructions);
        let prompt = settings.agent_instructions();
        assert!(prompt.contains(&saved.personality));
        assert!(prompt.contains(&saved.instructions));
        assert!(!prompt.contains(&previous));
        assert!(!prompt.contains("Personalización"));
        let mut empty = saved;
        empty.personality.clear();
        empty.instructions.clear();
        save(&db, &empty).unwrap();
        let cleared = runtime_settings(&db, role).unwrap();
        assert!(cleared.personality.is_empty());
        assert!(cleared.instructions.is_empty());
        assert!(!cleared.agent_instructions().contains(&previous));
    }
}

#[test]
fn owned_config_migration_preserves_legacy_edits_and_does_not_reseed_after_save() {
    let db = Database::memory().unwrap();
    let module = LlmModule::default();
    db.migrate(module.name(), &module.migrations()[..10])
        .unwrap();
    db.with_connection(|c| {
        c.execute_batch("UPDATE llm_architects SET personality='Mi tono anterior',instructions='Mis instrucciones anteriores',model='kept-model',effort='medium',revision=8 WHERE id='gennie';")?;
        Ok(())
    }).unwrap();
    db.migrate(module.name(), module.migrations()).unwrap();
    let mut bot = load(&db, Role::Bot).unwrap();
    assert!(bot.personality.contains("Habla en español"));
    assert!(bot.personality.ends_with("Mi tono anterior"));
    assert!(bot.instructions.contains("Eres Gennie"));
    assert!(bot.instructions.contains("Mis instrucciones anteriores"));
    assert_eq!(bot.model, "kept-model");
    assert_eq!(bot.effort.as_deref(), Some("medium"));
    assert_eq!(bot.revision, 10); // Incluye el contrato de delegaciones en segundo plano.
    // Un texto mayor que el antiguo límite se guarda y se devuelve íntegro.
    bot.instructions = "Texto propio 🐧\n".repeat(700);
    let saved = save(&db, &bot).unwrap();
    db.migrate(module.name(), module.migrations()).unwrap();
    assert_eq!(load(&db, Role::Bot).unwrap(), saved);
    db.with_connection(|c| {
        c.execute_batch("CREATE TRIGGER fail_prompt BEFORE UPDATE ON employees BEGIN SELECT RAISE(ABORT,'fixture'); END;")?;
        Ok(())
    }).unwrap();
    let mut changed = saved.clone();
    changed.model = "must-rollback".into();
    assert!(save(&db, &changed).is_err());
    assert_eq!(load(&db, Role::Bot).unwrap(), saved);
}
#[test]
fn profiles_are_instances_and_helper_cannot_expand_bot_permissions() {
    let db = database();
    let profiles = list(&db).unwrap();
    assert_eq!(profiles.len(), 3);
    assert_eq!(profiles[0].id, "gennie");
    assert_eq!(profiles[1].id, "plugin_builder");
    assert!(!profiles[2].enabled);
    let mut bot = profiles[0].clone();
    bot.read_files = false;
    bot.write_files = false;
    bot.run_commands = false;
    bot.local_actions = false;
    save(&db, &bot).unwrap();
    let helper = runtime_settings(&db, Role::Helper).unwrap();
    assert!(
        !helper.read_files && !helper.write_files && !helper.run_commands && !helper.local_actions
    );
    assert!(load(&db, Role::Helper).unwrap().read_files);
    assert!(runtime_settings(&db, Role::Guide).is_err());
}
#[test]
fn conflicts_and_write_failure_preserve_preferences_and_revision() {
    let db = database();
    let mut bot = load(&db, Role::Bot).unwrap();
    bot.personality = "Habla con claridad 🐧".into();
    bot.instructions = "Explica tus resultados.".into();
    let saved = save(&db, &bot).unwrap();
    assert_eq!(saved.revision, bot.revision + 1);
    assert!(save(&db, &bot).is_err());
    db.with_connection(|c| {c.execute_batch("CREATE TRIGGER fail_employee_update BEFORE UPDATE ON employees BEGIN SELECT RAISE(ABORT, 'fixture'); END;")?;Ok(())}).unwrap();
    let mut next = saved.clone();
    next.model = "other-model".into();
    assert!(save(&db, &next).is_err());
    assert_eq!(load(&db, Role::Bot).unwrap(), saved);
}
#[test]
fn legacy_save_preserves_customization_and_role_boundaries_are_validated() {
    let db = database();
    let mut bot = load(&db, Role::Bot).unwrap();
    bot.personality = "Cálido".into();
    bot.instructions = "Usa ejemplos".into();
    save(&db, &bot).unwrap();
    let next = Settings {
        model: "another-model".into(),
        ..Default::default()
    };
    let actual = crate::settings::save(&db, &next).unwrap();
    assert_eq!(actual.personality, "Cálido");
    assert_eq!(actual.instructions, "Usa ejemplos");
    assert_eq!(actual.model, "another-model");
    let mut guide = load(&db, Role::Guide).unwrap();
    guide.read_files = true;
    assert!(save(&db, &guide).is_err());
    guide.read_files = false;
    guide.provider = "codex_chatgpt".into();
    assert!(save(&db, &guide).is_err());
    bot.id = "different-bot".into();
    assert!(save(&db, &bot).is_err());
}
#[test]
fn migration_preserves_existing_thread_and_settings_and_reopens() {
    let path = std::env::temp_dir().join(format!(
        "gennie-architects-{}-{}.sqlite3",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let module = LlmModule::default();
    let db = Database::open(&path, 500).unwrap();
    db.migrate(module.name(), &module.migrations()[..4])
        .unwrap();
    db.with_connection(|c| {
        c.execute_batch("INSERT INTO codex_conversation (id,thread_id) VALUES (1,'old-thread') ON CONFLICT(id) DO UPDATE SET thread_id='old-thread'; UPDATE llm_preferences SET model='saved-model',effort='high',write_files=0,local_actions=0;")?;
        Ok(())
    }).unwrap();
    db.migrate(module.name(), module.migrations()).unwrap();
    let bot = load(&db, Role::Bot).unwrap();
    let helper = load(&db, Role::Helper).unwrap();
    assert_eq!(bot.model, "saved-model");
    assert_eq!(helper.effort.as_deref(), Some("high"));
    assert!(!helper.write_files && !helper.local_actions);
    assert_eq!(
        crate::codex::load_thread(&db).unwrap().as_deref(),
        Some("old-thread")
    );
    db.close().unwrap();
    let db = Database::open(&path, 500).unwrap();
    db.migrate(module.name(), module.migrations()).unwrap();
    assert_eq!(load(&db, Role::Bot).unwrap(), bot);
    db.close().unwrap();
    std::fs::remove_file(path).unwrap();
}
#[test]
fn configuration_is_bounded_and_operation_contract_is_kept() {
    let settings = Settings {
        personality: "Amable".into(),
        instructions: "Usa español".into(),
        ..Default::default()
    };
    let instructions = settings.role_instructions("Rol fijo: constructor, no hables al usuario");
    assert!(instructions.starts_with(&settings.agent_instructions()));
    assert!(instructions.contains("Rol fijo: constructor"));
    assert!(!instructions.contains("Personalización de esta instancia"));
    assert!(instructions.contains("Usa español"));
    let db = database();
    let mut helper = load(&db, Role::Helper).unwrap();
    helper.personality = "x".repeat(4001);
    assert!(save(&db, &helper).is_err());
    helper.personality = "x\0".into();
    assert!(save(&db, &helper).is_err());
    helper.personality = String::new();
    helper.enabled = false;
    save(&db, &helper).unwrap();
    assert!(runtime_settings(&db, Role::Helper).is_err());
}
#[test]
fn worker_saves_profile_before_reply_and_preserves_settings_on_conflict() {
    use gennie_core::{AppState, Shutdown};
    let db = database();
    let module = LlmModule::default();
    let state = AppState {
        config: std::sync::Arc::new(gennie_config::Config {
            database_path: "unused.sqlite3".into(),
            db_busy_timeout_ms: 500,
        }),
        db,
        shutdown: Shutdown::default(),
    };
    module.start(&state).unwrap();
    let controller = module.controller().unwrap();
    let mut bot = load(&state.db, Role::Bot).unwrap();
    bot.personality = "Concreto".into();
    bot.model = "configured-bot".into();
    let saved = controller.save_employee(bot.clone(), None).unwrap();
    assert_eq!(load(&state.db, Role::Bot).unwrap(), saved);
    assert_eq!(controller.settings().personality, "Concreto");
    assert_eq!(controller.settings().model, "configured-bot");
    assert!(!controller.is_pending());
    assert!(controller.save_employee(bot, None).is_err());
    assert_eq!(controller.settings().personality, "Concreto");
    assert_eq!(crate::codex::load_thread(&state.db).unwrap(), None);
    module.stop(&state).unwrap();
}

#[test]
fn expandable_catalog_keeps_bases_and_reuses_independent_instances_by_id() {
    let db = database();
    let bases = list(&db).unwrap();
    let mut draft = bases[1].clone();
    draft.name = "Investigador de fuentes".into();
    let first = create(&db, &draft).unwrap();
    let second = create(&db, &draft).unwrap();
    assert_ne!(first.id, second.id);
    assert_eq!(first.role, "helper");
    assert_eq!(second.role, "helper");
    draft.role = "Investigación especializada".into();
    draft.name = "Analista".into();
    draft.model = "custom-model".into();
    let mut custom = create(&db, &draft).unwrap();
    let before = custom.clone();
    custom.instructions = "Comprueba fuentes".into();
    let saved = save(&db, &custom).unwrap();
    assert_eq!(saved.revision, custom.revision + 1);
    assert!(save(&db, &before).is_err());
    assert_eq!(load_by_id(&db, &saved.id).unwrap(), saved);
    assert_eq!(
        runtime_settings_by_id(&db, &saved.id).unwrap().model,
        "custom-model"
    );
    assert_eq!(&list(&db).unwrap()[..3], bases);
    // Otro bot no cambia el espejo de Gennie ni se conecta como conversación.
    draft.role = "bot".into();
    let mut other_bot = create(&db, &draft).unwrap();
    other_bot.model = "another-bot".into();
    save(&db, &other_bot).unwrap();
    assert_eq!(crate::settings::load(&db).unwrap().model, bases[0].model);
    let mut main_bot = bases[0].clone();
    main_bot.read_files = false;
    main_bot.write_files = false;
    main_bot.run_commands = false;
    main_bot.local_actions = false;
    save(&db, &main_bot).unwrap();
    let effective = runtime_settings_by_id(&db, &saved.id).unwrap();
    assert!(
        !effective.read_files
            && !effective.write_files
            && !effective.run_commands
            && !effective.local_actions
    );
    assert!(remove(&db, &saved.id, 1).is_err());
    remove(&db, &saved.id, 2).unwrap();
    assert!(load_by_id(&db, &saved.id).is_err());
    db.with_connection(|c| {
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM employees WHERE id=?1",
                [&saved.id],
                |r| r.get::<_, i64>(0)
            )?,
            0
        );
        Ok(())
    })
    .unwrap();
    assert!(remove(&db, Role::Bot.id(), 2).is_err());
    assert!(remove(&db, Role::Helper.id(), 1).is_err());
    assert!(remove(&db, Role::Guide.id(), 1).is_err());
}

#[test]
fn new_types_preserve_provider_validation_and_disabled_instances_cannot_run() {
    let db = database();
    let mut draft = load(&db, Role::Guide).unwrap();
    draft.name = "Guía secundaria".into();
    let guide = create(&db, &draft).unwrap();
    assert_eq!(guide.role, "guide");
    assert!(runtime_settings_by_id(&db, &guide.id).is_err());
    draft.role = "Evaluador".into();
    let evaluator = create(&db, &draft).unwrap();
    assert_eq!(evaluator.provider, "openrouter_decisions");
    draft.read_files = true;
    assert!(create(&db, &draft).is_err());
    draft.read_files = false;
    draft.role = "bot".into();
    assert!(create(&db, &draft).is_err());
    let mut helper = load(&db, Role::Helper).unwrap();
    helper.enabled = false;
    let disabled = create(&db, &helper).unwrap();
    assert!(runtime_settings_by_id(&db, &disabled.id).is_err());
    helper.name = "   ".into();
    assert!(create(&db, &helper).is_err());
    helper.name = "Nuevo".into();
    helper.role = "tipo\nnuevo".into();
    assert!(create(&db, &helper).is_err());
}

#[test]
fn expansion_migration_preserves_referenced_bases_and_all_their_settings() {
    let db = Database::memory().unwrap();
    let module = LlmModule::default();
    db.migrate(module.name(), &module.migrations()[..9])
        .unwrap();
    db.with_connection(|c| {
        c.execute_batch("UPDATE llm_architects SET revision=7,personality='Configurado',instructions='Conservar',model='saved-model' WHERE id='gennie';
            INSERT INTO llm_delegations(id,request_id,bot_id,source_id,origin,job_id,plugin_id,objective) VALUES('d','r','gennie','plugin_builder','{}',1,'p','o');
            INSERT INTO llm_execution_notices(event_key,bot_id,document) VALUES('n','gennie','{}');")?;
        Ok(())
    }).unwrap();
    db.migrate(module.name(), module.migrations()).unwrap();
    let bot = load(&db, Role::Bot).unwrap();
    assert_eq!(bot.revision, 9); // Activación y delegación cambian el contrato, no las preferencias.
    assert!(bot.personality.ends_with("Configurado"));
    assert!(bot.instructions.contains("Conservar"));
    assert_eq!(bot.model, "saved-model");
    assert_eq!(bot.name, "Gennie");
    db.with_connection(|c| {
        assert_eq!(
            c.query_row("SELECT count(*) FROM llm_delegations", [], |r| r
                .get::<_, i64>(0))?,
            1
        );
        assert_eq!(
            c.query_row("SELECT count(*) FROM llm_execution_notices", [], |r| r
                .get::<_, i64>(0))?,
            1
        );
        assert!(!c.prepare("PRAGMA foreign_key_check")?.exists([])?);
        Ok(())
    })
    .unwrap();
    // Segunda migración idempotente: no recrea ni restablece perfiles.
    db.migrate(module.name(), module.migrations()).unwrap();
    assert_eq!(load(&db, Role::Bot).unwrap(), bot);
}

#[test]
fn chat_execution_migration_preserves_customizations_and_technical_preferences() {
    let module = LlmModule::default();
    let db = Database::memory().unwrap();
    db.migrate(module.name(), &module.migrations()[..14])
        .unwrap();
    let mut bot = load(&db, Role::Bot).unwrap();
    bot.model = "gpt-6.2-sol".into();
    bot.effort = Some("medium".into());
    bot.instructions
        .push_str("\nPreferencia propia conservada.");
    let saved = save(&db, &bot).unwrap();
    let helper = load(&db, Role::Helper).unwrap();
    db.migrate(module.name(), &module.migrations()[..15])
        .unwrap();
    let migrated = load(&db, Role::Bot).unwrap();
    assert!(
        migrated
            .instructions
            .contains("assignments_execution_activate")
    );
    assert!(
        !migrated
            .instructions
            .contains("No puedes activarla mediante estas herramientas.")
    );
    assert!(
        !migrated
            .instructions
            .contains("ni actives políticas desde el modelo")
    );
    assert!(
        migrated
            .instructions
            .ends_with("Preferencia propia conservada.")
    );
    assert_eq!(migrated.model, saved.model);
    assert_eq!(migrated.effort, saved.effort);
    assert_eq!(migrated.personality, saved.personality);
    assert_eq!(migrated.read_files, saved.read_files);
    assert_eq!(migrated.write_files, saved.write_files);
    assert_eq!(migrated.run_commands, saved.run_commands);
    assert_eq!(migrated.local_actions, saved.local_actions);
    assert_eq!(migrated.revision, saved.revision + 1);
    assert_eq!(load(&db, Role::Helper).unwrap(), helper);
    db.migrate(module.name(), &module.migrations()[..15])
        .unwrap();
    assert_eq!(load(&db, Role::Bot).unwrap(), migrated);
}
#[test]
fn chat_execution_migration_does_not_truncate_full_custom_prompts() {
    let module = LlmModule::default();
    let db = Database::memory().unwrap();
    db.migrate(module.name(), &module.migrations()[..14])
        .unwrap();
    let mut bot = load(&db, Role::Bot).unwrap();
    bot.instructions = "No puedes activarla mediante estas herramientas.".into();
    bot.instructions
        .push_str(&"x".repeat(64000 - bot.instructions.len()));
    let saved = save(&db, &bot).unwrap();
    db.migrate(module.name(), module.migrations()).unwrap();
    assert_eq!(load(&db, Role::Bot).unwrap(), saved);
}
