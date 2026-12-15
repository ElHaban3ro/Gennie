use super::*;
use gennie_config::Config;
use std::path::PathBuf;
#[path = "runtime_tests/assignment_evaluation/mod.rs"]
mod assignment_evaluation;
#[path = "runtime_tests/assignment_overview.rs"]
mod assignment_overview;
#[path = "runtime_tests/builder_chat_probe.rs"]
mod builder_chat_probe;
#[path = "runtime_tests/chat_cancellation.rs"]
mod chat_cancellation;
#[path = "runtime_tests/chat_review_probe.rs"]
mod chat_review_probe;
#[path = "runtime_tests/contextual_notice_probe.rs"]
mod contextual_notice_probe;
#[path = "runtime_tests/historical_copy.rs"]
mod historical_copy;
#[path = "runtime_tests/plugin_inventory.rs"]
mod plugin_inventory;
#[path = "runtime_tests/reminders_probe.rs"]
mod reminders_probe;
#[path = "runtime_tests/web_attempts.rs"]
mod web_attempts;

#[test]
fn proposal_tools_bind_real_user_rows_refine_and_require_human_application() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute("UPDATE modules SET active=1 WHERE name='assignments'", [])?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    let mut backend = fixture.open();
    let thread = "refinement-origin";
    let id = append_conversation(&backend, thread, "Genera propuestas para este encargo")
        .parse::<i64>()
        .unwrap();
    let document:gennie_assignments::Document=serde_json::from_value(serde_json::json!({"title":"Resumen","description":"Revisar novedades","kind":"recurring","priority":"normal","status":"active","timezone":"America/Bogota","recurrence":{"frequency":"daily","local_time":"08:00"}})).unwrap();
    let record = backend
        .assignments
        .create("refinement-fixture", document.clone())
        .unwrap();
    let context = Arc::new(std::sync::Mutex::new(Some(thread.to_owned())));
    let mut registry = gennie_mcp::Registry::default();
    registry
        .register(gennie_assignments::tools(backend.assignments.clone()))
        .unwrap();
    registry
        .register(proposal_tools(
            backend.assignments.clone(),
            backend.state.db.clone(),
            context.clone(),
            Arc::new(|_, _| panic!("No guía remota")),
        ))
        .unwrap();
    let call = |registry: &gennie_mcp::Registry, name: &str, arguments: serde_json::Value| {
        registry.respond(serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}})).unwrap()
    };
    let catalog = call(&registry, "assignments_list", serde_json::json!({}));
    let catalog: serde_json::Value =
        serde_json::from_str(catalog["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let entry = &catalog["assignments"][0];
    assert_eq!(entry["instance_id"], record.instance_id);
    let reference = serde_json::json!({"id":entry["id"],"instance_id":entry["instance_id"],"revision":entry["revision"]});
    assert_eq!(
        call(
            &registry,
            "assignments_review_start",
            serde_json::json!({"assignments":[reference],"use_guide":true,"message_id":999})
        )["result"]["isError"],
        true
    );
    let started = call(
        &registry,
        "assignments_review_start",
        serde_json::json!({"assignments":[reference]}),
    );
    assert_eq!(started["result"]["isError"], false);
    let review: serde_json::Value =
        serde_json::from_str(started["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        review["chat_request"]["text"],
        "Genera propuestas para este encargo"
    );
    assert_eq!(review["chat_request"]["conversation_id"], id);
    assert_eq!(review["scope"]["use_guide"], false);
    let before_history = backend.snapshot.history_revision.clone();
    backend.tick();
    assert_eq!(backend.snapshot.history_revision, before_history);
    assert_eq!(
        backend.snapshot.execution_revision,
        Some(backend.assignments.revision().to_string())
    );
    assert!(backend.assignments.get(record.id).unwrap().document == document);
    let proposal = serde_json::json!({"assignment_id":record.id,"title":"Aclarar el horario","rationale":"Concentrar el resumen","expected_benefit":"Menos interrupciones","related_ids":[],"questions":["¿A qué hora prefieres recibirlo?"],"document":null});
    let initial = call(
        &registry,
        "assignments_propose",
        serde_json::json!({"review_id":review["id"],"proposals":[proposal]}),
    );
    assert_eq!(initial["result"]["isError"], false);
    assert_eq!(
        call(
            &registry,
            "assignments_review_refine",
            serde_json::json!({"review_id":review["id"]})
        )["result"]["isError"],
        true
    );
    let journal =
        gennie_presence::PresenceModule::default().conversation_journal(backend.state.db.clone());
    journal
        .append("codex", thread, "user", "A las nueve, por favor")
        .unwrap();
    let forged = call(
        &registry,
        "assignments_review_refine",
        serde_json::json!({"review_id":review["id"],"message_id":999,"use_guide":true}),
    );
    assert_eq!(forged["result"]["isError"], true);
    let next = call(
        &registry,
        "assignments_review_refine",
        serde_json::json!({"review_id":review["id"]}),
    );
    assert_eq!(next["result"]["isError"], false);
    let next: serde_json::Value =
        serde_json::from_str(next["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        next["version"]["response"]["text"],
        "A las nueve, por favor"
    );
    assert_eq!(next["scope"]["use_guide"], false);
    let mut changed = serde_json::to_value(document).unwrap();
    changed["recurrence"]["local_time"] = serde_json::json!("09:00");
    let proposal = serde_json::json!({"assignment_id":record.id,"title":"Resumen a las nueve","rationale":"Horario elegido por el usuario","expected_benefit":"Una entrega acordada","related_ids":[],"questions":[],"document":changed});
    assert_eq!(
        call(
            &registry,
            "assignments_propose",
            serde_json::json!({"review_id":next["id"],"proposals":[proposal]})
        )["result"]["isError"],
        false
    );
    assert_eq!(backend.assignments.get(record.id).unwrap().revision, 1);
    let current: serde_json::Value = serde_json::from_str(
        &backend
            .proposal_request(
                &serde_json::json!({"action":"get","review_id":next["id"]}).to_string(),
            )
            .unwrap(),
    )
    .unwrap();
    let pid = current["proposals"][0]["id"].clone();
    let request = serde_json::json!({"action":"resolve","proposal_id":pid,"apply":true});
    backend.proposal_request(&request.to_string()).unwrap();
    backend.proposal_request(&request.to_string()).unwrap();
    assert_eq!(backend.assignments.get(record.id).unwrap().revision, 2);
    let archive = serde_json::json!({"action":"archive","review_id":review["id"]}).to_string();
    backend.proposal_request(&archive).unwrap();
    backend.proposal_request(&archive).unwrap();
    let current: serde_json::Value = serde_json::from_str(
        &backend
            .proposal_request(
                &serde_json::json!({"action":"get","review_id":next["id"]}).to_string(),
            )
            .unwrap(),
    )
    .unwrap();
    assert_eq!(current["archived"], true);
    assert_eq!(current["proposals"][0]["applied_revision"], 2);
    let active: serde_json::Value = serde_json::from_str(
        &backend
            .proposal_request(
                &serde_json::json!({"action":"list","assignment_id":record.id}).to_string(),
            )
            .unwrap(),
    )
    .unwrap();
    assert_eq!(active["total"], 0);
    let archived: serde_json::Value = serde_json::from_str(
        &backend
            .proposal_request(
                &serde_json::json!({"action":"list","assignment_id":record.id,"archived":true})
                    .to_string(),
            )
            .unwrap(),
    )
    .unwrap();
    assert_eq!(archived["total"], 2);
    assert_eq!(
        call(
            &registry,
            "assignments_review_refine",
            serde_json::json!({"review_id":next["id"]})
        )["result"]["isError"],
        true
    );
    *context.lock().unwrap() = None;
    assert_eq!(
        call(
            &registry,
            "assignments_review_get",
            serde_json::json!({"review_id":next["id"]})
        )["result"]["isError"],
        true
    );
    backend
        .state
        .db
        .with_connection(|c| {
            for table in [
                "codex_conversation",
                "plugin_build_jobs",
                "plugin_mcp_attempts",
                "assignment_execution_runs",
            ] {
                assert_eq!(
                    c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                        .get::<_, i64>(0))?,
                    0
                );
            }
            Ok(())
        })
        .unwrap();
    drop(registry);
    backend.close().unwrap();
    let mut reopened = fixture.open();
    assert_eq!(reopened.assignments.get(record.id).unwrap().revision, 2);
    assert_eq!(
        reopened
            .assignments
            .review(next["id"].as_str().unwrap())
            .unwrap()["chat_request"]["text"],
        "Genera propuestas para este encargo"
    );
    assert_eq!(
        reopened
            .assignments
            .review(next["id"].as_str().unwrap())
            .unwrap()["version"]["round"],
        2
    );
    reopened.close().unwrap();
}

#[test]
fn proposals_use_human_scope_and_atomic_review_without_starting_models_or_jobs() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute(
            "UPDATE modules SET active=1 WHERE name IN ('llm','assignments')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    let mut backend = fixture.open();
    let chat = append_conversation(&backend, "proposal-origin", "Solicitud inicial");
    let document: gennie_assignments::Document=serde_json::from_value(serde_json::json!({"title":"Resumen","description":"Agrupar novedades","kind":"recurring","priority":"normal","status":"active","timezone":"America/Bogota","recurrence":{"frequency":"daily","local_time":"08:00"}})).unwrap();
    let row = backend
        .assignments
        .create("proposal-task", document.clone())
        .unwrap();
    let request = serde_json::json!({"action":"begin","request_key":"human-review","assignments":[{"id":row.id,"instance_id":row.instance_id,"revision":row.revision}],"instructions":"Agrupar sin avisos repetidos","use_guide":false});
    let review: serde_json::Value =
        serde_json::from_str(&backend.proposal_request(&request.to_string()).unwrap()).unwrap();
    let mut remote = request.clone();
    remote["use_guide"] = serde_json::json!(true);
    assert!(backend.proposal_request(&remote.to_string()).is_err());
    let origin = gennie_presence::delegation::origin(&backend.state.db, chat.parse().unwrap())
        .unwrap()
        .unwrap();
    let mut proposed = document;
    proposed.description = "Un resumen con los cambios nuevos".into();
    let no_guide: gennie_assignments::proposals::GuideEvaluator =
        Arc::new(|_, _| panic!("No debe llamar la guía"));
    let saved = backend
        .assignments
        .submit_proposals(
            None,
            review["id"].as_str().unwrap(),
            &gennie_assignments::proposals::Origin {
                conversation_id: origin.conversation_id,
                epoch: origin.epoch,
            },
            vec![gennie_assignments::proposals::Candidate {
                assignment_id: row.id,
                title: "Agrupar novedades".into(),
                rationale: "Evitar duplicados".into(),
                expected_benefit: "Menos interrupciones".into(),
                related_ids: vec![],
                questions: vec![],
                document: Some(proposed),
            }],
            &no_guide,
        )
        .unwrap();
    assert_eq!(backend.assignments.get(row.id).unwrap().revision, 1);
    let apply=serde_json::json!({"action":"resolve","proposal_id":saved["proposals"][0]["id"],"apply":true}).to_string();
    backend.proposal_request(&apply).unwrap();
    backend.proposal_request(&apply).unwrap();
    assert_eq!(backend.assignments.get(row.id).unwrap().revision, 2);
    backend
        .state
        .db
        .with_connection(|c| {
            assert_eq!(
                c.query_row("SELECT count(*) FROM plugin_build_jobs", [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
            assert_eq!(
                c.query_row("SELECT count(*) FROM codex_conversation", [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
            Ok(())
        })
        .unwrap();
    backend.close().unwrap();
    let mut reopened = fixture.open();
    assert_eq!(reopened.assignments.get(row.id).unwrap().revision, 2);
    reopened.close().unwrap();
}

// Sin audio, red, modelos ni servicios OS; LLM solo se activa para reutilizar un chat local.
struct Fixture {
    directory: PathBuf,
    config: Config,
}
impl Fixture {
    fn new() -> Self {
        static NEXT_FIXTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let directory = std::env::temp_dir().join(format!(
            "gennie-runtime-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir(&directory).unwrap();
        Self {
            config: Config {
                database_path: directory.join("test.sqlite3"),
                db_busy_timeout_ms: 500,
            },
            directory,
        }
    }
    fn seed_selection(&self) {
        let db = Database::open(&self.config.database_path, 500).unwrap();
        db.migrate(
            "bootstrap",
            &[gennie_core::Migration {
                version: 1,
                sql: gennie_configs::MIGRATIONS[0].sql,
            }],
        )
        .unwrap();
        db.with_connection(|connection| {
            let tx = connection.transaction()?;
            for name in [
                "presence",
                "configs",
                "employees",
                "live",
                "assignments",
                "llm",
                "transcription",
                "tts",
                "browser",
                "plugins",
                "proactivity",
                "telegram",
                "tools",
            ] {
                tx.execute(
                    "INSERT INTO modules(name,active) VALUES(?1,?2)",
                    gennie_db::params![name, name == "presence"],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
        .unwrap();
        db.close().unwrap();
    }
    fn open(&self) -> Backend {
        let helper = std::env::current_exe().unwrap();
        // El helper usa OnceLock global; prepara una vez antes de abrir fixtures paralelas.
        static HELPER_READY: std::sync::Once = std::sync::Once::new();
        HELPER_READY.call_once(|| gennie_transcription::configure_helper(helper.clone()).unwrap());
        Backend::open_config(self.config.clone(), helper.to_str().unwrap()).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn append_conversation(backend: &Backend, thread: &str, text: &str) -> String {
    let journal = PresenceModule::default().conversation_journal(backend.state.db.clone());
    backend
        .state
        .db
        .with_connection(|connection| {
            let tx = connection.transaction()?;
            journal.activate(&tx, "codex", thread, None)?;
            tx.commit()?;
            Ok(())
        })
        .unwrap();
    journal.committed();
    journal.append("codex", thread, "user", text).unwrap();
    journal
        .append("codex", thread, "assistant", "Respuesta conservada")
        .unwrap();
    history::load(&backend.state.db, None)
        .unwrap()
        .active_id
        .unwrap()
        .to_string()
}

#[test]
fn choice_decisions_prepare_with_the_matching_secret_in_bootstrap() {
    use gennie_proactivity::DecisionProvider::{OpenAi, OpenRouter};
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut initial = fixture.open();
    let profile = gennie_employees::load(&initial.state.db, gennie_employees::Role::Guide).unwrap();
    assert!(profile.enabled);
    initial
        .state
        .db
        .with_connection(|db| {
            db.execute("UPDATE modules SET active=1 WHERE name='proactivity'", [])?;
            Ok(())
        })
        .unwrap();
    initial.close().unwrap();

    let helper = std::env::current_exe().unwrap();
    for (secrets, available, unavailable, missing) in [
        (
            gennie_config::Secrets {
                openai_api_key: Some("openai-fixture".into()),
                ..Default::default()
            },
            OpenAi,
            OpenRouter,
            "GENNIE_OPENROUTER_API_KEY",
        ),
        (
            gennie_config::Secrets {
                openrouter_api_key: Some("router-fixture".into()),
                ..Default::default()
            },
            OpenRouter,
            OpenAi,
            "OPENAI_API_KEY",
        ),
    ] {
        let mut backend = Backend::open_config_with_secrets(
            fixture.config.clone(),
            helper.to_str().unwrap(),
            secrets,
            false,
        )
        .unwrap();
        fn select(backend: &mut Backend, provider: gennie_proactivity::DecisionProvider) -> i64 {
            let mut profile =
                gennie_employees::load(&backend.state.db, gennie_employees::Role::Guide).unwrap();
            let (provider, model) = match provider {
                OpenAi => ("openai_decisions", "gpt-6-luna"),
                OpenRouter => ("openrouter_decisions", "typesafe/jev-1.14"),
            };
            profile.provider = provider.into();
            profile.model = model.into();
            let request = serde_json::json!({"action":"save","profile":profile,"avatar":null});
            let saved: serde_json::Value =
                serde_json::from_str(&backend.employee_request(&request.to_string()).unwrap())
                    .unwrap();
            saved["profile"]["revision"].as_i64().unwrap()
        }
        let revision = select(&mut backend, available);
        let prepared = backend.guide.prepare_monitoring_decision().unwrap();
        assert_eq!(prepared.provider(), available);
        assert_eq!(prepared.revision(), revision);
        select(&mut backend, unavailable);
        assert!(
            backend
                .guide
                .prepare_monitoring_decision()
                .err()
                .unwrap()
                .to_string()
                .contains(missing)
        );
        backend.close().unwrap();
    }
}

#[test]
fn deletes_every_visible_chat_and_blocks_late_responses_after_reopen() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    append_conversation(&backend, "bulk-first", "Primera conversación");
    append_conversation(&backend, "bulk-last", "Última conversación");
    backend.refresh().unwrap();
    assert_eq!(backend.snapshot.conversations.len(), 2);

    backend.apply(Operation::DeleteAll).unwrap();
    backend.refresh().unwrap();
    assert!(backend.snapshot.conversations.is_empty());
    assert!(backend.snapshot.active_chat_deleted);
    assert!(backend.snapshot.selected_id.is_none());
    let journal = PresenceModule::default().conversation_journal(backend.state.db.clone());
    journal
        .append("codex", "bulk-last", "assistant", "Respuesta tardía")
        .unwrap();
    backend.apply(Operation::DeleteAll).unwrap();
    drop(backend);

    let reopened = fixture.open();
    let history = history::load(&reopened.state.db, None).unwrap();
    assert!(history.conversations.is_empty());
    assert!(history.active_id.is_none());
    let count = reopened
        .state
        .db
        .with_connection(|c| {
            Ok(
                c.query_row("SELECT count(*) FROM presence_history", [], |row| {
                    row.get::<_, i64>(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn new_chat_reuses_empty_active_chat_and_returns_from_reading_after_reopen() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    let older = append_conversation(&backend, "older", "Mensaje anterior");
    let journal = PresenceModule::default().conversation_journal(backend.state.db.clone());
    backend
        .state
        .db
        .with_connection(|connection| {
            let tx = connection.transaction()?;
            journal.activate(&tx, "codex", "empty", None)?;
            tx.execute(
                "INSERT INTO codex_conversation(id,thread_id) VALUES(1,'empty')",
                [],
            )?;
            tx.execute("UPDATE modules SET active=1 WHERE name='llm'", [])?;
            tx.commit()?;
            Ok(())
        })
        .unwrap();
    backend.close().unwrap();
    drop(backend);

    let mut backend = fixture.open();
    let empty = backend.snapshot.active_id.clone().unwrap();
    for _ in 0..10 {
        backend
            .apply(Operation::Select(Some(older.clone())))
            .unwrap();
        backend.refresh().unwrap();
        assert!(!backend.snapshot.messages.is_empty());
        let revision = backend.revision.load(std::sync::atomic::Ordering::Acquire);
        backend.snapshot.confirmation = None;
        backend.apply(Operation::NewChat).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while (backend.snapshot.confirmation.is_none() || backend.snapshot.busy)
            && std::time::Instant::now() < deadline
        {
            backend.tick();
            std::thread::yield_now();
        }
        assert_eq!(
            backend.snapshot.confirmation.as_deref(),
            Some("Nuevo chat preparado")
        );
        assert_eq!(
            backend.snapshot.selected_id.as_deref(),
            Some(empty.as_str())
        );
        assert_eq!(backend.snapshot.active_id.as_deref(), Some(empty.as_str()));
        assert!(backend.snapshot.messages.is_empty());
        assert_eq!(backend.snapshot.conversations.len(), 2);
        assert_eq!(
            backend.revision.load(std::sync::atomic::Ordering::Acquire),
            revision
        );
        assert!(!backend.snapshot.busy);
        assert!(backend.snapshot.error.is_none());
    }
    backend.close().unwrap();
}

#[test]
fn assistant_history_combines_channels_without_sharing_context_between_employees() {
    use gennie_employees as employees;
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    let db = &backend.state.db;
    let mut profile = employees::load(db, employees::Role::Bot).unwrap();
    profile.name = "Asistente alterno".into();
    let alternate = employees::create(db, &profile).unwrap();
    let journal = PresenceModule::default().conversation_journal(db.clone());
    let activate = |assistant, thread, channel| {
        db.with_connection(|c| {
            let tx = c.transaction()?;
            if let Some(channel) = channel {
                journal.activate_channel_for(&tx, assistant, channel, thread)?;
            } else {
                journal.activate_assistant(&tx, assistant, thread, None)?;
            }
            tx.commit()?;
            Ok(())
        })
    };

    let primary = assistants::DEFAULT_ASSISTANT_ID;
    activate(primary, "principal-local", None).unwrap();
    activate(primary, "principal-telegram", Some("telegram:principal")).unwrap();
    activate(&alternate.id, "alterno-local", None).unwrap();
    activate(&alternate.id, "alterno-telegram", Some("telegram:alterno")).unwrap();
    assert!(activate(primary, "alterno-telegram", Some("telegram:principal")).is_err());
    for (thread, text) in [
        ("principal-local", "Local principal"),
        ("principal-telegram", "Telegram principal"),
        ("alterno-local", "Local alterno"),
        ("alterno-telegram", "Telegram alterno"),
    ] {
        journal.prepare_user("codex", thread, text, None).unwrap();
    }
    let primary_id = assistants::active_session(db, primary).unwrap().unwrap().id;
    let old_id = assistants::active_session(db, &alternate.id)
        .unwrap()
        .unwrap()
        .id;
    let local = assistant_chat_page(db, &alternate.id, None).unwrap();
    assert_eq!(
        local
            .messages
            .iter()
            .map(|m| m.message.text.as_str())
            .collect::<Vec<_>>(),
        ["Local alterno", "Telegram alterno"]
    );
    assert!(local.messages.iter().all(|m| m.starts_session));
    let original = local.messages[0].id.parse().unwrap();
    let cross = assistant_chat_page(db, primary, None).unwrap();
    assert_eq!(
        cross
            .messages
            .iter()
            .map(|m| m.message.text.as_str())
            .collect::<Vec<_>>(),
        ["Local principal", "Telegram principal"]
    );
    assert!(
        assistant_chat_page(
            db,
            &alternate.id,
            Some(ChatCursor {
                message_id: cross.messages[0].id.clone(),
                created_at: cross.messages[0].message.created_at.clone(),
            })
        )
        .is_err()
    );

    activate(&alternate.id, "alterno-nuevo", None).unwrap();
    assert_eq!(
        assistants::active_session(db, primary).unwrap().unwrap().id,
        primary_id
    );
    let current = assistants::active_session(db, &alternate.id)
        .unwrap()
        .unwrap();
    assert!(current.empty);
    assert_ne!(current.id, old_id);
    assert!(
        journal
            .prepare_user(
                "codex",
                "alterno-nuevo",
                "Cita ajena",
                Some(cross.messages[0].id.parse().unwrap())
            )
            .is_err()
    );
    journal
        .prepare_user("codex", "alterno-nuevo", "Continúa aquí", Some(original))
        .unwrap();

    let origin = gennie_presence::delegation::origin(db, current.id)
        .unwrap()
        .unwrap();
    origin.validate().unwrap();
    assert_eq!(origin.bot_id, alternate.id);
    backend.refresh().unwrap();
    assert_eq!(backend.snapshot.assistant_chats.len(), 2);
    assert_eq!(
        backend.snapshot.assistant_chats[1].active_id.as_deref(),
        Some(current.id.to_string().as_str())
    );
    assert!(
        backend
            .apply(Operation::SendToAssistant {
                assistant: alternate.id.clone(),
                session: Some(old_id.to_string()),
                text: "Destino viejo".into(),
                quote: None,
            })
            .unwrap_err()
            .to_string()
            .contains("sesión activa cambió")
    );
    let db = &backend.state.db;
    db.with_connection(|c| {
        let tx = c.transaction()?;
        journal.activate_assistant(&tx, &alternate.id, "alterno-vacio", None)?;
        tx.execute("UPDATE modules SET active=1 WHERE name='llm'", [])?;
        tx.commit()?;
        Ok(())
    })
    .unwrap();
    let empty_id = assistants::active_session(db, &alternate.id)
        .unwrap()
        .unwrap()
        .id
        .to_string();
    drop(backend);

    let mut reopened = fixture.open();
    let page = assistant_chat_page(&reopened.state.db, &alternate.id, None).unwrap();
    assert_eq!(page.messages.len(), 3);
    assert_eq!(
        page.messages[2].quote.as_ref().unwrap().text,
        "Local alterno"
    );
    assert_eq!(
        reopened.snapshot.assistant_chats[1].active_id.as_deref(),
        Some(empty_id.as_str())
    );
    reopened
        .apply(Operation::NewAssistantChat(alternate.id.clone()))
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while reopened.snapshot.confirmation.is_none() && std::time::Instant::now() < deadline {
        reopened.tick();
        std::thread::yield_now();
    }
    assert_eq!(
        reopened.snapshot.confirmation.as_deref(),
        Some("Nuevo chat preparado")
    );
    assert_eq!(
        reopened.snapshot.assistant_chats[1].active_id.as_deref(),
        Some(empty_id.as_str())
    );
    assert_eq!(
        reopened.snapshot.assistant_chats[0].active_id.as_deref(),
        Some(primary_id.to_string().as_str())
    );
}

#[test]
fn coordinator_preserves_read_selection_mutations_and_shutdown_across_reopen() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    assert!(backend.llm.is_none());
    assert!(backend.voice.is_none());
    assert!(backend.dictation.is_none());
    assert_eq!(backend.started.len(), 1);
    assert_eq!(backend.modules[backend.started[0]].name(), "presence");
    // Los módulos apagados también reciben todas sus migraciones.
    for module in &backend.modules {
        backend
            .state
            .db
            .with_connection(|connection| {
                let count: i64 = connection.query_row(
                    &format!(
                        "SELECT count(*) FROM _soc_migrations_{}",
                        module.migration_namespace()
                    ),
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(count as usize, module.migrations().len());
                Ok(())
            })
            .unwrap();
    }

    let first = append_conversation(&backend, "first", "Primer mensaje");
    let active = append_conversation(&backend, "active", "Mensaje activo");
    backend.refresh().unwrap();
    assert_eq!(backend.snapshot.active_id.as_deref(), Some(active.as_str()));
    backend
        .apply(Operation::Select(Some(first.clone())))
        .unwrap();
    backend.refresh().unwrap();
    assert_eq!(
        backend.snapshot.selected_id.as_deref(),
        Some(first.as_str())
    );
    assert_eq!(backend.snapshot.active_id.as_deref(), Some(active.as_str()));
    assert_eq!(backend.snapshot.messages[0].text, "Primer mensaje");
    assert!(
        backend
            .apply(Operation::Send(
                "No enviar sin módulo de conversación".into()
            ))
            .is_err()
    );
    let before = history::load(&backend.state.db, Some(first.parse().unwrap())).unwrap();

    backend
        .apply(Operation::Rename(first.clone(), "Nombre guardado".into()))
        .unwrap();
    backend.refresh().unwrap();
    assert_eq!(
        backend.snapshot.confirmation.as_deref(),
        Some("Nombre guardado")
    );
    assert!(
        backend
            .apply(Operation::Rename(first.clone(), "   ".into()))
            .is_err()
    );
    assert!(
        backend
            .apply(Operation::Rename(first.clone(), "ñ".repeat(201)))
            .is_err()
    );
    backend.refresh().unwrap();
    let after = history::load(&backend.state.db, Some(first.parse().unwrap())).unwrap();
    assert_eq!(before.selected_messages, after.selected_messages);
    assert_eq!(
        backend
            .snapshot
            .conversations
            .iter()
            .find(|c| c.id == first)
            .unwrap()
            .title,
        "Nombre guardado"
    );

    let motion = !backend.snapshot.reduced_motion;
    backend.apply(Operation::Motion(motion)).unwrap();
    backend.refresh().unwrap();
    assert_eq!(backend.snapshot.reduced_motion, motion);
    assert_eq!(
        gennie_configs::reduced_motion(&backend.state.db).unwrap(),
        motion
    );
    let clone = backend.state.db.clone();
    backend.close().unwrap();
    backend.close().unwrap();
    assert!(clone.with_connection(|_| Ok(())).is_err());
    drop(backend);

    let mut reopened = fixture.open();
    assert_eq!(reopened.snapshot.reduced_motion, motion);
    assert_eq!(
        reopened.snapshot.active_id.as_deref(),
        Some(active.as_str())
    );
    assert_eq!(
        reopened
            .snapshot
            .conversations
            .iter()
            .find(|c| c.id == first)
            .unwrap()
            .title,
        "Nombre guardado"
    );
    reopened
        .apply(Operation::Select(Some(first.clone())))
        .unwrap();
    reopened.refresh().unwrap();
    assert_eq!(reopened.snapshot.messages.len(), 2);
    reopened.apply(Operation::Delete(first.clone())).unwrap();
    reopened.refresh().unwrap();
    assert!(
        !reopened
            .snapshot
            .conversations
            .iter()
            .any(|c| c.id == first)
    );
    assert_eq!(
        reopened.snapshot.active_id.as_deref(),
        Some(active.as_str())
    );
    assert_eq!(reopened.snapshot.messages[0].text, "Mensaje activo");
    assert!(reopened.apply(Operation::Delete(first.clone())).is_err());
    reopened
        .state
        .db
        .with_connection(|connection| {
            let count: i64 = connection.query_row(
                "SELECT count(*) FROM presence_history WHERE conversation_id=?1",
                [first.parse::<i64>().unwrap()],
                |row| row.get(0),
            )?;
            assert_eq!(count, 0);
            Ok(())
        })
        .unwrap();
    reopened.close().unwrap();
    drop(reopened);
    let mut final_open = fixture.open();
    assert_eq!(final_open.snapshot.conversations.len(), 1);
    assert_eq!(final_open.snapshot.messages.len(), 2);
    final_open.close().unwrap();
}

#[test]
fn startup_rejects_a_busy_execution_lock_before_initializing_modules() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|connection| {
        connection.execute(
            "UPDATE modules SET active=1 WHERE name IN ('assignments','plugins')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();

    let path = fixture
        .config
        .database_path
        .with_extension("executions.lock");
    let held = std::fs::File::create(&path).unwrap();
    held.try_lock().unwrap();
    let helper = std::env::current_exe().unwrap();
    let error = Backend::open_config(fixture.config.clone(), helper.to_str().unwrap())
        .err()
        .expect("El arranque debe respetar el bloqueo de la instancia anterior");
    assert!(
        error
            .to_string()
            .contains("Cierra la otra instancia de Gennie")
    );
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|connection| {
        let initialized: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='_soc_migrations_presence')",
            [],
            |row| row.get(0),
        )?;
        assert!(!initialized, "Presence migró con el bloqueo ocupado");
        Ok(())
    })
    .unwrap();
    db.close().unwrap();

    drop(held);
    assert!(path.is_file());
    let mut backend = fixture.open();
    assert!(backend.executions.is_some());
    backend.close().unwrap();
}

#[test]
fn dictation_settings_are_rejected_while_live_suspends_dictation_events() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    backend.live = gennie_live::Controller::new(true, gennie_configs::LiveMode::Codex);
    backend.live.start(false, None, None, || Ok(())).unwrap();

    let error = backend
        .apply(Operation::Dictation(DictationSettings::default()))
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Finaliza GPT Live antes de guardar los ajustes de dictado"
    );
    assert!(!backend.snapshot.dictation_save.pending);
    backend.close().unwrap();
}

#[test]
fn telegram_default_uses_the_same_bot_profile_and_permissions() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    let db = &backend.state.db;
    let mut desktop = gennie_employees::load(db, gennie_employees::Role::Bot).unwrap();
    desktop.personality = "Personalidad privada".into();
    desktop.instructions = "Instrucciones privadas".into();
    desktop.read_files = true;
    desktop.run_commands = true;
    gennie_employees::save(db, &desktop).unwrap();

    let settings = telegram_settings(db, None).unwrap();
    assert_eq!(
        settings,
        gennie_employees::runtime_settings(db, gennie_employees::Role::Bot).unwrap()
    );
    assert!(telegram_settings(db, Some(&desktop.id)).is_err());
    assert!(backend.snapshot.telegram.bot_id.is_none());
    assert!(backend.snapshot.active_id.is_none());
    backend.close().unwrap();
}

#[test]
fn missing_helper_fails_before_creating_the_database() {
    let fixture = Fixture::new();
    let missing = fixture.directory.join("missing-helper");
    let result = Backend::open_config(fixture.config.clone(), missing.to_str().unwrap());
    assert!(result.is_err());
    assert!(!fixture.config.database_path.exists());
}

#[test]
fn failed_history_save_preserves_completed_reply_until_it_is_persisted() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    let id = append_conversation(&backend, "failed-save", "Primera pregunta");
    let journal = PresenceModule::default().conversation_journal(backend.state.db.clone());
    // El mismo texto en un turno anterior no demuestra que el turno actual esté guardado.
    journal
        .append("codex", "failed-save", "assistant", "Respuesta sin guardar")
        .unwrap();
    journal
        .append("codex", "failed-save", "user", "Nueva pregunta")
        .unwrap();
    backend.refresh().unwrap();
    assert_eq!(backend.snapshot.active_id.as_deref(), Some(id.as_str()));
    backend.last_completed = Some("Respuesta sin guardar".into());
    backend.failed_turn = true;
    backend.refresh_controls();
    assert_eq!(backend.snapshot.reply, "Respuesta sin guardar");
    let stored_count = backend.snapshot.messages.len();

    journal
        .append("codex", "failed-save", "assistant", "Respuesta sin guardar")
        .unwrap();
    backend.refresh().unwrap();
    assert!(backend.snapshot.reply.is_empty());
    assert_eq!(backend.snapshot.messages.len(), stored_count + 1);
    assert_eq!(
        backend.snapshot.messages.last().unwrap().text,
        "Respuesta sin guardar"
    );
    backend.close().unwrap();
}

#[test]
fn desktop_resolves_relative_database_against_the_env_file_not_flutter_working_directory() {
    let config = Config {
        database_path: "data/gennie.sqlite3".into(),
        db_busy_timeout_ms: 500,
    };
    assert_eq!(
        resolve_config_path(config, "/checkout/.env").database_path,
        PathBuf::from("/checkout/data/gennie.sqlite3")
    );
    let config = Config {
        database_path: "/absolute/database.sqlite3".into(),
        db_busy_timeout_ms: 500,
    };
    assert_eq!(
        resolve_config_path(config, "/checkout/.env").database_path,
        PathBuf::from("/absolute/database.sqlite3")
    );
}

#[test]
fn repeated_connection_failure_reports_each_unsent_attempt() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    append_conversation(&backend, "missing-thread", "Chat activo");
    for id in ["first", "second"] {
        backend.snapshot.turn = Some(TurnProgress {
            id: id.into(),
            stopping: false,
        });
        let mut errors = Vec::new();
        backend.observe_speech(
            id,
            gennie_llm::SpeechEvent::Finished {
                cancelled: false,
                error: Some("No se puede reanudar".into()),
                error_recorded: false,
            },
            &mut errors,
        );
        for (error, saved) in errors {
            backend.record_error(error, saved, true);
        }
    }
    let history = history::load(&backend.state.db, None).unwrap();
    assert_eq!(
        history
            .messages
            .iter()
            .filter(|m| m.text == "Error: No se puede reanudar")
            .count(),
        2
    );
    backend.close().unwrap();
}

#[test]
fn system_notices_persist_without_duplicating_provider_errors_or_switching_read_selection() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    let first = append_conversation(&backend, "first-notice", "Primer chat");
    let second = append_conversation(&backend, "second-notice", "Chat activo");
    backend.snapshot.selected_id = Some(first.clone());
    backend.refresh().unwrap();
    backend.record_error(
        "El proveedor rechazó la operación (código -32600)".into(),
        true,
        true,
    );
    assert!(backend.snapshot.error_recorded);
    assert_eq!(
        backend.snapshot.selected_id.as_deref(),
        Some(first.as_str())
    );
    let selected = history::load(&backend.state.db, Some(first.parse().unwrap())).unwrap();
    assert_eq!(selected.selected_messages.len(), 2);
    assert_eq!(selected.messages.len(), 3);
    let notice = selected.messages.last().unwrap();
    assert_eq!(notice.speaker, "system");
    assert_eq!(
        notice.text,
        "Error: El proveedor rechazó la operación (código -32600)"
    );
    assert!(!notice.created_at.is_empty());
    // El mismo error ya guardado por el worker no debe repetirse.
    backend.record_error(
        "El proveedor rechazó la operación (código -32600)".into(),
        true,
        true,
    );
    assert_eq!(
        history::load(&backend.state.db, None)
            .unwrap()
            .messages
            .len(),
        3
    );
    // Dos avisos locales iguales en instantes distintos son dos sucesos reales.
    backend.record_error("Sin audio".into(), false, true);
    backend.record_error("Sin audio".into(), false, true);
    backend.close().unwrap();
    drop(backend);
    let mut backend = fixture.open();
    assert_eq!(backend.snapshot.active_id.as_deref(), Some(second.as_str()));
    assert_eq!(backend.snapshot.messages.len(), 5);
    backend.state.db.close().unwrap();
    backend.record_error("Fallo visible".into(), false, true);
    assert!(!backend.snapshot.error_recorded);
    assert!(
        backend
            .snapshot
            .error
            .as_deref()
            .unwrap()
            .contains("No se pudo guardar el aviso")
    );
}

#[test]
fn system_notice_before_first_chat_is_local_and_does_not_create_provider_session() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    backend.record_error("Sin conectar".into(), false, true);
    assert!(backend.snapshot.error_recorded);
    assert!(backend.snapshot.active_id.is_none());
    assert_eq!(
        backend.snapshot.conversations[0].title,
        "Avisos del sistema"
    );
    assert_eq!(backend.snapshot.messages[0].speaker, "system");
    assert!(backend.llm.is_none());
    backend.close().unwrap();
}

#[test]
fn model_controls_report_unavailable_modules_and_reject_requests() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    assert_eq!(backend.snapshot.models.len(), 2);
    for model in [LocalModel::Voice, LocalModel::Dictation] {
        let info = backend
            .snapshot
            .models
            .iter()
            .find(|info| info.model == model)
            .unwrap();
        assert_eq!(info.state, ModelState::Unavailable);
        assert!(backend.apply(Operation::Model(model, true)).is_err());
        assert!(backend.apply(Operation::Model(model, false)).is_err());
    }
    backend.close().unwrap();
}

#[test]
fn memory_query_does_not_mutate_snapshot_or_create_processes() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    backend.snapshot.confirmation = Some("Conservar aviso".into());
    for model in [LocalModel::Voice, LocalModel::Dictation] {
        assert_eq!(backend.model_memory(model), None);
    }
    assert_eq!(
        backend.snapshot.confirmation.as_deref(),
        Some("Conservar aviso")
    );
    backend.close().unwrap();
}

#[test]
fn assignment_commit_refreshes_snapshot_and_survives_reopen_without_provider() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute("UPDATE modules SET active=1 WHERE name='assignments'", [])?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    let mut backend = fixture.open();
    let document=serde_json::json!({"title":"Investigar IA","description":"Comparar fuentes de autos autónomos","kind":"goal","priority":"high","status":"active","timezone":"America/Bogota"}).to_string();
    backend
        .apply(Operation::SaveAssignment(
            None,
            None,
            "runtime-event".into(),
            document.clone(),
        ))
        .unwrap();
    backend.refresh().unwrap();
    assert!(backend.snapshot.assignments_enabled);
    assert_eq!(backend.snapshot.assignments.len(), 1);
    assert!(backend.llm.is_none());
    assert!(backend.snapshot.confirmation.is_some());
    let record = backend.snapshot.assignments[0].clone();
    let mut edited: gennie_assignments::Document = serde_json::from_str(&record.document).unwrap();
    edited.status = gennie_assignments::Status::Paused;
    backend
        .assignments
        .update(record.id.parse().unwrap(), record.revision, edited)
        .unwrap();
    backend.tick();
    assert!(backend.snapshot.assignments[0].document.contains("paused"));
    backend.close().unwrap();
    let mut reopened = fixture.open();
    assert_eq!(reopened.snapshot.assignments.len(), 1);
    assert!(reopened.snapshot.assignments[0].document.contains("paused"));
    reopened.close().unwrap();
}

// Fuerza la alternativa local de Gennie sin lanzar un proveedor en las pruebas de composición.
fn prevent_delegation_inference(db: &Database) {
    db.with_connection(|c|{
        c.execute_batch("CREATE TRIGGER prevent_delegation_inference BEFORE UPDATE OF render_attempted_at ON llm_delegation_updates BEGIN SELECT RAISE(ABORT,'fixture'); END")?;
        Ok(())
    }).unwrap();
}

#[test]
fn plugin_origin_comes_from_the_emitting_turn_not_the_active_or_selected_chat() {
    use gennie_plugins::BuildJournal;
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    let first = append_conversation(&backend, "plugin-first", "Petición inicial");
    let second = append_conversation(&backend, "plugin-second", "Otra conversación");
    let invocation = Arc::new(Mutex::new(Some("plugin-first".into())));
    let llm = Arc::new(gennie_llm::LlmModule::with_journal(
        PresenceModule::default().conversation_journal(backend.state.db.clone()),
    ));
    llm.start(&backend.state).unwrap();
    let journal = PluginJournal {
        assignments: backend.assignments.clone(),
        executions: Default::default(),
        db: backend.state.db.clone(),
        invocation: invocation.clone(),
        llm: llm.clone(),
    };
    backend.snapshot.selected_id = Some(second.clone());
    let origin = journal.origin().unwrap();
    assert_eq!(origin.to_string(), first);
    *invocation.lock().unwrap() = Some("plugin-second".into());
    let target = journal.target(origin).unwrap();
    let update = gennie_llm::delegation::Update {
        event_key: "plugin-origin-test:1".into(),
        delegation_id: "plugin-job:7".into(),
        request_id: "request:7".into(),
        origin: target,
        source_id: "plugin_builder".into(),
        job_id: 7,
        plugin_id: "fixture".into(),
        display_name: "Integración de prueba".into(),
        objective: "Petición inicial".into(),
        sequence: 1,
        state: gennie_llm::delegation::State::Queued,
        kind: gennie_llm::delegation::Kind::Status,
        detail: "Avance PRIVADO del primer trabajo".into(),
    };
    prevent_delegation_inference(&backend.state.db);
    journal.deliver(&update).unwrap();
    for _ in 0..200 {
        let delivered:bool=backend.state.db.with_connection(|c|Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM presence_delegation_messages WHERE event_key='plugin-origin-test:1')",[],|r|r.get(0))?)).unwrap();
        if delivered {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let history = history::load(&backend.state.db, Some(origin)).unwrap();
    assert_eq!(history.active_id.unwrap().to_string(), second);
    assert_eq!(
        history.selected_messages.last().unwrap().text,
        "Ya tengo tu solicitud en cola. Te aviso por aquí cuando tenga el resultado."
    );
    assert_eq!(
        history.selected_messages.last().unwrap().speaker,
        "assistant"
    );
    llm.stop(&backend.state).unwrap();
    *invocation.lock().unwrap() = None;
    assert!(journal.origin().is_err());
    backend.close().unwrap();
}

#[test]
fn plugin_startup_applies_saved_browser_permissions_before_the_first_request() {
    let browser = gennie_browser::BrowserModule::new(
        std::env::temp_dir().join("gennie-permissions-no-runtime"),
    )
    .controller();
    let settings = gennie_llm::Settings {
        local_actions: true,
        run_commands: true,
        ..Default::default()
    };
    super::configure_browser_permissions(&browser, Some(&settings));
    assert!(
        browser
            .automate(serde_json::json!({"method":"task_page","action":"create"}))
            .unwrap_err()
            .to_string()
            .contains("módulo de navegador")
    );
    super::configure_browser_permissions(&browser, None);
    assert!(
        browser
            .automate(serde_json::json!({"method":"task_page","action":"create"}))
            .unwrap_err()
            .to_string()
            .contains("control de aplicaciones")
    );
}

#[test]
fn architect_configuration_uses_real_worker_without_starting_a_model_or_changing_chat() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute("UPDATE modules SET active=1 WHERE name='llm'", [])?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    let mut backend = fixture.open();
    let result: serde_json::Value =
        serde_json::from_str(&backend.employee_request(r#"{"action":"list"}"#).unwrap()).unwrap();
    assert_eq!(result["profiles"].as_array().unwrap().len(), 5);
    let mut helper = result["profiles"][1].clone();
    let previous_revision = helper["revision"].as_i64().unwrap();
    helper["personality"] = serde_json::json!("Metódico");
    helper["model"] = serde_json::json!("helper-model");
    let request = serde_json::json!({"action":"save","profile":helper}).to_string();
    let saved: serde_json::Value =
        serde_json::from_str(&backend.employee_request(&request).unwrap()).unwrap();
    assert_eq!(saved["profile"]["revision"], previous_revision + 1);
    assert!(backend.employee_request(&request).is_err());
    assert_eq!(backend.llm.as_ref().unwrap().settings().model, "gpt-6-luna");
    assert_eq!(
        gennie_employees::runtime_settings(&backend.state.db, gennie_employees::Role::Helper)
            .unwrap()
            .model,
        "helper-model"
    );
    let mut bot = result["profiles"][0].clone();
    bot["instructions"] = serde_json::json!("Responde con ejemplos.");
    bot["model"] = serde_json::json!("chat-model");
    bot["effort"] = serde_json::json!("high");

    let invalid_image = serde_json::json!({"action":"save","profile":bot,"avatar":"aW52YWxpZA=="});
    assert!(
        backend
            .employee_request(&invalid_image.to_string())
            .is_err()
    );
    assert_eq!(backend.llm.as_ref().unwrap().settings().model, "gpt-6-luna");
    let stored = gennie_employees::load(&backend.state.db, gennie_employees::Role::Bot).unwrap();
    assert_eq!(serde_json::to_value(stored).unwrap(), result["profiles"][0]);
    backend
        .employee_request(&serde_json::json!({"action":"save","profile":bot}).to_string())
        .unwrap();
    assert_eq!(
        backend.llm.as_ref().unwrap().settings().instructions,
        "Responde con ejemplos."
    );
    let effective = backend.llm.as_ref().unwrap().settings();
    assert_eq!(effective.model, "chat-model");
    assert_eq!(effective.effort, "high");
    assert_eq!(
        gennie_employees::runtime_settings(&backend.state.db, gennie_employees::Role::Helper)
            .unwrap()
            .model,
        "helper-model"
    );
    backend
        .state
        .db
        .with_connection(|c| {
            assert_eq!(
                c.query_row("SELECT count(*) FROM codex_conversation", [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
            assert_eq!(
                c.query_row("SELECT count(*) FROM presence_history", [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
            assert_eq!(
                c.query_row("SELECT count(*) FROM plugin_build_jobs", [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
            Ok(())
        })
        .unwrap();
    backend.close().unwrap();
    let mut backend = fixture.open();
    assert_eq!(backend.llm.as_ref().unwrap().settings().model, "chat-model");
    assert_eq!(backend.llm.as_ref().unwrap().settings().effort, "high");
    assert_eq!(
        backend.llm.as_ref().unwrap().settings().instructions,
        "Responde con ejemplos."
    );
    backend.close().unwrap();
}

#[test]
fn employee_default_migration_preserves_a_customized_profile() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.migrate("presence", PresenceModule::default().migrations())
        .unwrap();
    db.migrate("llm", gennie_llm::LlmModule::default().migrations())
        .unwrap();
    let employees = gennie_employees::EmployeesModule;
    db.migrate(employees.name(), &employees.migrations()[..3])
        .unwrap();
    let mut ca2web = gennie_employees::load_by_id(&db, "ca2web").unwrap();
    ca2web.read_files = true;
    let saved = gennie_employees::save(&db, &ca2web).unwrap();
    db.migrate(employees.name(), employees.migrations())
        .unwrap();
    assert_eq!(gennie_employees::load_by_id(&db, "ca2web").unwrap(), saved);
    assert!(
        gennie_employees::runtime_settings_by_id(&db, "ca2web_boss")
            .unwrap()
            .local_actions
    );
    db.close().unwrap();
}

#[test]
fn architect_catalog_expands_without_llm_and_reopens_without_replacing_bases() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.migrate("presence", PresenceModule::default().migrations())
        .unwrap();
    db.migrate("llm", gennie_llm::LlmModule::default().migrations())
        .unwrap();
    let employees = gennie_employees::EmployeesModule;
    db.migrate(employees.name(), &employees.migrations()[..1])
        .unwrap();
    assert!(gennie_employees::load_by_id(&db, "ca2web").is_err());
    db.close().unwrap();

    let mut backend = fixture.open();
    assert!(backend.llm.is_none());
    let result: serde_json::Value =
        serde_json::from_str(&backend.employee_request(r#"{"action":"list"}"#).unwrap()).unwrap();
    let initial_profiles = result["profiles"].as_array().unwrap();
    let ca2web = initial_profiles
        .iter()
        .find(|profile| profile["id"] == "ca2web")
        .unwrap();
    assert_eq!(ca2web["name"], "Ca2Web");
    assert_eq!(ca2web["role"], "helper");
    assert_eq!(
        result["ca2web_instructions"],
        serde_json::json!({
            "analysis": gennie_ca2web::INSTRUCTIONS,
            "build": gennie_ca2web::BUILD_INSTRUCTIONS,
            "check": gennie_ca2web::CHECK_INSTRUCTIONS,
        })
    );
    for id in ["gennie", "ca2web", "ca2web_boss"] {
        let settings = gennie_employees::runtime_settings_by_id(&backend.state.db, id).unwrap();
        assert!(settings.read_files && settings.write_files);
        assert!(settings.run_commands && settings.local_actions);
    }
    let guide = gennie_employees::load(&backend.state.db, gennie_employees::Role::Guide).unwrap();
    assert!(guide.enabled);
    assert!(!guide.read_files && !guide.write_files && !guide.run_commands && !guide.local_actions);
    let mut draft = initial_profiles[1].clone();
    draft["name"] = serde_json::json!("Investigador reutilizable");
    draft["role"] = serde_json::json!("researcher");
    draft["enabled"] = serde_json::json!(false);
    let created: serde_json::Value = serde_json::from_str(
        &backend
            .employee_request(&serde_json::json!({"action":"create","profile":draft}).to_string())
            .unwrap(),
    )
    .unwrap();
    let id = created["profile"]["id"].as_str().unwrap();
    let mut profile = created["profile"].clone();
    profile["personality"] = serde_json::json!("Preciso");
    let saved: serde_json::Value = serde_json::from_str(
        &backend
            .employee_request(&serde_json::json!({"action":"save","profile":profile}).to_string())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(saved["profile"]["revision"], 2);
    backend.close().unwrap();
    let mut backend = fixture.open();
    let result: serde_json::Value =
        serde_json::from_str(&backend.employee_request(r#"{"action":"list"}"#).unwrap()).unwrap();
    let profiles = result["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), initial_profiles.len() + 1);
    for profile in initial_profiles {
        assert!(profiles.contains(profile));
    }
    let loaded: serde_json::Value = serde_json::from_str(
        &backend
            .employee_request(&serde_json::json!({"action":"get","id":id}).to_string())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(loaded["profile"], saved["profile"]);
    assert!(
        backend
            .employee_request(r#"{"action":"remove","id":"gennie","revision":1}"#)
            .is_err()
    );
    assert!(
        backend
            .employee_request(
                &serde_json::json!({"action":"remove","id":id,"revision":1}).to_string()
            )
            .is_err()
    );
    backend
        .employee_request(&serde_json::json!({"action":"remove","id":id,"revision":2}).to_string())
        .unwrap();
    backend
        .state
        .db
        .with_connection(|c| {
            for table in [
                "codex_conversation",
                "presence_history",
                "plugin_build_jobs",
            ] {
                assert_eq!(
                    c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                        .get::<_, i64>(0))?,
                    0
                );
            }
            Ok(())
        })
        .unwrap();
    backend.close().unwrap();
}

#[test]
fn manual_mcp_reads_saved_bot_permissions_without_starting_conversation() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute("UPDATE modules SET active=1 WHERE name='plugins'", [])?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    let mut backend = fixture.open();
    assert!(backend.llm.is_none());
    let mut bot = gennie_employees::load(&backend.state.db, gennie_employees::Role::Bot).unwrap();
    bot.run_commands = false;
    bot.local_actions = false;
    bot = gennie_employees::save(&backend.state.db, &bot).unwrap();
    let saved = backend.plugins.request(serde_json::json!({"action":"mcp_save","expected_revision":0,"specification":{"id":"manual_fixture","name":"Prueba propia","connection":{"type":"http","url":"http://127.0.0.1:9/mcp"},"timeout_seconds":1}})).unwrap();
    let request = serde_json::json!({"action":"mcp_connect","server_id":"manual_fixture","expected_revision":saved["server"]["revision"]});
    let error = backend.plugins.request(request).unwrap_err().to_string();
    assert!(
        error.contains("comandos y control de aplicaciones"),
        "{error}"
    );
    bot.run_commands = true;
    bot.local_actions = true;
    bot.read_files = false;
    bot.write_files = false;
    gennie_employees::save(&backend.state.db, &bot).unwrap();
    let saved = backend.plugins.request(serde_json::json!({"action":"mcp_save","expected_revision":0,"specification":{"id":"stdio_fixture","name":"Programa no enviado","connection":{"type":"stdio","command":"/usr/bin/false","args":[]},"timeout_seconds":1}})).unwrap();
    let error = backend.plugins.request(serde_json::json!({"action":"mcp_connect","server_id":"stdio_fixture","expected_revision":saved["server"]["revision"]})).unwrap_err().to_string();
    assert!(error.contains("requiere los cuatro permisos"), "{error}");
    backend
        .state
        .db
        .with_connection(|c| {
            for table in [
                "codex_conversation",
                "plugin_mcp_attempts",
                "plugin_build_jobs",
            ] {
                let count: i64 =
                    c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
                assert_eq!(count, 0);
            }
            Ok(())
        })
        .unwrap();
    assert!(backend.llm.is_none());
    backend.close().unwrap();
}

#[test]
fn plugin_outbox_reaches_bot_and_origin_history_after_restart_without_inference() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    prevent_delegation_inference(&backend.state.db);
    let first = append_conversation(&backend, "outbox-first", "Solicitud de plugin");
    let second = append_conversation(&backend, "outbox-second", "OTHER_SESSION_PRIVATE");
    let target = gennie_presence::delegation::origin(&backend.state.db, first.parse().unwrap())
        .unwrap()
        .unwrap();
    backend.state.db.with_connection(|c| {
        c.execute("INSERT INTO plugin_build_jobs(request_key,plugin_id,origin,objective,trigger_conversation_id,base_revision,state,max_attempts,max_seconds,summary,delegation_origin,legacy_origin) VALUES('outbox-restart','fixture','https://example.com','Preparar plugin',?1,0,'interrupted',8,600,'PRIVATE_HELPER_ERROR',?2,0)",gennie_db::params![target.conversation_id,serde_json::to_string(&target)?])?;
        c.execute("INSERT INTO plugin_build_events(job_id,message,source_state,kind) VALUES(1,'PRIVATE_HELPER_ERROR','interrupted','status')",[])?;
        Ok(())
    }).unwrap();
    backend.close().unwrap();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute(
            "UPDATE modules SET active=1 WHERE name IN ('llm','plugins')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    let mut backend = fixture.open();
    let mut delivered = false;
    for _ in 0..200 {
        backend.tick();
        delivered = backend
            .state
            .db
            .with_connection(|c| {
                Ok(c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM presence_delegation_messages)",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        if delivered {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(delivered);
    let history = history::load(&backend.state.db, Some(first.parse().unwrap())).unwrap();
    assert_eq!(history.active_id.unwrap().to_string(), second);
    assert_eq!(history.selected_messages.len(), 3);
    assert_eq!(history.selected_messages[2].speaker, "assistant");
    assert!(history.selected_messages[2].text.contains("se interrumpió"));
    assert!(
        !history.selected_messages[2]
            .text
            .contains("PRIVATE_HELPER_ERROR")
    );
    let pages = chat_page(&backend.state.db, None).unwrap();
    let notice = pages
        .messages
        .iter()
        .find(|m| m.delegation.is_some())
        .unwrap();
    assert_eq!(notice.conversation_id, first);
    assert_eq!(notice.delegation.as_ref().unwrap().job_id, "1");
    let presented = backend
        .plugins
        .request(serde_json::json!({"action":"get_job","job_id":1}))
        .unwrap();
    assert_eq!(presented["job"]["bot_presentation"]["status"], "ready");
    assert_eq!(
        presented["job"]["bot_presentation"]["messages"][0]["text"],
        history.selected_messages[2].text
    );
    assert!(
        !presented["job"]["bot_presentation"]
            .to_string()
            .contains("PRIVATE_HELPER_ERROR")
    );
    backend
        .state
        .db
        .with_connection(|c| {
            assert_eq!(
                c.query_row("SELECT state FROM llm_delegation_updates", [], |r| r
                    .get::<_, String>(0))?,
                "delivered"
            );
            assert_eq!(
                c.query_row("SELECT count(*) FROM codex_conversation", [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
            assert_eq!(
                c.query_row("SELECT delivered FROM plugin_build_events", [], |r| r
                    .get::<_, i64>(0))?,
                1
            );
            Ok(())
        })
        .unwrap();
    backend.close().unwrap();
    let mut backend = fixture.open();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        history::load(&backend.state.db, Some(first.parse().unwrap()))
            .unwrap()
            .selected_messages
            .len(),
        3
    );
    let presented = backend
        .plugins
        .request(serde_json::json!({"action":"get_job","job_id":1}))
        .unwrap();
    assert_eq!(
        presented["job"]["bot_presentation"]["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    history::delete(&backend.state.db, first.parse().unwrap()).unwrap();
    let stale = backend
        .plugins
        .request(serde_json::json!({"action":"get_job","job_id":1}))
        .unwrap();
    assert_eq!(
        stale["job"]["bot_presentation"]["status"],
        "origin_unavailable"
    );
    assert!(
        stale["job"]["bot_presentation"]["messages"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    backend.close().unwrap();
}

#[test]
fn execution_outbox_reaches_bot_origin_once_with_plugins_off_and_no_model_or_effect() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    let origin_id = append_conversation(&backend, "execution-origin", "Petición autorizada")
        .parse::<i64>()
        .unwrap();
    let origin = gennie_presence::delegation::origin(&backend.state.db, origin_id)
        .unwrap()
        .unwrap();
    let active = append_conversation(&backend, "execution-other", "OTHER_SESSION_PRIVATE");
    let document:gennie_assignments::Document=serde_json::from_value(serde_json::json!({"title":"Revisión ficticia","description":"Consultar novedades","kind":"recurring","priority":"normal","status":"active","timezone":"America/Bogota","recurrence":{"frequency":"daily","local_time":"08:00"},"method":{"plugin_id":"fixture","functions":["read"]},"authorization":{"scope":"Solo la fuente ficticia","allowed_routes":["http"]}})).unwrap();
    let assignment = backend
        .assignments
        .create("execution-notice-fixture", document)
        .unwrap();
    let destination = gennie_assignments::execution::notices::Delivery {
        conversation_id: origin_id,
        bot_id: origin.bot_id.clone(),
        epoch: origin.epoch,
        provider_thread: origin.provider_thread.clone(),
    };
    let policy = serde_json::json!({"assignment":{"id":assignment.id,"instance_id":assignment.instance_id,"revision":assignment.revision,"document":assignment.document},"trigger":"delivery","calendar":{"kind":"weekly","zone":"America/Bogota","local_time":"08:00","weekdays":[1,2,3,4,5,6,7],"dst":{"repeated":"earlier","missing":"skip"}},"target":{"kind":"web","plugin_id":"fixture","function":"read","revision":1},"arguments":{"query":"original"},"route":"http","misfire":"skip_missed","max_lateness_minutes":5,"delivery":destination});
    let notice = gennie_assignments::execution::notices::Notice {
        template: None,
        event_key: "assignment-execution:1".into(),
        destination,
        assignment_id: assignment.id,
        instance_id: assignment.instance_id.clone(),
        policy_id: "notice-policy".into(),
        policy_revision: 1,
        run_id: 1,
        title: "Revisión ficticia".into(),
        scheduled_at: "2026-10-29T13:00:00Z".into(),
        state: "uncertain".into(),
        code: "effect_unconfirmed".into(),
        observation: None,
        observation_truncated: false,
        guidance: None,
    };
    let update = gennie_llm::notices::Update {
        template: None,
        event_key: notice.event_key.clone(),
        origin,
        reference: gennie_llm::notices::Reference {
            novelty: None,
            assignment_id: assignment.id,
            instance_id: assignment.instance_id.clone(),
            policy_id: notice.policy_id.clone(),
            policy_revision: 1,
            run_id: 1,
            state: "uncertain".into(),
        },
        title: notice.title.clone(),
        scheduled_at: notice.scheduled_at.clone(),
        state: notice.state.clone(),
        code: notice.code.clone(),
        observation: None,
        observation_truncated: false,
        guidance: None,
    };
    backend.state.db.with_connection(|c|{
        let tx=c.transaction()?;
        tx.execute("INSERT INTO assignment_execution_policies(id,assignment_id,instance_id,trigger,revision,enabled,state) VALUES('notice-policy',?1,?2,'delivery',1,0,'review_required')",gennie_db::params![assignment.id,assignment.instance_id])?;
        tx.execute("INSERT INTO assignment_execution_versions(policy_id,revision,document) VALUES('notice-policy',1,?1)",[policy.to_string()])?;
        tx.execute("INSERT INTO assignment_execution_runs(id,policy_id,policy_revision,scheduled_at,state,code) VALUES(1,'notice-policy',1,'2026-10-29T13:00:00Z','uncertain','effect_unconfirmed')",[])?;
        tx.execute("INSERT INTO assignment_execution_notices(run_id,document) VALUES(1,?1)",[serde_json::to_string(&notice)?])?;
        // Salida preparada de antemano: el worker no tiene que consultar ningún modelo.
        tx.execute("INSERT INTO llm_execution_notices(event_key,bot_id,document,state,rendered_text) VALUES(?1,'gennie',?2,'ready','El resultado quedó sin confirmar; comprueba el efecto antes de reactivar.')",gennie_db::params![update.event_key,serde_json::to_string(&update)?])?;
        tx.execute("UPDATE modules SET active=1 WHERE name IN ('assignments','llm')",[])?;
        tx.commit()?;Ok(())
    }).unwrap();
    backend.close().unwrap();
    let mut backend = fixture.open();
    let control = backend.execution_control.clone().unwrap();
    let receiver = backend.llm.as_ref().unwrap().delegations();
    let mut confirmed = false;
    for _ in 0..100 {
        confirmed=backend.state.db.with_connection(|c|Ok(c.query_row("SELECT (SELECT count(*) FROM assignment_execution_notices WHERE state='accepted')=1 AND (SELECT count(*) FROM llm_execution_notices WHERE state='delivered')=1 AND (SELECT count(*) FROM presence_execution_messages)=1",[],|r|r.get::<_,bool>(0))?)).unwrap();
        if confirmed {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(confirmed);
    let flags = control
        .request(serde_json::json!({"action":"list","assignment_id":assignment.id}))
        .unwrap();
    assert_eq!(flags["runner_active"], false);
    assert_eq!(flags["notices_pending"], 0);
    assert!(
        control
            .request(serde_json::json!({"action":"notice_origin"}))
            .is_ok()
    );
    assert_eq!(
        history::active_conversation(&backend.state.db)
            .unwrap()
            .unwrap()
            .to_string(),
        active
    );
    let page = chat_page(&backend.state.db, None).unwrap();
    let messages = page
        .messages
        .iter()
        .filter(|m| m.execution.is_some())
        .collect::<Vec<_>>();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].conversation_id, origin_id.to_string());
    assert_eq!(messages[0].execution.as_ref().unwrap().run_id, "1");
    backend
        .state
        .db
        .with_connection(|c| {
            for table in [
                "codex_conversation",
                "plugin_build_jobs",
                "plugin_mcp_attempts",
            ] {
                assert_eq!(
                    c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                        .get::<_, i64>(0))?,
                    0
                );
            }
            Ok(())
        })
        .unwrap();
    backend.close().unwrap();
    assert!(receiver.accept_execution_notice(&update).is_err());
    assert!(
        control
            .request(serde_json::json!({"action":"list","assignment_id":assignment.id}))
            .is_err()
    );
    let mut reopened = fixture.open();
    assert_eq!(
        chat_page(&reopened.state.db, None)
            .unwrap()
            .messages
            .iter()
            .filter(|m| m.execution.is_some())
            .count(),
        1
    );
    reopened.close().unwrap();
}

#[test]
fn execution_template_reuses_the_origin_receipt_after_ack_loss_and_reopen() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    let origin_id = append_conversation(&backend, "template-origin", "Seguimiento autorizado")
        .parse::<i64>()
        .unwrap();
    let origin = gennie_presence::delegation::origin(&backend.state.db, origin_id)
        .unwrap()
        .unwrap();
    let active = append_conversation(&backend, "template-other", "Conversación seleccionada");
    let document = serde_json::from_value(serde_json::json!({
        "title":"Revisión ficticia","description":"Revisar los campos de prueba","kind":"goal",
        "priority":"normal","status":"active","timezone":"America/Bogota",
        "preparation":{"interval_minutes":1,"rationale":"Revisión de prueba"},
        "method":{"plugin_id":"fixture","functions":["read"]},
        "authorization":{"scope":"Lista de prueba","allowed_routes":["http"]},
        "monitoring":{"version":"v1","source":{"name":"Fuente de prueba","scope":"Lista de prueba",
            "identity_field":"id","arguments":{}},"conditions":[{"kind":"empty_field","field":"description"}],
            "options":["record","notify_template"],"destination":"chat","share_with_guide":[],"template_style":"question"}
    })).unwrap();
    let assignment = backend
        .assignments
        .create("local-question", document)
        .unwrap();
    let destination = gennie_assignments::execution::notices::Delivery {
        conversation_id: origin_id,
        bot_id: origin.bot_id,
        epoch: origin.epoch,
        provider_thread: origin.provider_thread,
    };
    let policy = serde_json::json!({
        "assignment":{"id":assignment.id,"instance_id":assignment.instance_id,"revision":assignment.revision,
            "document":assignment.document},"trigger":"preparation",
        "calendar":{"kind":"interval","anchor":1793278800,"seconds":60},
        "target":{"kind":"web","plugin_id":"fixture","function":"read","revision":1},"arguments":{},
        "route":"http","misfire":"skip_missed","max_lateness_minutes":5,"delivery":destination
    });
    let question = "Encargo «Revisión ficticia». El campo «description» está vacío. ¿Quieres completar ese campo?";
    let notice = gennie_assignments::execution::notices::Notice {
        event_key: "assignment-local:content:1".into(),
        destination,
        assignment_id: assignment.id,
        instance_id: assignment.instance_id.clone(),
        policy_id: "template-policy".into(),
        policy_revision: 1,
        run_id: 1,
        title: "Revisión ficticia".into(),
        scheduled_at: "2026-10-29T13:00:00Z".into(),
        state: "succeeded".into(),
        code: "observation_recorded".into(),
        observation: None,
        observation_truncated: false,
        guidance: None,
        template: Some(gennie_assignments::execution::notices::Template {
            kind: "content".into(),
            id: 1,
            asked: true,
            text: question.into(),
            draft: None,
            covered_events: Vec::new(),
        }),
    };
    backend.state.db.with_connection(|c| {
        let tx = c.transaction()?;
        tx.execute("INSERT INTO assignment_execution_policies(id,assignment_id,instance_id,trigger,revision,enabled,state)
            VALUES('template-policy',?1,?2,'preparation',1,1,'active')",gennie_db::params![assignment.id,assignment.instance_id])?;
        tx.execute("INSERT INTO assignment_execution_versions(policy_id,revision,document)
            VALUES('template-policy',1,?1)",[policy.to_string()])?;
        tx.execute("INSERT INTO assignment_execution_runs(id,policy_id,policy_revision,scheduled_at,state,code)
            VALUES(1,'template-policy',1,'2026-10-29T13:00:00Z','succeeded','observation_recorded')",[])?;
        tx.execute("INSERT INTO assignment_monitoring_local_facts(id,first_observation_run_id,recorded_run_id,latest_run_id,
            identity_key,condition_index,kind,fields) VALUES(1,1,1,1,'a',0,'empty_field','[\"description\"]')",[])?;
        tx.execute("INSERT INTO assignment_monitoring_notices(event_key,run_id,document) VALUES(?1,1,?2)",
            gennie_db::params![notice.event_key,serde_json::to_string(&notice)?])?;
        let saved = crate::executions::notice_update(&notice)?;
        let journal = PresenceModule::default().conversation_journal(backend.state.db.clone());
        assert!(journal.deliver_execution_notice(&tx, &saved, question)?);
        tx.execute("INSERT INTO llm_execution_notices(event_key,bot_id,document,state,rendered_text,notice_action)
            VALUES(?1,'gennie',?2,'delivered',?3,'notify')",
            gennie_db::params![saved.event_key,serde_json::to_string(&saved)?,question])?;
        let mut unsent = notice.clone();
        unsent.event_key = "assignment-local:content:2".into();
        unsent.template.as_mut().unwrap().id = 2;
        tx.execute("INSERT INTO assignment_monitoring_notices(event_key,run_id,document) VALUES(?1,1,?2)",
            gennie_db::params![unsent.event_key,serde_json::to_string(&unsent)?])?;
        tx.execute_batch("CREATE TRIGGER lose_template_ack BEFORE UPDATE ON assignment_monitoring_notices
            WHEN NEW.state='delivered' BEGIN SELECT RAISE(ABORT,'fixture ACK loss'); END;
            UPDATE modules SET active=1 WHERE name IN ('assignments','llm');")?;
        tx.commit()?;
        Ok(())
    }).unwrap();
    backend.close().unwrap();

    let wait_for_receipts = |backend: &Backend, outbox_state: &str| {
        let start = std::time::Instant::now();
        loop {
            let ready = backend.state.db.with_connection(|c| Ok(c.query_row(
                "SELECT (SELECT count(*) FROM assignment_monitoring_notices WHERE event_key=?1 AND state=?2)=1
                AND (SELECT count(*) FROM llm_execution_notices WHERE event_key=?1 AND state='delivered'
                    AND render_attempted_at IS NULL AND guide_state='not_requested' AND rendered_text=?3)=1
                AND (SELECT count(*) FROM presence_execution_messages)=1
                AND (?2='pending' OR (SELECT state FROM assignment_monitoring_notices
                    WHERE event_key='assignment-local:content:2')='discarded')
                AND (SELECT count(*) FROM codex_conversation)=0",
                gennie_db::params![notice.event_key,outbox_state,question], |r| r.get::<_,bool>(0))?)).unwrap();
            if ready {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "Falta el recibo {outbox_state}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let mut backend = fixture.open();
    wait_for_receipts(&backend, "pending");
    backend.close().unwrap();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| Ok(c.execute_batch("DROP TRIGGER lose_template_ack;")?))
        .unwrap();
    db.close().unwrap();

    let mut reopened = fixture.open();
    wait_for_receipts(&reopened, "delivered");
    let page = chat_page(&reopened.state.db, None).unwrap();
    let messages: Vec<_> = page
        .messages
        .iter()
        .filter(|m| m.execution.is_some())
        .collect();
    assert_eq!(messages.len(), 1);
    let message = messages[0];
    assert_eq!(message.conversation_id, origin_id.to_string());
    assert_eq!(message.message.text, question);
    assert_eq!(
        history::active_conversation(&reopened.state.db)
            .unwrap()
            .unwrap()
            .to_string(),
        active
    );
    let execution = message.execution.as_ref().unwrap();
    assert_eq!(execution.run_id, "1");
    let novelty = execution.novelty.as_ref().unwrap();
    assert_eq!(
        (&*novelty.kind, novelty.id, novelty.asked),
        ("content", 1, true)
    );
    reopened.close().unwrap();
}

fn seed_composed_monitoring(
    fixture: &Fixture,
    guide_enabled: bool,
    criteria: &str,
    body: &str,
    item_title: Option<&str>,
) -> i64 {
    fixture.seed_selection();
    let mut backend = fixture.open();
    let conversation = append_conversation(&backend, "monitoring-origin", "Seguimiento autorizado")
        .parse::<i64>()
        .unwrap();
    let mut profile =
        gennie_employees::load(&backend.state.db, gennie_employees::Role::Guide).unwrap();
    profile.enabled = guide_enabled;
    if guide_enabled && item_title.is_some() {
        profile.provider = "openai_decisions".into();
        profile.model = "gpt-6-luna".into();
    }
    gennie_employees::save(&backend.state.db, &profile).unwrap();
    let origin = gennie_presence::delegation::origin(&backend.state.db, conversation)
        .unwrap()
        .unwrap();
    let source_name = if item_title.is_some() {
        "Recordatorios de iCloud"
    } else {
        "Fuente ficticia"
    };
    let (condition, share, observation) = if let Some(title) = item_title {
        (
            serde_json::json!({"kind":"relevant_item","subject_field":"title","watch_fields":["title","notes"],"criteria":criteria}),
            serde_json::json!(["title", "notes"]),
            serde_json::json!({"fields":{"title":title,"notes":body},"trigger":"appeared"}),
        )
    } else {
        (
            serde_json::json!({"kind":"important_message","body_field":"body","criteria":criteria}),
            serde_json::json!(["body"]),
            serde_json::json!({"body":body}),
        )
    };
    let document = serde_json::from_value(serde_json::json!({
        "title":"Novedades de prueba","description":"Revisar los mensajes","kind":"goal",
        "priority":"normal","status":"active","timezone":"America/Bogota","preparation":{"interval_minutes":1,"rationale":"Revisión controlada"},
        "method":{"plugin_id":"fixture","functions":["read"]},
        "authorization":{"scope":"Lista ficticia","allowed_routes":["http"]},
        "monitoring":{"version":"v1","source":{"name":source_name,"scope":"Lista ficticia","identity_field":"id","arguments":{}},
            "conditions":[condition],
            "options":["record","notify_template","escalate"],"destination":"chat","share_with_guide":share}
    })).unwrap();
    let assignment = backend
        .assignments
        .create("fixture-monitoring", document)
        .unwrap();
    let destination = gennie_assignments::execution::notices::Delivery {
        conversation_id: conversation,
        bot_id: origin.bot_id,
        epoch: origin.epoch,
        provider_thread: origin.provider_thread,
    };
    let policy = serde_json::json!({"assignment":{"id":assignment.id,"instance_id":assignment.instance_id,
        "revision":assignment.revision,"document":assignment.document},"trigger":"preparation",
        "calendar":{"kind":"interval","anchor":1793278800,"seconds":60},
        "target":{"kind":"web","plugin_id":"fixture","function":"read","revision":1},"arguments":{},
        "route":"http","misfire":"skip_missed","max_lateness_minutes":5,"delivery":destination});
    backend.state.db.with_connection(|c| {
        let tx = c.transaction()?;
        tx.execute("INSERT INTO assignment_execution_policies(id,assignment_id,instance_id,trigger,revision,enabled,state)
            VALUES('monitoring-policy',?1,?2,'preparation',1,1,'active')",gennie_db::params![assignment.id,assignment.instance_id])?;
        tx.execute("INSERT INTO assignment_execution_versions(policy_id,revision,document) VALUES('monitoring-policy',1,?1)",[policy.to_string()])?;
        tx.execute("INSERT INTO assignment_execution_runs(id,policy_id,policy_revision,scheduled_at,state,code)
            VALUES(1,'monitoring-policy',1,'2026-10-29T13:00:00Z','succeeded','observation_recorded')",[])?;
        tx.execute("INSERT INTO assignment_monitoring_events(id,policy_id,run_id,instance_id,observation_key,condition_index,identity_key,kind)
            VALUES(1,'monitoring-policy',1,?1,'fixture-observation',0,'fixture-message','semantic')",[&assignment.instance_id])?;
        tx.execute("INSERT INTO assignment_monitoring_work(event_id,stage,state,context)
            VALUES(1,'evaluation','pending',?1)",[observation.to_string()])?;
        tx.execute("UPDATE modules SET active=1 WHERE name IN ('assignments','llm','proactivity')",[])?;
        tx.commit()?;
        Ok(())
    }).unwrap();
    backend.close().unwrap();
    conversation
}

#[test]
fn monitoring_queue_uses_the_composed_guide_and_records_when_it_is_unavailable() {
    let fixture = Fixture::new();
    seed_composed_monitoring(
        &fixture,
        false,
        "Revisar mensajes urgentes",
        "mensaje ficticio",
        None,
    );
    let mut backend = fixture.open();
    let control = backend.execution_control.as_ref().unwrap();
    let start = std::time::Instant::now();
    loop {
        let details = control
            .request(serde_json::json!({"action":"run_details","run_id":1}))
            .unwrap();
        let event = &details["monitoring_events"][0];
        if event["evaluation"] == "done" {
            assert_eq!(event["evaluation_receipt"], "guide_unavailable");
            assert!(event["delivery"].is_null());
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "El worker no confirmó la novedad"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    backend
        .state
        .db
        .with_connection(|c| {
            assert!(c.query_row(
                "SELECT (SELECT count(*) FROM llm_execution_notices)=0 AND
            (SELECT count(*) FROM assignment_monitoring_work WHERE context IS NOT NULL)=0",
                [],
                |r| r.get::<_, bool>(0)
            )?);
            Ok(())
        })
        .unwrap();
    backend.close().unwrap();
}

#[test]
#[ignore = "Usa dos turnos aislados de Codex con datos ficticios y Telegram desactivado"]
fn real_deadline_reaches_the_origin_as_a_contextual_message() {
    let fixture = Fixture::new();
    let tasks = ["Renovar el permiso", "Preparar la mochila"];
    let origin =
        seed_composed_monitoring(&fixture, false, "Ayudar con pendientes", "", Some(tasks[0]));
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        let tx = c.transaction()?;
        let deadline = serde_json::json!({"kind":"deadline","due_at_field":"due_at",
            "status_field":"status","pending_value":"pending"});
        tx.execute("UPDATE assignment_execution_versions SET document=json_set(document,
            '$.assignment.document.monitoring.conditions[#]',json(?1),
            '$.assignment.document.monitoring.share_with_guide[#]','due_at',
            '$.assignment.document.monitoring.template_style','question')",
            [deadline.to_string()])?;
        tx.execute("UPDATE assignments SET document=(SELECT json_extract(document,'$.assignment.document')
            FROM assignment_execution_versions WHERE policy_id='monitoring-policy')", [])?;
        tx.execute("DELETE FROM assignment_monitoring_work", [])?;
        tx.execute("DELETE FROM assignment_monitoring_events", [])?;
        tx.execute("UPDATE modules SET active=1 WHERE name='plugins'", [])?;
        for task in tasks {
            tx.execute("INSERT INTO assignment_monitoring_deadlines(
                policy_id,policy_revision,assignment_revision,stream,identity_key,condition_index,
                source_run_id,due_at,observed_at,valid_until,active,subject,due_on,subject_field)
                SELECT id,revision,1,'read',?1,1,1,'2026-10-30T05:00:00Z',
                  strftime('%Y-%m-%dT%H:%M:%fZ','now','-1 second'),strftime('%Y-%m-%dT%H:%M:%fZ','now','+5 minutes'),
                  1,?1,'2026-10-29','title' FROM assignment_execution_policies", [task])?;
        }
        tx.commit()?;
        Ok(())
    }).unwrap();
    db.close().unwrap();

    let mut backend = fixture.open();
    let start = std::time::Instant::now();
    let receipts = loop {
        let rows = backend.state.db.with_connection(|c| {
            let mut query = c.prepare("SELECT a.state,l.state,l.rendered_text,l.failure_code,l.render_attempted_at IS NOT NULL,
                l.guide_attempted_at IS NOT NULL
                FROM assignment_monitoring_notices a JOIN llm_execution_notices l USING(event_key)
                WHERE a.state IN ('delivered','discarded') ORDER BY event_key")?;
            Ok(query.query_map([], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,
                r.get::<_,Option<String>>(2)?,r.get::<_,Option<String>>(3)?,r.get::<_,bool>(4)?,r.get::<_,bool>(5)?)))?
                .collect::<std::result::Result<Vec<_>,_>>()?)
        }).unwrap();
        if rows.len() == tasks.len() {
            break rows;
        }
        assert!(
            start.elapsed() < Duration::from_secs(90),
            "El aviso no se confirmó"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    let wording: Vec<String> = receipts
        .into_iter()
        .map(|receipt| {
            assert_eq!(
                (&*receipt.0, &*receipt.1, receipt.3, receipt.4, receipt.5),
                ("delivered", "delivered", None, true, false)
            );
            let text = receipt.2.unwrap();
            println!("Aviso ficticio: {text}");
            assert!(text.to_lowercase().contains("recordatorios de icloud"));
            text
        })
        .collect();
    for subject in ["el permiso", "la mochila"] {
        assert_eq!(
            wording
                .iter()
                .filter(|text| text.to_lowercase().contains(subject))
                .count(),
            1
        );
    }
    let question = |index: usize| {
        wording[index]
            .split_once('¿')
            .unwrap()
            .1
            .split_once('?')
            .unwrap()
            .0
    };
    assert_ne!(question(0), question(1));
    let opening = |index: usize| {
        wording[index]
            .split_whitespace()
            .take(3)
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    assert_ne!(opening(0), opening(1));
    let question_position = |index: usize| {
        let text = wording[index].trim();
        (text.starts_with('¿'), text.ends_with('?'))
    };
    assert_ne!(question_position(0), question_position(1));
    let page = chat_page(&backend.state.db, None).unwrap();
    assert_eq!(
        page.messages
            .iter()
            .filter(|m| m.conversation_id == origin.to_string()
                && wording.contains(&m.message.text)
                && m.execution.as_ref().is_some_and(|e| e
                    .novelty
                    .as_ref()
                    .is_some_and(|n| n.kind == "deadline" && n.asked)))
            .count(),
        tasks.len()
    );
    backend.close().unwrap();
}

#[test]
#[ignore = "Consume una decisión y hasta un turno aislado de Codex con contenido ficticio y base temporal"]
fn real_guide_escalation_delivers_via_codex_with_separate_usage() {
    let fixture = Fixture::new();
    let opportunity = std::env::var("GENNIE_PROBE_DECISIONS_ITEM").as_deref() == Ok("1");
    let (criteria, body, item_title) = if opportunity {
        (
            "Ofrece ayuda cuando la tarea ficticia sea una búsqueda y falte un criterio que permita empezarla.",
            "",
            Some("Encontrar un grupo de estudio en Discord"),
        )
    } else {
        (
            "Escala al bot únicamente las incidencias ficticias abiertas que pidan interpretar a quién corresponde una acción.",
            "El respaldo ficticio del ensayo se detuvo. Hay dos equipos posibles. ¿Puedes interpretar a quién corresponde atenderlo?",
            None,
        )
    };
    let origin = seed_composed_monitoring(&fixture, true, criteria, body, item_title);
    let env = std::env::var("GENNIE_PROBE_DECISIONS_ENV").unwrap();
    let secrets = gennie_config::Secrets::load(std::path::Path::new(&env)).unwrap();
    assert!(if opportunity {
        secrets.openai_api_key.is_some()
    } else {
        secrets.openrouter_api_key.is_some()
    });
    let helper = std::env::current_exe().unwrap();
    let mut backend = Backend::open_config_with_secrets(
        fixture.config.clone(),
        helper.to_str().unwrap(),
        secrets,
        true,
    )
    .unwrap();
    let start = std::time::Instant::now();
    let (activity, notice_state) = loop {
        let control = backend.execution_control.as_ref().unwrap();
        let details = control
            .request(serde_json::json!({"action":"run_details","run_id":1}))
            .unwrap();
        let state = backend.state.db.with_connection(|db| {
            let mut query = db.prepare("SELECT state,failure_code FROM llm_execution_notices WHERE event_key='assignment-escalation:1'")?;
            Ok(query.query_map([], |r| Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?)))?.next().transpose()?)
        }).unwrap();
        if let Some((state, failure)) = state
            && matches!(state.as_str(), "delivered" | "discarded")
        {
            break (details, (state, failure));
        }
        let event = &details["monitoring_events"][0];
        assert!(
            event["evaluation"] != "done" || event["evaluation_receipt"] == "escalate",
            "El Guía no escaló la novedad ficticia: {}",
            event["evaluation_receipt"]
        );
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "La sonda superó su plazo"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    println!(
        "Estado de entrega: {notice_state:?}; uso: {}",
        activity["monitoring_usage"]
    );
    assert_eq!(notice_state, ("delivered".into(), None));
    assert_eq!(activity["monitoring_usage"]["guide"]["calls"], 1);
    assert_eq!(activity["monitoring_usage"]["guide"]["decisions"], 1);
    assert_eq!(activity["monitoring_usage"]["llm"]["calls"], 1);
    let page = chat_page(&backend.state.db, None).unwrap();
    let messages = page
        .messages
        .iter()
        .filter(|message| message.execution.is_some())
        .collect::<Vec<_>>();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].conversation_id, origin.to_string());
    if opportunity {
        let text = &messages[0].message.text;
        assert_eq!(
            text.to_lowercase()
                .matches("recordatorios de icloud")
                .count(),
            1
        );
        let (_, question) = text
            .split_once('¿')
            .expect("La ayuda debe preguntar por un dato concreto");
        assert_eq!(text.matches('?').count(), 1);
        assert!(
            ["tema", "materia", "asignatura", "área", "curso"]
                .iter()
                .any(|term| question.to_lowercase().contains(term)),
            "Pregunta de la sonda: {question}"
        );
        println!("Ejemplo ficticio redactado: {text}");
    }
    assert!(
        messages[0]
            .execution
            .as_ref()
            .and_then(|execution| execution.novelty.as_ref())
            .is_some_and(|novelty| novelty.id == 1)
    );
    backend.close().unwrap();
    let mut reopened = fixture.open();
    let page = chat_page(&reopened.state.db, None).unwrap();
    assert_eq!(
        page.messages
            .iter()
            .filter(|message| message.execution.is_some())
            .count(),
        1
    );
    reopened.close().unwrap();
}

#[test]
fn unavailable_contextual_guide_records_the_result_and_exposes_human_status_without_models() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    let origin_id = append_conversation(&backend, "contextual-origin", "Seguimiento autorizado")
        .parse::<i64>()
        .unwrap();
    let origin = gennie_presence::delegation::origin(&backend.state.db, origin_id)
        .unwrap()
        .unwrap();
    let active = append_conversation(&backend, "contextual-other", "OTHER_PRIVATE_CONTEXT");
    let document:gennie_assignments::Document=serde_json::from_value(serde_json::json!({"title":"Revisar cambios","description":"Consultar novedades de prueba","kind":"goal","priority":"normal","status":"active","timezone":"America/Bogota","preparation":{"interval_minutes":30,"rationale":"Agrupar novedades"},"follow_up":{"scope":"Fuente de prueba","signals":[],"decision_guidance":"Evitar avisos repetidos","recontact_interval_minutes":70},"method":{"plugin_id":"fixture","functions":["read"]},"authorization":{"scope":"Solo lectura ficticia","allowed_routes":["http"]}})).unwrap();
    let assignment = backend
        .assignments
        .create("contextual-fixture", document)
        .unwrap();
    let destination = gennie_assignments::execution::notices::Delivery {
        conversation_id: origin_id,
        bot_id: origin.bot_id,
        epoch: origin.epoch,
        provider_thread: origin.provider_thread,
    };
    let policy = serde_json::json!({"contextual_notice":true,"assignment":{"id":assignment.id,"instance_id":assignment.instance_id,"revision":assignment.revision,"document":assignment.document},"trigger":"preparation","calendar":{"kind":"interval","anchor":1793278800,"seconds":1800},"target":{"kind":"web","plugin_id":"fixture","function":"read","revision":1},"arguments":{},"route":"http","misfire":"skip_missed","max_lateness_minutes":5,"delivery":destination});
    let notice = gennie_assignments::execution::notices::Notice {
        template: None,
        event_key: "assignment-execution:1".into(),
        destination,
        assignment_id: assignment.id,
        instance_id: assignment.instance_id.clone(),
        policy_id: "contextual-policy".into(),
        policy_revision: 1,
        run_id: 1,
        title: "Revisar cambios".into(),
        scheduled_at: "2026-10-29T13:00:00Z".into(),
        state: "succeeded".into(),
        code: "reported_success".into(),
        observation: Some("Observación ficticia".into()),
        observation_truncated: false,
        guidance: Some(gennie_assignments::execution::notices::Guidance {
            use_remote_guide: true,
            objective: "Consultar novedades de prueba".into(),
            scope: "Fuente de prueba".into(),
            signals: vec![],
            decision_guidance: "Evitar avisos repetidos".into(),
            recontact_interval_minutes: Some(70),
        }),
    };
    backend.state.db.with_connection(|c|{let tx=c.transaction()?;
        tx.execute("INSERT INTO assignment_execution_policies(id,assignment_id,instance_id,trigger,revision,enabled,state) VALUES('contextual-policy',?1,?2,'preparation',1,0,'paused')",gennie_db::params![assignment.id,assignment.instance_id])?;
        tx.execute("INSERT INTO assignment_execution_versions(policy_id,revision,document) VALUES('contextual-policy',1,?1)",[policy.to_string()])?;
        tx.execute("INSERT INTO assignment_execution_runs(id,policy_id,policy_revision,scheduled_at,state,code,output) VALUES(1,'contextual-policy',1,'2026-10-29T13:00:00Z','succeeded','reported_success','{\"value\":\"fixture\"}')",[])?;
        tx.execute("INSERT INTO assignment_execution_notices(run_id,document) VALUES(1,?1)",[serde_json::to_string(&notice)?])?;
        tx.execute("UPDATE modules SET active=1 WHERE name IN ('assignments','llm')",[])?;tx.commit()?;Ok(())
    }).unwrap();
    backend.close().unwrap();
    let mut backend = fixture.open();
    let control = backend.execution_control.clone().unwrap();
    let mut ready = false;
    for _ in 0..100 {
        let status = control
            .request(serde_json::json!({"action":"run_details","run_id":1}))
            .unwrap();
        ready = status["notification"]["action"] == "record";
        if ready {
            assert_eq!(status["notification"]["guide_state"], "unavailable");
            assert!(status["notification"]["bot_revision"].is_null());
            assert!(status["notification"]["bot_duration_ms"].is_null());
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(ready);
    assert_eq!(
        history::active_conversation(&backend.state.db)
            .unwrap()
            .unwrap()
            .to_string(),
        active
    );
    backend
        .state
        .db
        .with_connection(|c| {
            let interval: u32 = c.query_row(
                "SELECT json_extract(document,'$.guidance.recontact_interval_minutes')
                 FROM llm_execution_notices WHERE event_key='assignment-execution:1'",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(interval, 70);
            for table in [
                "presence_execution_messages",
                "codex_conversation",
                "plugin_build_jobs",
                "plugin_mcp_attempts",
            ] {
                assert_eq!(
                    c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                        .get::<_, i64>(0))?,
                    0
                );
            }
            assert_eq!(
                c.query_row(
                    "SELECT count(*) FROM assignment_execution_notices WHERE state='accepted'",
                    [],
                    |r| r.get::<_, i64>(0)
                )?,
                1
            );
            Ok(())
        })
        .unwrap();
    backend.close().unwrap();
    let mut reopened = fixture.open();
    let status = reopened
        .execution_control
        .as_ref()
        .unwrap()
        .request(serde_json::json!({"action":"run_details","run_id":1}))
        .unwrap();
    assert_eq!(status["notification"]["action"], "record");
    assert_eq!(status["state"], "succeeded");
    reopened.close().unwrap();
}

#[test]
fn employee_migration_merges_profile_and_keeps_history_after_reopen() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    let presence = PresenceModule::default();
    let llm = gennie_llm::LlmModule::default();
    db.migrate("presence", presence.migrations()).unwrap();
    db.migrate("llm", &llm.migrations()[..16]).unwrap();
    db.with_connection(|c| {
        c.execute_batch("UPDATE presence_assistants SET name='Mi empleado', avatar_png=X'010203', avatar_revision=7 WHERE id='gennie';
            UPDATE llm_architects SET model='modelo-guardado',revision=8 WHERE id='gennie';
            INSERT INTO presence_conversations(id,title) VALUES(22,'Sesión histórica');
            INSERT INTO presence_history(id,conversation_id,speaker,text) VALUES(91,22,'user','Mensaje histórico');")?;
        Ok(())
    }).unwrap();
    db.close().unwrap();

    let mut backend = fixture.open();
    let profile = gennie_employees::load(&backend.state.db, gennie_employees::Role::Bot).unwrap();
    assert_eq!(
        (
            profile.name.as_str(),
            profile.model.as_str(),
            profile.revision
        ),
        ("Mi empleado", "modelo-guardado", 8)
    );
    assert_eq!(
        gennie_employees::avatar::load(&backend.state.db, "gennie", 7).unwrap(),
        [1, 2, 3]
    );
    let page = assistants::page(&backend.state.db, "gennie", None, 60, 24_000).unwrap();
    assert_eq!(page.messages[0].id, 91);
    backend
        .state
        .db
        .with_connection(|c| {
            assert!(
                c.prepare("PRAGMA foreign_key_check")?
                    .query([])?
                    .next()?
                    .is_none()
            );
            let columns: i64 = c.query_row(
                "SELECT count(*) FROM pragma_table_info('presence_history_scopes')",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(columns, 1);
            Ok(())
        })
        .unwrap();
    backend.close().unwrap();
    let mut reopened = fixture.open();
    assert_eq!(
        gennie_employees::load(&reopened.state.db, gennie_employees::Role::Bot).unwrap(),
        profile
    );
    reopened.close().unwrap();
}

#[test]
fn boss_queues_one_job_per_authorized_assignment_source_and_revision() {
    use serde_json::json;
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute(
            "UPDATE modules SET active=1 WHERE name IN ('plugins','llm','browser')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    // La ruta histórica de la fixture permite comprobar la cola sin iniciar Codex.
    let mut backend = fixture.open();
    prevent_delegation_inference(&backend.state.db);
    let chat: i64 = append_conversation(&backend, "assignment-origin", "Preparar")
        .parse()
        .unwrap();
    let origin = gennie_presence::delegation::origin(&backend.state.db, chat)
        .unwrap()
        .unwrap();
    let mut profile = gennie_employees::load_by_id(&backend.state.db, "ca2web_boss").unwrap();
    assert_eq!(profile.name, "Ca2Web Boss");
    assert!(profile.enabled);
    profile.enabled = false;
    profile = gennie_employees::save(&backend.state.db, &profile).unwrap();
    let doc = serde_json::from_value(json!({
        "title":"Consultar recordatorios","description":"Listar y buscar recordatorios",
        "kind":"goal","priority":"normal","status":"active","timezone":"America/Bogota",
        "applications":[{"name":"Recordatorios","kind":"web","url":"https://example.test/recordatorios"}],
        "authorization":{"scope":"Solo lectura","allowed_routes":["web"]},
    })).unwrap();
    let record = backend.assignments.create("boss-test", doc).unwrap();
    assert_eq!(
        super::boss_assignment_source(&record, 0).unwrap().origin,
        "https://example.test"
    );
    let mut timed = record.clone();
    timed.document.monitoring=Some(serde_json::from_value(json!({
        "version":"v1","source":{"name":"Tablero","scope":"Lectura","identity_field":"id","arguments":{}},
        "conditions":[{"kind":"deadline","due_at_field":"fecha","status_field":"estado","pending_value":"abierta"}],
        "options":["record"],"destination":"activity","share_with_guide":[]
    })).unwrap());
    let objective = super::boss_assignment_source(&timed, 0).unwrap().objective;
    assert!(objective.contains("estado debe valer exactamente \"abierta\""));
    assert!(objective.contains("{\"date\":\"AAAA-MM-DD\"}"));
    assert!(objective.contains("America/Bogota"));
    let records = backend.assignments.clone();
    backend
        .plugins
        .configure_boss_assignments(Arc::new(move |source| {
            let current = records.get(source.assignment_id)?;
            if source.revision != current.revision {
                return Err("Revisión anterior".into());
            }
            Ok(())
        }))
        .unwrap();
    assert!(super::prepare_boss_assignment(&backend.plugins, &record, Some(&origin)).is_err());

    profile.enabled = true;
    gennie_employees::save(&backend.state.db, &profile).unwrap();
    let first = super::prepare_boss_assignment(&backend.plugins, &record, Some(&origin)).unwrap();
    let repeated =
        super::prepare_boss_assignment(&backend.plugins, &record, Some(&origin)).unwrap();
    assert_eq!(first, repeated);
    assert_eq!(first["jobs"][0]["status"], "queued");
    assert_eq!(first["jobs"][0]["assignment_id"], record.id);
    assert_eq!(first["execution_enabled"], false);

    let mut changed = record.document.clone();
    changed.authorization = None;
    let changed = backend
        .assignments
        .update(record.id, record.revision, changed)
        .unwrap();
    assert!(super::prepare_boss_assignment(&backend.plugins, &changed, Some(&origin)).is_err());
    append_conversation(&backend, "assignment-other", "Otro chat");
    backend.close().unwrap();
    let helper = std::env::current_exe().unwrap();
    let mut current = Backend::open_backend(
        fixture.config.clone(),
        helper.to_str().unwrap(),
        gennie_config::Secrets::default(),
        false,
        false,
    )
    .unwrap();
    let job = first["jobs"][0]["job_id"].as_i64().unwrap();
    for _ in 0..100 {
        if current.plugins.boss_job(job).unwrap()["status"] == "blocked" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(current.plugins.boss_job(job).unwrap()["status"], "blocked");
    assert_eq!(
        current
            .plugins
            .request(json!({"action":"script_list"}))
            .unwrap()["scripts"],
        json!([])
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let notices=current.state.db.with_connection(|c| Ok(c.query_row(
            "SELECT count(*),max(h.conversation_id),max(h.text) FROM presence_delegation_messages d JOIN presence_history h ON h.id=d.message_id WHERE d.source_id='ca2web_boss' AND d.job_id=?1 AND h.speaker='assistant'",
            [job],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<i64>>(1)?,r.get::<_,Option<String>>(2)?)))?)).unwrap();
        if notices.0 > 0 {
            assert_eq!((notices.0, notices.1), (1, Some(chat)));
            let message = notices.2.unwrap();
            assert!(
                message.contains("me impidió terminar")
                    && !message.contains("Trabajo")
                    && !message.contains("example.test")
            );
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "El Boss terminó sin avisar al asistente"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    current.close().unwrap();
}

#[test]
fn employee_trace_request_reads_live_events_for_the_selected_profile() {
    use gennie_employees::traces::Status;
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    let trace = backend
        .employee_traces
        .start("ca2web", "Construcción de plugin");
    trace.event("Navegador", "browser_read · inició");
    backend.tick();
    assert_eq!(backend.snapshot.running_employee_ids, ["ca2web"]);

    let fetch = |backend: &mut Backend, id: &str| {
        let request = serde_json::json!({"action":"traces","id":id}).to_string();
        let body = backend.employee_request(&request).unwrap();
        serde_json::from_str::<serde_json::Value>(&body).unwrap()
    };
    let live = fetch(&mut backend, "ca2web");
    assert_eq!(live["runs"][0]["status"], "running");
    assert_eq!(
        live["runs"][0]["events"][0]["message"],
        "browser_read · inició"
    );
    assert_eq!(fetch(&mut backend, "gennie")["runs"], serde_json::json!([]));

    trace.finish(Status::Completed, "Plugin guardado");
    backend.tick();
    assert!(backend.snapshot.running_employee_ids.is_empty());
    let completed = fetch(&mut backend, "ca2web");
    assert_eq!(completed["runs"][0]["id"], live["runs"][0]["id"]);
    assert_eq!(completed["runs"][0]["status"], "completed");
    assert_eq!(
        completed["runs"][0]["events"][1]["message"],
        "Plugin guardado"
    );
    backend.close().unwrap();
}

#[test]
fn current_catalogue_retires_the_legacy_builder_and_disallows_web_recipes() {
    use serde_json::json;
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute("UPDATE modules SET active=1 WHERE name='plugins'", [])?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    let mut legacy = fixture.open();
    assert!(gennie_employees::load(&legacy.state.db, gennie_employees::Role::Helper).is_ok());
    legacy.state.db.with_connection(|c| {
        c.execute(
            "INSERT INTO plugin_build_jobs (request_key,plugin_id,origin,objective,trigger_conversation_id,
                 base_revision,state,max_attempts,max_seconds,summary)
             VALUES ('retired','fixture','https://example.test','Prueba',1,0,'cancelled',8,600,'Prueba')", [],
        )?;
        Ok(())
    }).unwrap();
    legacy.close().unwrap();

    let helper = std::env::current_exe().unwrap();
    let mut current = Backend::open_backend(
        fixture.config.clone(),
        helper.to_str().unwrap(),
        gennie_config::Secrets::default(),
        false,
        false,
    )
    .unwrap();
    assert!(gennie_employees::load(&current.state.db, gennie_employees::Role::Helper).is_err());
    assert!(gennie_employees::load_by_id(&current.state.db, "ca2web").is_ok());
    assert!(current.plugins.jobs().unwrap().is_empty());
    assert_eq!(
        current.plugins.request(json!({"action":"list"})).unwrap(),
        json!({"mcp_sources":[]})
    );
    assert!(
        current
            .plugins
            .request(json!({"action":"script_list"}))
            .is_ok()
    );
    for action in ["build", "save", "import", "run"] {
        assert!(
            current
                .plugins
                .request(json!({"action":action}))
                .unwrap_err()
                .to_string()
                .contains("catálogo web antiguo")
        );
    }
    current.close().unwrap();
}

#[test]
fn script_run_rejects_invalid_parameters_before_reserving_or_executing() {
    use serde_json::json;
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute("UPDATE modules SET active=1 WHERE name='plugins'", [])?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    let mut backend = fixture.open();
    let saved = backend
        .plugins
        .request(json!({
            "action":"script_save","expected_revision":0,"bundle":{
                "format":"lab-js-v1","id":"typed","name":"Prueba","description":"Prueba",
                "origin":"https://example.test",
                "functions":[{"name":"consultar","description":"Entrada tipada","parameters":{
                    "uppercase":{"type":"boolean","required":false},
                    "limit":{"type":"integer","minimum":1,"maximum":3}
                },"source":"return {changed: Boolean(args.uppercase)};"}]
            }
        }))
        .unwrap();
    let run = |args| {
        backend.plugins.request(json!({
            "action":"script_run","id":"typed","key":saved["key"],"expected_revision":1,
            "function":"consultar","arguments":args
        }))
    };
    for args in [
        json!({"limit":2,"uppercase":"false"}),
        json!({"limit":2,"uppercase":null}),
        json!({"limit":2,"uppercase":1}),
        json!({"limit":2,"uppercase":[]}),
        json!({"limit":2,"uppercase":{}}),
        json!({"limit":2,"upper":true}),
        json!({}),
        json!({"limit":0}),
        json!({"limit":1.5}),
        json!({"limit":4}),
    ] {
        assert!(run(args.clone()).is_err(), "Se aceptó {args}");
    }
    let detail = backend
        .plugins
        .request(json!({"action":"script_get","id":"typed"}))
        .unwrap();
    assert_eq!(detail["history"], json!([]));
    if std::process::Command::new("deno")
        .arg("--version")
        .output()
        .is_ok_and(|p| p.status.success())
    {
        for args in [json!({"limit":1}), json!({"limit":3,"uppercase":false})] {
            assert_eq!(run(args).unwrap()["data"]["changed"], false);
        }
    }
    backend.close().unwrap();
}

#[test]
fn script_plugins_keep_the_saved_javascript_after_reopening() {
    use serde_json::json;
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute("UPDATE modules SET active=1 WHERE name='plugins'", [])?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    let mut backend = fixture.open();
    let mut builder = gennie_employees::load_by_id(&backend.state.db, "ca2web").unwrap();
    builder.enabled = false;
    gennie_employees::save(&backend.state.db, &builder).unwrap();
    let bundle = json!({
        "format":"lab-js-v1", "id":"fixture", "name":"Script de prueba", "origin":"https://example.test",
        "description":"Prueba local",
        "functions":[{"name":"consultar","description":"Devuelve el valor recibido","parameters":{},
                      "source":"return {value: args.value + 1};"}],
    });
    assert_eq!(
        backend
            .plugins
            .request(json!({"action":"script_list"}))
            .unwrap()["can_generate"],
        false
    );
    assert!(
        backend
            .plugins
            .request(json!({"action":"script_generate","id":"otro","objective":"Prueba ficticia"}))
            .is_err()
    );
    let save = json!({"action":"script_save","expected_revision":0,"bundle":bundle});
    assert_eq!(
        backend.plugins.request(save.clone()).unwrap()["revision"],
        1
    );
    assert!(backend.plugins.request(save).is_err());
    backend.close().unwrap();

    let mut backend = fixture.open();
    let detail = backend
        .plugins
        .request(json!({"action":"script_get","id":"fixture"}))
        .unwrap();
    assert_eq!(detail["bundle"], bundle);
    assert_eq!(
        backend
            .plugins
            .request(json!({"action":"script_list"}))
            .unwrap()["scripts"][0]["function_count"],
        1
    );
    let run = json!({
        "action":"script_run","id":"fixture","key":detail["key"],"expected_revision":1,"function":"consultar","arguments":{"value":41}
    });
    let mut stale = run.clone();
    stale["key"] = json!(999);
    assert!(backend.plugins.request(stale).is_err());
    if std::process::Command::new("deno")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
    {
        let result = backend.plugins.request(run).unwrap();
        assert_eq!(result["status"], "ok", "{result}");
        assert_eq!(result["data"], json!({"value":42}));
        let history = backend
            .plugins
            .request(json!({"action":"script_get","id":"fixture"}))
            .unwrap();
        assert_eq!(history["history"][0]["revision"], 1);
        assert_eq!(history["history"][0]["status"], "ok");
    }
    backend.close().unwrap();
}

#[test]
fn saving_a_web_assignment_without_plugins_keeps_the_method_optional() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute("UPDATE modules SET active=1 WHERE name='assignments'", [])?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    let mut backend = fixture.open();
    let document = serde_json::json!({
        "title":"Revisar estado","description":"Consultar novedades","kind":"goal",
        "priority":"normal","status":"active","timezone":"America/Bogota",
        "applications":[{"name":"Ejemplo","kind":"web","url":"https://example.invalid"}]
    });
    backend
        .apply(Operation::SaveAssignment(
            None,
            None,
            "web-sin-plugin".into(),
            document.to_string(),
        ))
        .unwrap();
    backend.refresh().unwrap();
    assert_eq!(backend.snapshot.assignments.len(), 1);
    let assignment = &backend.snapshot.assignments[0];
    assert!(
        serde_json::from_str::<serde_json::Value>(&assignment.document).unwrap()["method"]
            .is_null()
    );
    backend
        .state
        .db
        .with_connection(|c| {
            assert_eq!(
                c.query_row("SELECT count(*) FROM plugin_build_jobs", [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
            Ok(())
        })
        .unwrap();
    backend.close().unwrap();
}

#[test]
fn web_startup_skips_host_microphone_with_audio_integrations_enabled() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute(
            "UPDATE modules SET active=1 WHERE name IN ('transcription','live')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();

    let mut backend = Backend::open_config_with_secrets(
        fixture.config.clone(),
        std::env::current_exe().unwrap().to_str().unwrap(),
        gennie_config::Secrets::default(),
        false,
    )
    .unwrap();
    assert!(backend.dictation.is_none());
    assert!(backend.apply(Operation::Authorize).is_err());
    let general = backend.snapshot.general.as_ref().unwrap();
    assert!(general.integrations["transcription"]);
    assert!(general.integrations["live"]);
    assert!(
        backend
            .live
            .start(false, None, None, || panic!("Se intentó abrir audio local"))
            .is_err()
    );
    backend.close().unwrap();
}

#[test]
fn general_settings_persist_modes_and_integration_activation_on_restart() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    let mut general = backend.snapshot.general.clone().unwrap();
    general.modes.live = gennie_configs::LiveMode::Local;
    general.integrations.insert("assignments".into(), true);
    backend.apply(Operation::General(general)).unwrap();
    assert!(!backend.snapshot.live_local);
    assert!(!backend.snapshot.assignments_enabled);
    backend.close().unwrap();

    let mut backend = fixture.open();
    assert!(backend.snapshot.live_local);
    assert!(backend.snapshot.assignments_enabled);
    assert!(!backend.snapshot.live_available);
    backend.close().unwrap();
}
