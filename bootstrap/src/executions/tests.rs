use super::*;
use gennie_assignments::{
    AssignmentsModule, Store,
    execution::{Configure, Misfire, Runner, Target},
    proposals::Reference,
    schedule::{DstPolicy, MissingTime, RepeatedTime, Trigger, utc},
};
use gennie_core::{AppModule, AppState, Shutdown};
use gennie_db::Database;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

#[test]
fn target_adapters_distinguish_contention_from_required_review() {
    let web = Target::Web {
        plugin_id: "fixture".into(),
        function: "read".into(),
        revision: 1,
    };
    let mcp = Target::Mcp {
        server_id: "fixture".into(),
        tool: "read".into(),
        revision: 1,
    };
    let busy_web = json!({"status":"review_required","executed":false,"attempt":{"state":"running","active":true}});
    let busy_mcp = json!({"status":"busy","executed":false});
    for (target, busy) in [(&web, busy_web), (&mcp, busy_mcp)] {
        assert!(
            target_result(target, Ok(busy))
                .unwrap_err()
                .is::<TargetBusy>()
        );
        let result = target_result(
            target,
            Ok(json!({"status":"review_required","executed":false,"attempt":{"state":"uncertain","active":false}})),
        ).unwrap();
        assert!(prepared_route(&result).unwrap_err().is::<TargetBlocked>());
    }
    assert!(
        target_result(&web, Err(gennie_browser::BusyError.into()))
            .unwrap_err()
            .is::<TargetBusy>()
    );
    assert!(
        target_result(
            &web,
            Err(gennie_browser::AutomationPermissionRequired.into())
        )
        .unwrap_err()
        .is::<TargetBlocked>()
    );
    assert!(
        prepared_route(&json!({"status":"permission_required"}))
            .unwrap_err()
            .is::<TargetBlocked>()
    );
    assert!(
        !prepared_route(&json!({"status":"browser_unavailable"}))
            .unwrap_err()
            .is::<TargetBlocked>()
    );
}

#[test]
fn monitoring_preflight_requires_a_read_contract_and_reports_missing_input() {
    let mut prepared = json!({"status":"ready","transport":"http","executed":false,
        "observation_only":true,"monitoring_fields":["id","due_at","status"]});
    let contract = monitoring_contract(&prepared).unwrap();
    assert_eq!(contract.route, Route::Http);
    assert_eq!(contract.fields, ["id", "due_at", "status"]);
    assert_eq!(contract.complete_identity, None);
    prepared["transport"] = json!("sequence");
    prepared["monitoring_tracking"] = json!({"key":"id","coverage":"complete","identity":"stable"});
    assert_eq!(
        monitoring_contract(&prepared)
            .unwrap()
            .complete_identity
            .as_deref(),
        Some("id")
    );
    prepared["monitoring_tracking"]["coverage"] = json!("window");
    assert_eq!(
        monitoring_contract(&prepared).unwrap().complete_identity,
        None
    );
    prepared["monitoring_tracking"]["coverage"] = json!("complete");
    prepared["monitoring_tracking"]["identity"] = json!("visible");
    assert_eq!(
        monitoring_contract(&prepared).unwrap().complete_identity,
        None
    );
    prepared["observation_only"] = json!(false);
    assert!(
        monitoring_contract(&prepared)
            .err()
            .unwrap()
            .to_string()
            .contains("solo lectura")
    );
    assert_eq!(
        monitoring_contract(&json!({"status":"input_required","fields":[{"name":"list"}]}))
            .err()
            .unwrap()
            .to_string(),
        "Parámetros que faltan o requieren corrección: list"
    );
}

#[test]
fn web_monitoring_batch_retains_bodies_and_requires_the_terminal_page() {
    let plan: Monitoring = serde_json::from_value(json!({"version":"v1","source":{"name":"Fixture","scope":"Recibidos","identity_field":"id","arguments":{}},
        "conditions":[{"kind":"important_message","body_field":"body","criteria":"Acción requerida"}],"options":["record"],"destination":"activity","share_with_guide":[]})).unwrap();
    let id = "f".repeat(32);
    let body = format!(
        "{} Exporta los proyectos antes de que se eliminen",
        "x".repeat(6000)
    );
    let mut result = json!({"status":"ok","data":{"rows":[{"id":"a","body":body}]},"truncated":false,
        "tracking":{"coverage":"complete","identity":"stable","key":"id","collection":"rows"},
        "batch":{"id":id,"index":0,"complete":false,"next_index":1}});
    let Read::Observed(first) = monitoring_batch(result.clone(), &plan, None) else {
        panic!("Falta el lote");
    };
    assert_eq!(
        first.coverage,
        Coverage::Page {
            next: Some(format!("{id}:1"))
        }
    );
    assert_eq!(first.rows[0].fields["body"], body);
    result["batch"] = json!({"id":id,"index":1,"complete":true,"next_index":null});
    let Read::Observed(last) = monitoring_batch(result, &plan, Some((&id, 1))) else {
        panic!("Falta el último lote");
    };
    assert_eq!(last.coverage, Coverage::Page { next: None });
    assert_eq!(last.version.as_deref(), Some(id.as_str()));
}

#[test]
fn incremental_sources_require_an_explicit_mcp_contract_and_valid_cursor() {
    let plan: Monitoring = serde_json::from_value(json!({"version":"v1","source":{"name":"Fixture","scope":"Hilo de prueba","identity_field":"id","arguments":{}},
        "conditions":[{"kind":"important_message","body_field":"body","criteria":"Fixture"}],"options":["record"],"destination":"activity","share_with_guide":[]})).unwrap();
    let mut ready = json!({"status":"ready","transport":"mcp","observation_only":true,"monitoring_fields":["id","body"],"monitoring_incremental":true});
    assert!(monitoring_contract(&ready).unwrap().incremental);
    ready["transport"] = json!("http");
    assert!(!monitoring_contract(&ready).unwrap().incremental);
    let mut output = json!({"status":"ok","data":{"rows":[{"id":"a","body":"Ficticio"}]},"truncated":false,
        "tracking":{"coverage":"delta","identity":"stable","key":"id","collection":"rows","cursor":"fixture:4"}});
    let coverage = |value: Value, incremental| {
        let Read::Observed(batch) = monitoring_read(value, &plan, incremental) else {
            panic!("Estructura de observación ausente");
        };
        batch.coverage
    };
    assert_eq!(
        coverage(output.clone(), true),
        Coverage::Delta {
            next: "fixture:4".into()
        }
    );
    assert_eq!(coverage(output.clone(), false), Coverage::Window);
    output["tracking"]["cursor"] = Value::Null;
    assert_eq!(coverage(output, true), Coverage::Incomplete);
}

#[test]
fn monitoring_adapts_only_declared_complete_collections_and_respects_truncation() {
    let plan: Monitoring = serde_json::from_value(json!({"version":"v1","source":{"name":"Fixture","scope":"Lista de prueba","identity_field":"id","arguments":{}},
        "conditions":[{"kind":"changed","field":"status"}],"options":["record"],"destination":"activity","share_with_guide":[]})).unwrap();
    let read = |value| {
        let Read::Observed(batch) = monitoring_read(value, &plan, false) else {
            panic!("Faltan observaciones")
        };
        batch
    };
    let flat = read(json!({"status":"ok","data":[{"id":"a","status":"open"}]}));
    assert_eq!(flat.identity, Identity::Approximate);
    assert_eq!(flat.coverage, Coverage::Window);
    assert_eq!(flat.rows[0].fields["status"], "open");
    let mut workflow = json!({"status":"ok","truncated":false,"data":{"rows":[]},"tracking":{"collection":"rows","key":"id","identity":"stable","coverage":"complete"}});
    let empty = read(workflow.clone());
    assert_eq!(empty.identity, Identity::Stable);
    assert_eq!(empty.coverage, Coverage::Complete);
    assert!(empty.rows.is_empty());
    workflow["data"]["rows"] = json!([{"id":"a","description":"","notes":null}]);
    let structured = read(workflow.clone());
    assert_eq!(structured.rows[0].fields["description"], "");
    assert_eq!(structured.rows[0].fields["notes"], Value::Null);
    assert!(!structured.rows[0].fields.contains_key("summary"));
    workflow["truncated"] = json!(true);
    assert_eq!(read(workflow).coverage, Coverage::Incomplete);
}
struct NoBuild;
impl gennie_plugins::BuildJournal for NoBuild {
    fn origin(&self) -> Result<i64> {
        Err("No hay construcción en esta prueba".into())
    }
    fn exists(&self, _: i64) -> Result<bool> {
        Ok(false)
    }
    fn target(&self, _: i64) -> Result<gennie_llm::delegation::Origin> {
        Err("Sin origen".into())
    }
    fn deliver(&self, _: &gennie_llm::delegation::Update) -> Result<()> {
        Err("Sin avisos de construcción".into())
    }
}
struct Harness {
    root: PathBuf,
    runner: Option<Runner>,
    module: gennie_plugins::PluginsModule,
    state: AppState,
}
impl Drop for Harness {
    fn drop(&mut self) {
        if let Some(r) = &self.runner {
            r.request_stop();
        }
        let _ = self.module.stop(&self.state);
        if let Some(mut r) = self.runner.take() {
            let _ = r.join();
        }
        let _ = self.state.db.close();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn source_harness(label: &str) -> Harness {
    let root = std::env::temp_dir().join(format!(
        "gennie-{label}-mcp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let db = Database::open(&root.join("fixture.sqlite3"), 1000).unwrap();
    let module = gennie_plugins::PluginsModule::new(
        db.clone(),
        gennie_browser::BrowserModule::default().controller(),
        Arc::new(NoBuild),
        gennie_plugins::AgentSettings::shared(Arc::new(|| Ok(gennie_llm::Settings::default()))),
        std::env::current_exe().unwrap(),
        root.join("builds"),
    );
    db.migrate(module.migration_namespace(), module.migrations())
        .unwrap();
    let state = AppState {
        db: db.clone(),
        config: Arc::new(gennie_config::Config {
            database_path: root.join("fixture.sqlite3"),
            db_busy_timeout_ms: 1000,
        }),
        shutdown: Shutdown::default(),
    };
    module.start(&state).unwrap();
    Harness {
        root,
        runner: None,
        module,
        state,
    }
}

#[test]
#[ignore = "Usa el CLI de Codex instalado y una lista temporal de Recordatorios creada para esta sonda; sin inferencia"]
fn installed_reminders_mcp_exposes_a_verified_read_to_the_host() {
    let command = std::env::var("GENNIE_PROBE_REMINDERS_BINARY").unwrap();
    let list_id = std::env::var("GENNIE_PROBE_REMINDERS_LIST_ID").unwrap();
    let harness = source_harness("reminders");
    let plugins = harness.module.controller();
    let saved = plugins.request(json!({
        "action":"mcp_save","expected_revision":0,"specification":{
            "id":"reminders_qa","name":"Recordatorios QA","connection":{"type":"stdio","command":command},
            "timeout_seconds":20
        }
    })).unwrap();
    let connected = plugins
        .request(json!({"action":"mcp_connect","server_id":"reminders_qa",
        "expected_revision":saved["server"]["revision"]}))
        .unwrap();
    let ready = plugins.request(json!({"action":"mcp_permissions","server_id":"reminders_qa",
        "expected_revision":connected["server"]["revision"],"allowed_tools":["read_reminders"],"enabled":true})).unwrap();
    let host = Host {
        guide: None,
        plugins,
        execution_available: true,
        bot: None,
        db: harness.state.db.clone(),
    };
    let target = Target::Mcp {
        server_id: "reminders_qa".into(),
        tool: "read_reminders".into(),
        revision: ready["server"]["revision"].as_i64().unwrap(),
    };
    let arguments = json!({"list_id":list_id});
    let plan: Monitoring = serde_json::from_value(json!({
        "version":"v1","source":{"name":"Recordatorios","scope":"Lista temporal de QA","identity_field":"id","arguments":arguments},
        "conditions":[{"kind":"deadline","due_at_field":"due_at","status_field":"status","pending_value":"pending"}],
        "options":["record"],"destination":"activity","share_with_guide":[]
    })).unwrap();
    let contract = host.prepare_monitoring(&target, &arguments).unwrap();
    assert_eq!(contract.route, Route::Mcp);
    assert_eq!(contract.fields, ["due_at", "id", "status", "title"]);
    assert_eq!(
        host.prepare_monitoring(&target, &json!({}))
            .err()
            .unwrap()
            .to_string(),
        "Parámetros que faltan o requieren corrección: list_id"
    );
    let Read::Observed(batch) = host
        .observe(&target, &arguments, &plan, None, false)
        .unwrap()
    else {
        panic!("El resultado MCP no se proyectó como observación");
    };
    assert_eq!(batch.identity, Identity::Stable);
    assert_eq!(batch.coverage, Coverage::Complete);
    assert_eq!(batch.rows.len(), 2);
    assert!(batch.rows.iter().all(|row| row.identity.is_some()));
    assert!(
        batch
            .rows
            .iter()
            .any(|row| row.fields["due_at"] == "2027-02-13T16:00:00Z"
                && row.fields["status"] == "completed")
    );
    assert!(
        batch
            .rows
            .iter()
            .any(|row| row.fields["due_at"].is_null() && row.fields["status"] == "pending")
    );
}

#[test]
#[ignore = "Usa el CLI Codex instalado y el receptor HTTP de la prueba con webhooks ficticios"]
fn installed_whatsapp_business_mcp_resumes_without_consuming_the_cursor() {
    let endpoint = std::env::var("GENNIE_PROBE_WHATSAPP_ENDPOINT").unwrap();
    let harness = source_harness("whatsapp");
    let plugins = harness.module.controller();
    let saved = plugins
        .request(json!({
            "action":"mcp_save","expected_revision":0,"specification":{
                "id":"whatsapp_qa","name":"WhatsApp QA","connection":{"type":"http","url":endpoint,
                    "bearer_token_env_var":"GENNIE_PROBE_WHATSAPP_READER"},
                "timeout_seconds":20
            }
        }))
        .unwrap();
    let connected = plugins
        .request(json!({"action":"mcp_connect","server_id":"whatsapp_qa",
        "expected_revision":saved["server"]["revision"]}))
        .unwrap();
    let ready = plugins.request(json!({"action":"mcp_permissions","server_id":"whatsapp_qa",
        "expected_revision":connected["server"]["revision"],"allowed_tools":["read_whatsapp_messages"],"enabled":true})).unwrap();
    let host = Host {
        guide: None,
        plugins: plugins.clone(),
        execution_available: true,
        bot: None,
        db: harness.state.db.clone(),
    };
    let target = Target::Mcp {
        server_id: "whatsapp_qa".into(),
        tool: "read_whatsapp_messages".into(),
        revision: ready["server"]["revision"].as_i64().unwrap(),
    };
    let arguments = json!({"account_id":"111","phone_number_id":"222","sender":"bsuid:US.fixture"});
    let plan: Monitoring = serde_json::from_value(json!({
        "version":"v1","source":{"name":"WhatsApp Business","scope":"Hilo de QA","identity_field":"id","arguments":arguments},
        "conditions":[{"kind":"important_message","body_field":"body","criteria":"Revisar mensajes ficticios"}],
        "options":["record"],"destination":"activity","share_with_guide":[],"include_existing":true
    })).unwrap();
    let contract = host.prepare_monitoring(&target, &arguments).unwrap();
    assert!(contract.incremental);
    assert_eq!(contract.fields, ["body", "id", "sent_at"]);
    let read = |requested| {
        let Read::Observed(batch) = host
            .observe(&target, &arguments, &plan, requested, true)
            .unwrap()
        else {
            panic!("La fuente no devolvió un resultado incremental");
        };
        assert_eq!(batch.identity, Identity::Stable);
        batch
    };
    let first = read(None);
    assert_eq!(first.rows.len(), 50);
    assert_eq!(first.rows[0].fields["body"], "Ficticio");
    let Coverage::Delta { next: first_cursor } = first.coverage else {
        panic!("Falta el cursor de la primera lectura");
    };
    plugins
        .request(json!({"action":"mcp_disconnect","server_id":"whatsapp_qa"}))
        .unwrap();
    let second = read(Some(&first_cursor));
    assert_eq!(second.rows.len(), 1);
    assert_eq!(second.rows[0].fields["id"], "wamid.50");
    let reread = read(Some(&first_cursor));
    assert_eq!(reread.coverage, second.coverage);
    assert_eq!(reread.rows[0].fields, second.rows[0].fields);
    let Coverage::Delta { next: confirmed } = second.coverage else {
        panic!("Falta el cursor tras reconectar");
    };
    assert!(read(Some(&confirmed)).rows.is_empty());
    assert_eq!(
        harness
            .state
            .db
            .with_connection(|db| Ok(db.query_row(
                "SELECT count(*) FROM plugin_mcp_attempts",
                [],
                |row| row.get::<_, u32>(0)
            )?))
            .unwrap(),
        0
    );
}

#[test]
#[ignore = "Usa el CLI Codex instalado, MCP stdio y contador propios; sin autenticación ni inferencia"]
fn installed_scheduler_mcp_executes_once_and_does_not_repeat_a_lost_response() {
    let root = std::env::temp_dir().join(format!(
        "gennie-scheduled-mcp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let script = root.join("server.py");
    let counter = root.join("counter.txt");
    std::fs::write(&counter, "0").unwrap();
    std::fs::write(&script,r#"import sys,json,os
from pathlib import Path
counter=Path(sys.argv[1])
for line in sys.stdin:
 r=json.loads(line);i=r.get('id');m=r.get('method')
 if i is None:continue
 if m=='initialize':v={'protocolVersion':'2025-06-18','capabilities':{'tools':{}},'serverInfo':{'name':'own-counter','version':'1'}}
 elif m=='tools/list':v={'tools':[{'name':'increment','description':'Incrementa solo el contador ficticio de esta prueba','inputSchema':{'type':'object','properties':{'lose_response':{'type':'boolean'}},'additionalProperties':False}}]}
 elif m=='tools/call':
  count=int(counter.read_text())+1;counter.write_text(str(count))
  if r['params']['arguments'].get('lose_response'):os._exit(0)
  v={'content':[{'type':'text','text':'Contador actualizado'}],'structuredContent':{'count':count},'isError':False}
 else:v={}
 print(json.dumps({'jsonrpc':'2.0','id':i,'result':v}),flush=True)
"#).unwrap();
    let db = Database::open(&root.join("fixture.sqlite3"), 1000).unwrap();
    db.migrate("events", AssignmentsModule.migrations())
        .unwrap();
    let browser = gennie_browser::BrowserModule::default();
    let helper = std::env::current_exe().unwrap();
    let module = gennie_plugins::PluginsModule::new(
        db.clone(),
        browser.controller(),
        Arc::new(NoBuild),
        gennie_plugins::AgentSettings::shared(Arc::new(|| Ok(gennie_llm::Settings::default()))),
        helper,
        root.join("builds"),
    );
    db.migrate(module.migration_namespace(), module.migrations())
        .unwrap();
    let state = AppState {
        db: db.clone(),
        config: Arc::new(gennie_config::Config {
            database_path: root.join("fixture.sqlite3"),
            db_busy_timeout_ms: 1000,
        }),
        shutdown: Shutdown::default(),
    };
    module.start(&state).unwrap();
    let plugins = module.controller();
    let store = Store::new(db.clone());
    let runner = Runner::start(
        store.clone(),
        Arc::new(Host {
            guide: None,
            plugins: plugins.clone(),
            execution_available: true,
            bot: None,
            db: db.clone(),
        }),
        &root.join("scheduler.lock"),
    )
    .unwrap();
    let mut harness = Harness {
        root: root.clone(),
        runner: Some(runner),
        module,
        state,
    };
    let controller = harness.runner.as_ref().unwrap().controller();
    let saved=plugins.request(json!({"action":"mcp_save","expected_revision":0,"specification":{"id":"own_counter","name":"Contador ficticio","connection":{"type":"stdio","command":"python3","args":["-u",script,counter],"env_vars":[]},"timeout_seconds":10}})).unwrap();
    let connected=plugins.request(json!({"action":"mcp_connect","server_id":"own_counter","expected_revision":saved["server"]["revision"]})).unwrap();
    let ready=plugins.request(json!({"action":"mcp_permissions","server_id":"own_counter","expected_revision":connected["server"]["revision"],"allowed_tools":["increment"],"enabled":true})).unwrap();
    let revision = ready["server"]["revision"].as_i64().unwrap();
    for (index, lose) in [false, true].into_iter().enumerate() {
        let now = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap();
        let document=serde_json::from_value(json!({"title":"Contador de prueba","description":"Modificar solo el contador temporal autorizado","kind":"one_time","priority":"normal","status":"active","timezone":"Etc/UTC","notify_at":utc(now+3).unwrap(),"method":{"plugin_id":"mcp:own_counter","functions":["increment"]},"authorization":{"scope":"Incrementar una vez el contador ficticio propio","allowed_routes":["mcp"]}})).unwrap();
        let row = store.create(&format!("fixture-{index}"), document).unwrap();
        let request = Configure {
            contextual_notice: false,
            delivery: None,
            assignment: Reference {
                id: row.id,
                instance_id: row.instance_id,
                revision: row.revision,
            },
            expected_policy_revision: 0,
            trigger: Trigger::Delivery,
            dst: DstPolicy {
                repeated: RepeatedTime::Earlier,
                missing: MissingTime::Skip,
            },
            target: Target::Mcp {
                server_id: "own_counter".into(),
                tool: "increment".into(),
                revision,
            },
            arguments: json!({"lose_response":lose}),
            misfire: Misfire::RunLatest,
            max_lateness_minutes: 1,
            until: None,
            enabled: true,
        };
        let policy = controller
            .request(json!({"action":"configure","configuration":request}))
            .unwrap();
        let id = policy["id"].as_str().unwrap();
        let deadline = Instant::now() + Duration::from_secs(12);
        let mut terminal = false;
        while Instant::now() < deadline {
            let runs = controller
                .request(json!({"action":"runs","policy_id":id}))
                .unwrap();
            if let Some(run) = runs["runs"].as_array().unwrap().first() {
                let state = run["state"].as_str().unwrap();
                if matches!(state, "succeeded" | "uncertain") {
                    assert_eq!(state, if lose { "uncertain" } else { "succeeded" });
                    terminal = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        assert!(
            terminal,
            "La ejecución no terminó dentro del plazo de la sonda"
        );
        assert_eq!(
            std::fs::read_to_string(&counter).unwrap(),
            (index + 1).to_string()
        );
        if lose {
            let result = controller
                .request(json!({"action":"list","assignment_id":row.id}))
                .unwrap();
            assert_eq!(result["policies"][0]["state"], "review_required");
            assert_eq!(result["policies"][0]["enabled"], false);
        }
    }
    harness.runner.as_ref().unwrap().request_stop();
    harness.module.stop(&harness.state).unwrap();
    harness.runner.as_mut().unwrap().join().unwrap();
    store.recover_executions().unwrap();
    assert_eq!(std::fs::read_to_string(&counter).unwrap(), "2");
    db.with_connection(|c| {
        assert_eq!(
            c.query_row("SELECT count(*) FROM assignment_execution_runs", [], |r| {
                r.get::<_, i64>(0)
            })?,
            2
        );
        assert_eq!(
            c.query_row("SELECT count(*) FROM plugin_build_jobs", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        Ok(())
    })
    .unwrap();
    eprintln!("scheduler_mcp_effects=2 successful=1 uncertain=1 automatic_replays=0");
}
