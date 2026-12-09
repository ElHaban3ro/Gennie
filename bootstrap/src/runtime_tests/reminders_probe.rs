use super::*;
use gennie_assignments::{Store, execution};
use serde_json::{Value, json};
use std::time::Instant;

struct NoBuilder;

impl gennie_plugins::BuildJournal for NoBuilder {
    fn origin(&self) -> Result<i64> {
        Err("La sonda no construye plugins".into())
    }

    fn exists(&self, _: i64) -> Result<bool> {
        Ok(false)
    }

    fn target(&self, _: i64) -> Result<gennie_llm::delegation::Origin> {
        Err("La sonda no construye plugins".into())
    }

    fn deliver(&self, _: &gennie_llm::delegation::Update) -> Result<()> {
        Err("La sonda no construye plugins".into())
    }
}

struct RemindersRun {
    runner: execution::Runner,
    plugins: gennie_plugins::PluginsModule,
}

impl RemindersRun {
    fn open(backend: &Backend, fixture: &Fixture, assignments: Store) -> Result<Self> {
        Self::with_browser(backend, fixture, assignments, backend.browser.clone(), None)
    }

    fn with_browser(
        backend: &Backend,
        fixture: &Fixture,
        assignments: Store,
        browser: gennie_browser::Controller,
        guide: Option<gennie_proactivity::Controller>,
    ) -> Result<Self> {
        let plugins = gennie_plugins::PluginsModule::new(
            backend.state.db.clone(),
            browser,
            Arc::new(NoBuilder),
            gennie_plugins::AgentSettings::shared(Arc::new(|| Ok(gennie_llm::Settings::default()))),
            std::env::current_exe()?,
            fixture.directory.join("plugins/builds"),
        );
        plugins.start(&backend.state)?;
        let runner = execution::Runner::start(
            assignments,
            Arc::new(crate::executions::Host {
                plugins: plugins.controller(),
                execution_available: true,
                bot: backend
                    .llm
                    .as_ref()
                    .map(|controller| controller.delegations()),
                db: backend.state.db.clone(),
                guide,
            }),
            &fixture.directory.join("reminders-runner.lock"),
        )?;
        Ok(Self { runner, plugins })
    }
}

#[test]
#[ignore = "Usa el runtime local de Gennie Web con SQLite y catálogo temporales, sin abrir Chromium"]
fn reopening_rearms_a_legacy_web_read_through_the_embedded_worker() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = fixture.open();
    let root = fixture.directory.join("isolated-browser");
    let catalogue = root.join("plugins");
    std::fs::create_dir_all(&catalogue).unwrap();
    let runtime = "runtime-patchright-1.64.2";
    let installed = PathBuf::from(std::env::var_os("HOME").unwrap())
        .join("Library/Application Support/Gennie/browser")
        .join(runtime);
    std::os::unix::fs::symlink(installed, root.join(runtime)).unwrap();
    let recipe = json!({
        "manifest":{"id":"fixture_read","name":"Lectura de prueba","origin":"https://www.icloud.com","functions":[{
            "name":"read_rows","description":"Leer filas de prueba","parameters":{},"transport":"sequence",
            "path":"/reminders/","result_type":"object","read_only":true,"workflow":{
                "ready":{"selector":"main"},"startup":"browser","origins":["https://p121-ckdatabasews.icloud.com"],
                "requests":[{"origin":"https://p121-ckdatabasews.icloud.com",
                    "path":"/database/1/com.apple.reminders/production/private/records/query","phase":"interaction"}],
                "steps":[{"action":"read","name":"rows","selector":"li"}]
            }
        }]},
        "revision":1,"verified":{"read_rows":{"revision":1}}
    });
    std::fs::write(catalogue.join("fixture_read.json"), recipe.to_string()).unwrap();
    let browser =
        gennie_browser::BrowserModule::new(root.clone()).with_database(backend.state.db.clone());
    let start_browser = || {
        browser.start(&backend.state).unwrap();
        browser.controller().set_automation_allowed(true);
        browser.controller().set_program_allowed(true);
    };
    start_browser();
    let store = Store::new(backend.state.db.clone());
    let assignment = store.create("fixture_read", serde_json::from_value(json!({
        "title":"Recordatorios ficticios","description":"Revisión periódica","kind":"goal","priority":"normal",
        "status":"active","timezone":"America/Bogota","preparation":{"interval_minutes":60,"rationale":"Sonda local"},
        "method":{"plugin_id":"fixture_read","functions":["read_rows"]},
        "authorization":{"scope":"Lectura de prueba","allowed_routes":["web"]}
    })).unwrap()).unwrap();
    let mut first = RemindersRun::with_browser(
        &backend,
        &fixture,
        store.clone(),
        browser.controller(),
        None,
    )
    .unwrap();
    let policy = first.runner.controller().request(json!({"action":"configure","configuration":{
        "assignment":{"id":assignment.id,"instance_id":assignment.instance_id,"revision":assignment.revision},
        "expected_policy_revision":0,"trigger":"preparation","dst":{"repeated":"earlier","missing":"skip"},
        "target":{"kind":"web","plugin_id":"fixture_read","function":"read_rows","revision":1},
        "arguments":{},"misfire":"skip_missed","max_lateness_minutes":1,"enabled":true
    }})).unwrap();
    let id = policy["id"].as_str().unwrap();
    first.runner.join().unwrap();
    first.plugins.stop(&backend.state).unwrap();
    drop(first);
    browser.stop(&backend.state).unwrap();
    backend.state.db.with_connection(|db| {
        let tx = db.transaction()?;
        tx.execute("INSERT INTO browser_web_attempts(id,plugin_id,plugin_name,function_name,plugin_revision,operation,state,reason) VALUES(812,'fixture_read','Lectura de prueba','read_rows',1,'run','uncertain','transport_error')", [])?;
        tx.execute("INSERT INTO assignment_execution_runs(policy_id,policy_revision,scheduled_at,state,code,output) VALUES(?1,1,'2026-10-29T12:00:00Z','uncertain','effect_unconfirmed','{\"web_attempt_id\":812}')", [id])?;
        tx.execute("UPDATE assignment_execution_policies SET state='review_required',enabled=0,next_at=NULL WHERE id=?1", [id])?;
        tx.commit()?;
        Ok(())
    }).unwrap();
    assert!(store.execution_policies(assignment.id).unwrap()["policies"][0]["next_at"].is_null());

    start_browser();
    let mut reopened = RemindersRun::with_browser(
        &backend,
        &fixture,
        store.clone(),
        browser.controller(),
        None,
    )
    .unwrap();
    let started = Instant::now();
    loop {
        let policies = store.execution_policies(assignment.id).unwrap();
        let current = &policies["policies"][0];
        if current["state"] == "active" {
            assert_eq!(current["next_at"], policy["next_at"]);
            assert_eq!(current["last_attempt"]["code"], "interrupted_read");
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "No apareció la próxima ejecución"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!root.join("profile").exists());
    reopened.runner.join().unwrap();
    reopened.plugins.stop(&backend.state).unwrap();
    browser.stop(&backend.state).unwrap();
    backend.close().unwrap();
}

#[cfg(unix)]
#[test]
#[ignore = "Usa Gennie Web instalado con un perfil temporal y dos recetas sobre páginas ficticias de loopback"]
fn web_plugins_follow_notes_and_new_mail() {
    let origin_url = std::env::var("GENNIE_PROBE_WEB_ORIGIN").unwrap();
    assert!(origin_url.starts_with("http://127.0.0.1:"));
    let novelty = std::env::var_os("GENNIE_PROBE_WEB_NOVELTY_FILE").unwrap();
    let jev_env = std::env::var_os("GENNIE_PROBE_WEB_JEV_ENV");
    let fixture = Fixture::new();
    fixture.seed_selection();
    let mut backend = if let Some(path) = jev_env.as_deref() {
        let db = Database::open(&fixture.config.database_path, 500).unwrap();
        db.with_connection(|db| {
            db.execute(
                "UPDATE modules SET active=1 WHERE name IN ('llm','proactivity')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        db.close().unwrap();
        let secrets = gennie_config::Secrets::load(Path::new(path)).unwrap();
        assert!(
            secrets.openrouter_api_key.is_some(),
            "Falta la clave de OpenRouter"
        );
        let backend = Backend::open_config_with_secrets(
            fixture.config.clone(),
            std::env::current_exe().unwrap().to_str().unwrap(),
            gennie_config::Secrets {
                openrouter_api_key: secrets.openrouter_api_key,
                ..Default::default()
            },
            false,
        )
        .unwrap();
        let mut guide =
            gennie_employees::load(&backend.state.db, gennie_employees::Role::Guide).unwrap();
        guide.enabled = true;
        gennie_employees::save(&backend.state.db, &guide).unwrap();
        backend
    } else {
        fixture.open()
    };
    let mail_chat = jev_env.as_ref().map(|_| {
        let origin = append_conversation(&backend, "web-mail-origin", "Vigila el correo ficticio.");
        let other = append_conversation(&backend, "web-mail-other", "Conversación separada");
        (origin, other)
    });
    let root = fixture.directory.join("isolated-browser");
    std::fs::create_dir(&root).unwrap();
    let installed = PathBuf::from(std::env::var_os("HOME").unwrap())
        .join("Library/Application Support/Gennie/browser");
    for directory in ["runtime-patchright-1.64.2", "browsers"] {
        std::os::unix::fs::symlink(installed.join(directory), root.join(directory)).unwrap();
    }
    let browser = gennie_browser::BrowserModule::new(root).with_database(backend.state.db.clone());
    browser.start(&backend.state).unwrap();
    browser.controller().set_automation_allowed(true);
    browser.controller().set_program_allowed(true);
    let store = Store::new(backend.state.db.clone());
    let run = RemindersRun::with_browser(
        &backend,
        &fixture,
        store.clone(),
        browser.controller(),
        jev_env.as_ref().map(|_| backend.guide.clone()),
    )
    .unwrap();
    let plugins = run.plugins.controller();
    let controller = run.runner.controller();
    let configure = |source: &str, content_field: &str, condition: Value| {
        let fields = json!({"id":".identity",(content_field):".content"});
        let saved = plugins.request(json!({"action":"save","expected_revision":0,"manifest":{
            "id":source,"name":source,"origin":origin_url,"functions":[{
                "name":"read_rows","description":"Leer filas de prueba","parameters":{},
                "transport":"sequence","path":format!("/{source}"),"result_type":"object","read_only":true,
                "workflow":{"ready":{"selector":"main[data-ready]"},"timeout_ms":5000,
                    "steps":[{"action":"read","name":"rows","selector":"article","fields":fields}],
                    "tracking":{"collection":"rows","key":"id","identity":"stable","coverage":"complete"}}
            }]
        }})).unwrap();
        assert_eq!(saved["status"], "saved", "{saved}");
        let verified = plugins
            .request(json!({"action":"verify","plugin_id":source,
            "function_name":"read_rows","expected_revision":1,"arguments":{}}))
            .unwrap();
        assert_eq!(verified["status"], "ok", "{verified}");
        assert_eq!(verified["tracking"]["identity"], "stable");
        let mut document = json!({
            "title":source,"description":"Revisión de una fuente ficticia","kind":"goal","priority":"normal",
            "status":"active","timezone":"Etc/UTC","preparation":{"interval_minutes":1,"rationale":"Sonda local"},
            "method":{"plugin_id":source,"functions":["read_rows"]},
            "authorization":{"scope":source,"allowed_routes":["web"]},
            "monitoring":{"version":"v1","source":{"name":source,"scope":source,"identity_field":"id","arguments":{}},
                "conditions":[condition],"options":["record"],"destination":"activity","share_with_guide":[]}
        });
        let mail_origin = mail_chat
            .as_ref()
            .filter(|_| source == "mail")
            .map(|(origin, _)| {
                let conversation_id = origin.parse::<i64>().unwrap();
                let origin =
                    gennie_presence::delegation::origin(&backend.state.db, conversation_id)
                        .unwrap()
                        .unwrap();
                document["monitoring"]["destination"] = json!("chat");
                document["monitoring"]["share_with_guide"] = json!(["body"]);
                document["monitoring"]["options"] = json!(["record", "notify_template"]);
                document["monitoring"]["inference_budget"] =
                    json!({"guide_per_day":1,"llm_per_day":0});
                gennie_assignments::proposals::Origin {
                    conversation_id,
                    epoch: origin.epoch,
                }
            });
        let row = store
            .create(source, serde_json::from_value(document).unwrap())
            .unwrap();
        let assignment = json!({"id":row.id,"instance_id":row.instance_id,"revision":row.revision});
        let target = json!({"kind":"web","plugin_id":source,"function":"read_rows","revision":1});
        let policy = if let Some(origin) = mail_origin {
            let chat = controller.clone();
            let mut registry = gennie_mcp::Registry::default();
            registry
                .register(execution::chat::tools(
                    Arc::new(move || Ok(chat.clone())),
                    Arc::new(move || Ok(Some(origin.clone()))),
                ))
                .unwrap();
            let response = registry.respond(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
                "name":"assignments_execution_activate","arguments":{
                    "assignment":assignment,"expected_policy_revision":0,"trigger":"preparation",
                    "target":target,"arguments":{}
                }
            }})).unwrap();
            let receipt = response["result"]["structuredContent"].clone();
            assert_eq!(receipt["execution_activated"], true, "{response}");
            receipt
        } else {
            controller.request(json!({"action":"configure","configuration":{
                "assignment":assignment,
                "expected_policy_revision":0,"trigger":"preparation","dst":{"repeated":"earlier","missing":"skip"},
                "target":target,"arguments":{},"misfire":"skip_missed","max_lateness_minutes":1,"enabled":true
            }})).unwrap()
        };
        assert_eq!(policy["processing"], "observing", "{policy}");
        policy["id"].clone()
    };
    let notes = configure(
        "notes",
        "description",
        json!({"kind":"empty_field","field":"description"}),
    );
    let mail = configure(
        "mail",
        "body",
        json!({"kind":"important_message","body_field":"body","criteria":"Avisa con plantilla ante un correo de prueba que pide confirmar una incidencia hoy. Guarda las demás novedades."}),
    );
    let first_notes = read_run(&controller, &notes, 0);
    let first_mail = read_run(&controller, &mail, 0);
    let facts = first_notes["monitoring_local_facts"].as_array().unwrap();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0]["kind"], "empty_field");
    assert_eq!(first_mail["output"]["semantic"], 0);

    browser.stop(&backend.state).unwrap();
    std::fs::write(novelty, "").unwrap();
    browser.start(&backend.state).unwrap();

    let second_notes = read_run(&controller, &notes, first_notes["id"].as_i64().unwrap());
    let second_mail = read_run(&controller, &mail, first_mail["id"].as_i64().unwrap());
    assert_eq!(second_notes["output"]["coverage"], "complete");
    assert_eq!(second_mail["output"]["coverage"], "complete");
    assert_eq!(second_notes["output"]["unchanged"], 1);
    assert_eq!(second_mail["output"]["unchanged"], 1);
    assert_eq!(second_mail["output"]["semantic"], 1);
    let third_notes = read_run(&controller, &notes, second_notes["id"].as_i64().unwrap());
    let third_mail = read_run(&controller, &mail, second_mail["id"].as_i64().unwrap());
    assert_eq!(third_notes["output"]["unchanged"], 1);
    assert_eq!(third_mail["output"]["coverage"], "complete");
    assert_eq!(third_mail["output"]["unchanged"], 2);
    assert_eq!(third_mail["output"]["semantic"], 0);
    assert_eq!(third_mail["monitoring_usage"]["guide"]["calls"], 0);
    assert_eq!(
        third_mail["monitoring_usage"]["guide"]["budget_exhausted"],
        0
    );
    if let Some((origin, other)) = mail_chat {
        assert_mail_notice(&backend, &controller, &second_mail["id"], &origin, &other);
    } else {
        assert!(
            second_mail["monitoring_events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|event| event["kind"] == "semantic" && event["evaluation"] == "without_guide")
        );
        assert_eq!(second_mail["monitoring_usage"]["guide"]["calls"], 0);
    }
    assert_eq!(second_notes["monitoring_usage"]["llm"]["calls"], 0);
    assert_eq!(
        plugins
            .request(json!({"action":"web_attempts","plugin_id":"mail"}))
            .unwrap()["total"],
        0
    );
    println!(
        "web_plugins=2 browser_restarts=1 scheduled_reads=6 empty_notes=1 new_mail_messages=1 repeated_mail_messages=0"
    );
    drop(run);
    browser.stop(&backend.state).unwrap();
    backend.close().unwrap();
}

fn assert_mail_notice(
    backend: &Backend,
    control: &execution::Controller,
    run_id: &Value,
    origin: &str,
    other: &str,
) {
    let activity = wait_until(|| {
        let details = control
            .request(json!({"action":"run_details","run_id":run_id}))
            .unwrap();
        let event = details["monitoring_events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|event| event["kind"] == "semantic")
            .unwrap();
        if event["evaluation"] == "done" {
            assert_eq!(event["evaluation_receipt"], "notify_template", "{event}");
        }
        (event["delivery"] == "delivered").then_some(details)
    });
    assert_eq!(activity["monitoring_usage"]["guide"]["calls"], 1);
    assert_eq!(activity["monitoring_usage"]["guide"]["decisions"], 1);
    assert_eq!(activity["monitoring_usage"]["llm"]["calls"], 0);
    let page = chat_page(&backend.state.db, None).unwrap();
    let notices = page
        .messages
        .iter()
        .filter(|message| message.execution.is_some())
        .collect::<Vec<_>>();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].conversation_id, origin);
    assert_eq!(
        history::active_conversation(&backend.state.db)
            .unwrap()
            .unwrap()
            .to_string(),
        other
    );
    println!(
        "mail_notice=delivered guide_usage={}",
        activity["monitoring_usage"]["guide"]
    );
}

fn wait_until<T>(observe: impl Fn() -> Option<T>) -> T {
    let began = Instant::now();
    loop {
        if let Some(value) = observe() {
            return value;
        }
        assert!(began.elapsed() < Duration::from_secs(80), "La sonda venció");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn read_run(control: &execution::Controller, policy: &Value, after: i64) -> Value {
    wait_until(|| {
        let runs = control
            .request(json!({"action":"runs","policy_id":policy}))
            .unwrap();
        let run = &runs["runs"][0];
        let id = run["id"].as_i64().filter(|id| *id > after)?;
        if matches!(run["state"].as_str(), Some("running" | "reserved")) {
            return None;
        }
        assert_eq!(run["code"], "observation_recorded", "{run}");
        Some(
            control
                .request(json!({"action":"run_details","run_id":id}))
                .unwrap(),
        )
    })
}

fn assert_offline_notices(backend: &Backend, origin: i64, selected: &str, expected: &[&str]) {
    let page = chat_page(&backend.state.db, None).unwrap();
    let messages = page
        .messages
        .iter()
        .filter(|message| message.execution.is_some())
        .collect::<Vec<_>>();
    assert_eq!(messages.len(), expected.len());
    for notice in &messages {
        assert_eq!(notice.conversation_id, origin.to_string());
        assert!(
            notice
                .execution
                .as_ref()
                .and_then(|execution| execution.novelty.as_ref())
                .is_some_and(|novelty| novelty.kind == "deadline")
        );
    }
    for text in expected {
        assert!(
            messages
                .iter()
                .any(|notice| notice.message.text.contains(text)),
            "Falta aviso: {text}"
        );
    }
    assert_eq!(
        history::active_conversation(&backend.state.db)
            .unwrap()
            .unwrap()
            .to_string(),
        selected
    );
    backend.state.db.with_connection(|db| {
        assert!(db.query_row(
            "SELECT (SELECT count(*) FROM llm_execution_notices WHERE state='delivered' AND render_attempted_at IS NULL)=?1
              AND (SELECT count(*) FROM llm_execution_notices)=?1
              AND (SELECT count(*) FROM codex_conversation)=0",
            [expected.len() as i64], |row| row.get::<_, bool>(0)
        )?);
        Ok(())
    }).unwrap();
}

#[test]
#[ignore = "Dos revisiones de un minuto, lista ficticia real de EventKit, SQLite temporal y sin inferencia"]
fn real_reminders_deadline_reaches_the_origin_after_chat_activation() {
    let command = std::env::var("GENNIE_PROBE_REMINDERS_BINARY").unwrap();
    let list = std::env::var("GENNIE_PROBE_REMINDERS_LIST_ID").unwrap();
    let expected_due = std::env::var("GENNIE_PROBE_REMINDERS_DUE").unwrap();
    let advance = std::env::var("GENNIE_PROBE_REMINDERS_ADVANCE").as_deref() == Ok("1");
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|db| {
        db.execute("UPDATE modules SET active=1 WHERE name='llm'", [])?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    let mut backend = fixture.open();
    let origin = append_conversation(
        &backend,
        "reminders-probe-origin",
        "Avísame cuando venza el recordatorio ficticio.",
    )
    .parse::<i64>()
    .unwrap();
    let origin_epoch = gennie_presence::delegation::origin(&backend.state.db, origin)
        .unwrap()
        .unwrap()
        .epoch;
    let selected = append_conversation(&backend, "reminders-probe-other", "Conversación separada");
    let store = Store::new(backend.state.db.clone());
    let run = RemindersRun::open(&backend, &fixture, store.clone()).unwrap();
    let plugins = run.plugins.controller();
    let plugin = plugins.request(json!({"action":"mcp_save","expected_revision":0,"specification":{
        "id":"reminders_probe","name":"Recordatorios de prueba","connection":{"type":"stdio","command":command},
        "timeout_seconds":15
    }})).unwrap();
    let discovered = plugins
        .request(json!({"action":"mcp_connect","server_id":"reminders_probe",
        "expected_revision":plugin["server"]["revision"]}))
        .unwrap();
    let enabled = plugins.request(json!({"action":"mcp_permissions","server_id":"reminders_probe",
        "expected_revision":discovered["server"]["revision"],"allowed_tools":["read_reminders"],"enabled":true})).unwrap();
    let args = json!({"list_id":list});
    let mut conditions = vec![
        json!({"kind":"deadline","due_at_field":"due_at","status_field":"status","pending_value":"pending"}),
    ];
    if advance {
        let mut condition = conditions[0].clone();
        condition["notify_before_minutes"] = json!(1);
        conditions.push(condition);
    }
    let document = serde_json::from_value(json!({
        "title":"Vencimiento ficticio","description":"Avisar si vence el recordatorio de prueba","kind":"goal",
        "priority":"normal","status":"active","timezone":"Etc/UTC","preparation":{"interval_minutes":1,"rationale":"Sonda optativa"},
        "method":{"plugin_id":"mcp:reminders_probe","functions":["read_reminders"]},
        "authorization":{"scope":"Lista temporal de la sonda","allowed_routes":["mcp"]},
        "monitoring":{"version":"v1","source":{"name":"Recordatorios","scope":"Lista temporal de la sonda","identity_field":"id","arguments":args},
            "conditions":conditions,
            "options":["record","notify_template"],"destination":"chat","share_with_guide":[]}
    })).unwrap();
    let assignment = store.create("reminders-probe", document).unwrap();
    let controller = run.runner.controller();
    let chat = controller.clone();
    let mut registry = gennie_mcp::Registry::default();
    registry
        .register(execution::chat::tools(
            Arc::new(move || Ok(chat.clone())),
            Arc::new(move || {
                Ok(Some(gennie_assignments::proposals::Origin {
                    conversation_id: origin,
                    epoch: origin_epoch,
                }))
            }),
        ))
        .unwrap();
    let response = registry.respond(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "name":"assignments_execution_activate","arguments":{
            "assignment":{"id":assignment.id,"instance_id":assignment.instance_id,"revision":assignment.revision},
            "expected_policy_revision":0,"trigger":"preparation","arguments":args,
            "target":{"kind":"mcp","server_id":"reminders_probe","tool":"read_reminders","revision":enabled["server"]["revision"]}
        }
    }})).unwrap();
    let receipt = &response["result"]["structuredContent"];
    assert_eq!(receipt["execution_activated"], true, "{response}");
    assert_eq!(receipt["processing"], "observing");
    let policy = receipt["id"].clone();
    let first = read_run(&controller, &policy, 0);
    assert_eq!(first["scheduled_at"], receipt["next_at"]);
    assert_eq!(first["output"]["coverage"], "complete");
    assert_eq!(first["monitoring_usage"]["reads"], 1);
    assert_eq!(first["monitoring_usage"]["guide"]["calls"], 0);
    assert_eq!(first["monitoring_usage"]["llm"]["calls"], 0);
    let wait_for_notices = |count| {
        wait_until(|| {
            backend
                .state
                .db
                .with_connection(|db| {
                    Ok(db.query_row(
                        "SELECT count(*) FROM assignment_monitoring_notices WHERE state='delivered'",
                        [],
                        |r| r.get::<_, u32>(0),
                    )?)
                })
                .unwrap()
                .eq(&count)
                .then_some(())
        });
    };
    wait_for_notices(1);
    let first = controller
        .request(json!({"action":"run_details","run_id":first["id"]}))
        .unwrap();
    let mut detected = first["monitoring_deadlines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|deadline| deadline["detected_at"].is_string());
    let deadline = detected.next().expect("Falta el recibo del primer aviso");
    assert_eq!(deadline["due_at"], expected_due);
    assert!(detected.next().is_none());
    let mut expected = vec![" venció el "];
    if advance {
        assert!(deadline["detected_at"].as_str().unwrap() < expected_due.as_str());
        assert_offline_notices(
            &backend,
            origin,
            &selected,
            &["«Enviar el presupuesto ficticio» vence el "],
        );
        println!(
            "Aviso previo en chat: {}. Vencimiento esperado: {expected_due}",
            deadline["detected_at"]
        );
        wait_for_notices(2);
        let details = controller
            .request(json!({"action":"run_details","run_id":first["id"]}))
            .unwrap();
        let deadlines = details["monitoring_deadlines"].as_array().unwrap();
        assert_eq!(deadlines.len(), 2);
        let expired = deadlines
            .iter()
            .find(|entry| entry["notify_at"].is_null())
            .unwrap();
        assert_eq!(expired["due_at"], expected_due);
        assert!(expired["detected_at"].as_str().unwrap() >= expected_due.as_str());
        println!("Aviso de vencimiento en chat: {}", expired["detected_at"]);
        expected = vec![
            "«Enviar el presupuesto ficticio» vence el ",
            "«Enviar el presupuesto ficticio» venció el ",
        ];
    }
    assert_offline_notices(&backend, origin, &selected, &expected);
    drop(registry);
    drop(run);
    backend.close().unwrap();

    let mut reopened = fixture.open();
    let second_run =
        RemindersRun::open(&reopened, &fixture, Store::new(reopened.state.db.clone())).unwrap();
    let second = read_run(
        &second_run.runner.controller(),
        &policy,
        first["id"].as_i64().unwrap(),
    );
    assert_eq!(second["output"]["unchanged"], 2);
    assert_eq!(second["monitoring_usage"]["guide"]["calls"], 0);
    assert_eq!(second["monitoring_usage"]["llm"]["calls"], 0);
    assert_offline_notices(&reopened, origin, &selected, &expected);
    println!(
        "reminders_reads=2 expired_deadlines=1 origin_notices={} guide_calls=0 llm_calls=0",
        expected.len()
    );
    drop(second_run);
    reopened.close().unwrap();
}
