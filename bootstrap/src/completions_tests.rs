use super::*;
use gennie_assignments::execution::{Runtime, Target, notices::Delivery};
use gennie_core::AppModule;
use std::sync::atomic::AtomicUsize;

struct Executor {
    origin: Origin,
    effects: AtomicUsize,
}
impl Runtime for Executor {
    fn prepare(&self, target: &Target, args: &Value) -> Result<gennie_assignments::Route> {
        assert_eq!(target.plugin_id(), "test_plugin");
        assert_eq!(target.function(), "read");
        assert_eq!(args, &json!({}));
        Ok(gennie_assignments::Route::Web)
    }
    fn execute(&self, _: &Target, _: &Value) -> Result<Value> {
        self.effects.fetch_add(1, Ordering::SeqCst);
        Err("No debe ejecutar ahora".into())
    }
    fn notice_origin(&self, conversation: Option<i64>) -> Result<Delivery> {
        assert_eq!(conversation, Some(self.origin.conversation_id));
        Ok(Delivery {
            conversation_id: self.origin.conversation_id,
            bot_id: self.origin.bot_id.clone(),
            epoch: self.origin.epoch,
            provider_thread: self.origin.provider_thread.clone(),
        })
    }
}

struct Fixture {
    db: Database,
    store: gennie_assignments::Store,
    record: gennie_assignments::Record,
    runtime: Arc<Executor>,
    path: std::path::PathBuf,
    runner: gennie_assignments::execution::Runner,
    update: Update,
}
fn fixture() -> Fixture {
    let db = Database::memory().unwrap();
    let presence = gennie_presence::PresenceModule::default();
    db.migrate("presence", presence.migrations()).unwrap();
    db.migrate("events", gennie_assignments::AssignmentsModule.migrations())
        .unwrap();
    let journal = presence.conversation_journal(db.clone());
    db.with_connection(|c| {
        journal.activate(c, "codex", "origin", None)?;
        Ok(())
    })
    .unwrap();
    let id = gennie_presence::history::conversation_for_thread(&db, "origin").unwrap();
    let origin = gennie_presence::delegation::origin(&db, id)
        .unwrap()
        .unwrap();
    let store = gennie_assignments::Store::new(db.clone());
    let record=store.create("requested",serde_json::from_value(json!({"title":"Informe solicitado","description":"Revisar novedades","kind":"recurring","priority":"normal","status":"active","timezone":"America/Bogota","recurrence":{"frequency":"daily","local_time":"08:00"},"authorization":{"scope":"Solo lectura de la fuente solicitada","allowed_routes":["web"]}})).unwrap()).unwrap();
    let runtime = Arc::new(Executor {
        origin: origin.clone(),
        effects: AtomicUsize::new(0),
    });
    let path = std::env::temp_dir().join(format!(
        "gennie-completion-test-{}-{}.lock",
        std::process::id(),
        record.instance_id
    ));
    let runner =
        gennie_assignments::execution::Runner::start(store.clone(), runtime.clone(), &path)
            .unwrap();
    let update = Update {
        event_key: "build:7:2".into(),
        delegation_id: "build:7".into(),
        request_id: "request".into(),
        origin,
        source_id: "plugin_builder".into(),
        job_id: 7,
        plugin_id: "test_plugin".into(),
        display_name: "Prueba".into(),
        objective: "Preparar el informe".into(),
        sequence: 2,
        state: gennie_llm::delegation::State::Completed,
        kind: gennie_llm::delegation::Kind::Status,
        detail: "Publicado y verificado".into(),
    };
    Fixture {
        db,
        store,
        record,
        runtime,
        path,
        runner,
        update,
    }
}

#[test]
fn completion_reuses_execution_controller_and_cannot_expand_scope_or_choose_another_origin() {
    let Fixture {
        db,
        store,
        record,
        runtime,
        path,
        mut runner,
        update,
    } = fixture();
    let plan=tools(db.clone(),store.clone(),Arc::new(||Ok(json!({"plugin":{"revision":1,"manifest":{"id":"test_plugin","functions":[{"name":"read","parameters":{}}]}}}))),runner.controller(),&update,&record).unwrap();
    let call = |name: &str, arguments: Value| {
        plan.registry.respond(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}})).unwrap()
    };
    assert_eq!(
        call("assignments_get", json!({"id":record.id+1}))["result"]["isError"],
        true
    );
    let mut changed = serde_json::to_value(&record.document).unwrap();
    changed["authorization"]["scope"] = json!("Más permisos");
    assert_eq!(
        call(
            "assignments_update",
            json!({"id":record.id,"expected_revision":record.revision,"document":changed})
        )["result"]["isError"],
        true
    );
    assert_eq!(store.get(record.id).unwrap().revision, record.revision);
    let mut document = serde_json::to_value(&record.document).unwrap();
    document["method"] = json!({"plugin_id":"test_plugin","functions":["read"]});
    let updated = call(
        "assignments_update",
        json!({"id":record.id,"expected_revision":record.revision,"document":document}),
    );
    assert_eq!(updated["result"]["isError"], false);
    let current = store.get(record.id).unwrap();
    let args = json!({"assignment":{"id":current.id,"instance_id":current.instance_id,"revision":current.revision},"expected_policy_revision":0,"target":{"kind":"web","plugin_id":"test_plugin","function":"read","revision":1},"arguments":{}});
    let mut forged = args.clone();
    forged["delivery"] = json!({"conversation_id":999});
    assert_eq!(
        call("assignments_execution_activate", forged)["result"]["isError"],
        true
    );
    let configured = call("assignments_execution_activate", args.clone());
    assert_eq!(configured["result"]["isError"], false, "{configured}");
    assert_eq!(
        call("assignments_execution_activate", args)["result"]["isError"],
        true,
        "No duplicar por revisión obsoleta"
    );
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
    let mut paused = current.document;
    paused.status = gennie_assignments::Status::Paused;
    store.update(current.id, current.revision, paused).unwrap();
    assert_eq!(
        call("assignments_get", json!({"id":record.id}))["result"]["isError"],
        true
    );
    runner.join().unwrap();
    drop(runner);
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_user_edit_while_completion_is_preparing_invalidates_its_scope() {
    let mut f = fixture();
    let plan = tools(
        f.db.clone(),
        f.store.clone(),
        Arc::new(|| unreachable!()),
        f.runner.controller(),
        &f.update,
        &f.record,
    )
    .unwrap();
    let mut document = f.record.document.clone();
    document.description = "El usuario cambió el objetivo".into();
    f.store
        .update(f.record.id, f.record.revision, document)
        .unwrap();
    let response=plan.registry.respond(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"assignments_get","arguments":{"id":f.record.id}}})).unwrap();
    assert_eq!(response["result"]["isError"], true);
    assert_eq!(f.runtime.effects.load(Ordering::SeqCst), 0);
    f.runner.join().unwrap();
    drop(f.runner);
    let _ = std::fs::remove_file(f.path);
}

#[test]
#[ignore = "Un turno Codex real, máximo 45 s; catálogo y ejecutor ficticios, sin Telegram ni cuentas personales"]
fn real_background_completion_binds_and_schedules_without_executing_the_function() {
    let mut f = fixture();
    let presence = gennie_presence::PresenceModule::default();
    let journal = presence.conversation_journal(f.db.clone());
    f.db.with_connection(|c| {
        journal.activate_channel(c, "telegram:completion-fixture", "origin")?;
        Ok(())
    })
    .unwrap();
    journal.append("codex","origin","user","Quiero el informe de novedades todos los días a las 08:00, hora de Bogotá. Dejalo activo cuando esté listo el plugin. No ejecutes la consulta ahora.").unwrap();
    let llm = gennie_llm::LlmModule::with_journal(journal);
    f.db.migrate("llm", llm.migrations()).unwrap();
    let mut profile =
        gennie_llm::architects::load(&f.db, gennie_llm::architects::Role::Bot).unwrap();
    profile.model = "gpt-6.2-sol".into();
    profile.effort = Some("medium".into());
    gennie_llm::architects::save(&f.db, &profile).unwrap();
    let helper = std::env::var_os("GENNIE_TEST_HELPER")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/debug/gennie")
        });
    let mut server = gennie_mcp::Server::start(gennie_mcp::Registry::default(), &helper).unwrap();
    llm.configure_tools(server.launch()).unwrap();
    let db = f.db.clone();
    let store = f.store.clone();
    let control = f.runner.controller();
    let record_id = f.record.id;
    let count = Arc::new(AtomicUsize::new(0));
    let calls = count.clone();
    llm.configure_completion(Arc::new(move |update,_| {
        calls.fetch_add(1,Ordering::SeqCst);let record=store.get(record_id)?;
        tools(db.clone(),store.clone(),Arc::new(||Ok(json!({"plugin":{"revision":1,"manifest":{"id":"test_plugin","name":"Lector ficticio","origin":"https://example.test","functions":[{"name":"read","description":"Devuelve el informe completo solicitado","parameters":{},"transport":"page","path":"/","selector":"main","result_type":"array"}]},"verified":{"read":{"revision":1,"status":"succeeded"}}}}))),control.clone(),update,&record).map(Some)
    })).unwrap();
    let state = gennie_core::AppState {
        config: Arc::new(gennie_config::Config {
            database_path: ":memory:".into(),
            db_busy_timeout_ms: 500,
        }),
        db: f.db.clone(),
        shutdown: Default::default(),
    };
    llm.start(&state).unwrap();
    llm.controller()
        .unwrap()
        .delegations()
        .accept(&f.update)
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(45);
    let mut output = Vec::new();
    while std::time::Instant::now() < deadline {
        output =
            gennie_presence::channels::notices(&f.db, "telegram:completion-fixture", 0).unwrap();
        if !output.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    llm.stop(&state).unwrap();
    server.stop().unwrap();
    let policies = f
        .runner
        .controller()
        .request(json!({"action":"list","assignment_id":f.record.id}))
        .unwrap();
    let saved = f.store.get(f.record.id).unwrap();
    let effects = f.runtime.effects.load(Ordering::SeqCst);
    f.runner.join().unwrap();
    drop(f.runner);
    let _ = std::fs::remove_file(f.path);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert_eq!(output.len(), 1, "No se obtuvo el cierre del trabajo");
    assert!(
        saved.document.method.is_some(),
        "No vinculó el método: {}",
        output[0].text
    );
    assert!(
        policies["policies"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["enabled"] == true),
        "No activó la política: {}",
        output[0].text
    );
    assert_eq!(effects, 0, "Configurar no debe ejecutar la consulta ahora");
}
