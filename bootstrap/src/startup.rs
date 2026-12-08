use gennie_core::{AppModule, AppState, Result};
use std::{collections::BTreeSet, sync::Arc};

pub use gennie_configs::register;

pub fn stop_all(modules: &[Arc<dyn AppModule>], started: &[usize], state: &AppState) -> Result<()> {
    state.shutdown.request();
    let mut errors = Vec::new();
    for i in started.iter().rev() {
        if let Err(error) = modules[*i].stop(state) {
            eprintln!(
                "event=module_stop_failed module={} error={error}",
                modules[*i].name()
            );
            errors.push(error.to_string());
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; ").into())
    }
}
pub fn start_all(
    modules: &[Arc<dyn AppModule>],
    order: &[usize],
    active: &BTreeSet<String>,
    state: &AppState,
) -> Result<Vec<usize>> {
    let mut started = Vec::new();
    for i in order
        .iter()
        .filter(|i| active.contains(modules[**i].name()))
    {
        if let Err(error) = modules[*i].start(state) {
            // La app que falla también debe limpiar inicialización parcial.
            if let Err(cleanup_error) = modules[*i].stop(state) {
                eprintln!(
                    "event=partial_start_cleanup_failed module={} error={cleanup_error}",
                    modules[*i].name()
                );
            }
            let _ = stop_all(modules, &started, state);
            return Err(error);
        }
        started.push(*i);
    }
    Ok(started)
}
#[cfg(test)]
mod tests {
    use super::*;
    use gennie_config::Config;
    use gennie_core::{Migration, Shutdown};
    use gennie_db::Database;
    use gennie_presence::PresenceModule;
    use std::sync::Mutex;
    struct Fake {
        name: &'static str,
        fail_start: bool,
        fail_stop: bool,
        events: Arc<Mutex<Vec<String>>>,
    }
    impl AppModule for Fake {
        fn name(&self) -> &'static str {
            self.name
        }
        fn start(&self, _: &AppState) -> Result<()> {
            self.events
                .lock()
                .unwrap()
                .push(format!("start:{}", self.name));
            if self.fail_start {
                Err("original start error".into())
            } else {
                Ok(())
            }
        }
        fn stop(&self, _: &AppState) -> Result<()> {
            self.events
                .lock()
                .unwrap()
                .push(format!("stop:{}", self.name));
            if self.fail_stop {
                Err("secondary stop error".into())
            } else {
                Ok(())
            }
        }
    }
    fn state() -> AppState {
        AppState {
            config: Arc::new(Config {
                database_path: "unused".into(),
                db_busy_timeout_ms: 50,
            }),
            db: Database::memory().unwrap(),
            shutdown: Shutdown::default(),
        }
    }
    #[test]
    fn renamed_assignments_preserve_selection_and_retire_legacy_module() {
        for was_active in [false, true] {
            let db = Database::memory().unwrap();
            let old = Arc::new(Fake {
                name: "events",
                fail_start: false,
                fail_stop: false,
                events: Arc::new(Mutex::new(Vec::new())),
            });
            register(&db, &[old]).unwrap();
            db.with_connection(|c| {
                c.execute(
                    "UPDATE modules SET active=?1 WHERE name='events'",
                    [was_active],
                )?;
                Ok(())
            })
            .unwrap();
            let module = Arc::new(gennie_assignments::AssignmentsModule) as Arc<dyn AppModule>;
            let active = register(&db, std::slice::from_ref(&module)).unwrap();
            assert_eq!(active.contains("assignments"), was_active);
            db.with_connection(|c| {
                assert_eq!(
                    c.query_row(
                        "SELECT count(*) FROM modules WHERE name='events'",
                        [],
                        |r| r.get::<_, i64>(0)
                    )?,
                    0
                );
                c.execute(
                    "UPDATE modules SET active=?1 WHERE name='assignments'",
                    [!was_active],
                )?;
                Ok(())
            })
            .unwrap();
            assert_eq!(
                register(&db, &[module]).unwrap().contains("assignments"),
                !was_active
            );
        }
    }

    #[test]
    fn registration_preserves_selection_and_excludes_orphans() {
        let state = state();
        let modules = crate::registry::build(
            Arc::new(PresenceModule::default()),
            Arc::new(gennie_transcription::TranscriptionModule::default()),
            Arc::new(gennie_llm::LlmModule::default()),
            Arc::new(gennie_tts::TtsModule::default()),
            Arc::new(gennie_browser::BrowserModule::default()),
            Arc::new(gennie_tools::ToolsModule::default()),
        );
        assert!(register(&state.db, &modules).unwrap().contains("presence"));
        state
            .db
            .with_connection(|c| {
                c.execute_batch(
                    "UPDATE modules SET active=0; INSERT INTO modules VALUES('orphan',1);",
                )?;
                Ok(())
            })
            .unwrap();
        assert!(register(&state.db, &modules).unwrap().is_empty());
    }
    #[test]
    fn registration_preserves_legacy_codex_selection() {
        let state = state();
        state
            .db
            .migrate(
                "bootstrap",
                &[Migration {
                    version: 1,
                    sql: gennie_configs::MIGRATIONS[0].sql,
                }],
            )
            .unwrap();
        state
            .db
            .with_connection(|connection| {
                connection.execute("INSERT INTO modules(name,active) VALUES('codex',0)", [])?;
                Ok(())
            })
            .unwrap();
        let modules = crate::registry::build(
            Arc::new(PresenceModule::default()),
            Arc::new(gennie_transcription::TranscriptionModule::default()),
            Arc::new(gennie_llm::LlmModule::default()),
            Arc::new(gennie_tts::TtsModule::default()),
            Arc::new(gennie_browser::BrowserModule::default()),
            Arc::new(gennie_tools::ToolsModule::default()),
        );
        assert!(!register(&state.db, &modules).unwrap().contains("llm"));
    }
    #[test]
    fn startup_failure_cleans_in_reverse_and_keeps_original_error() {
        let state = state();
        let events = Arc::new(Mutex::new(Vec::new()));
        let modules: Vec<Arc<dyn AppModule>> = vec![
            Arc::new(Fake {
                name: "a",
                fail_start: false,
                fail_stop: true,
                events: events.clone(),
            }),
            Arc::new(Fake {
                name: "b",
                fail_start: false,
                fail_stop: false,
                events: events.clone(),
            }),
            Arc::new(Fake {
                name: "c",
                fail_start: true,
                fail_stop: false,
                events: events.clone(),
            }),
        ];
        let active = BTreeSet::from(["a".into(), "b".into(), "c".into()]);
        assert_eq!(
            start_all(&modules, &[0, 1, 2], &active, &state)
                .unwrap_err()
                .to_string(),
            "original start error"
        );
        assert_eq!(
            *events.lock().unwrap(),
            [
                "start:a", "start:b", "start:c", "stop:c", "stop:b", "stop:a"
            ]
        );
        assert!(state.shutdown.requested());
    }
    #[test]
    fn presence_lifecycle_is_idempotent() {
        let state = state();
        let presence = PresenceModule::default();
        state
            .db
            .migrate(presence.name(), presence.migrations())
            .unwrap();
        presence.start(&state).unwrap();
        presence.start(&state).unwrap();
        presence.stop(&state).unwrap();
        presence.stop(&state).unwrap();
    }
}
