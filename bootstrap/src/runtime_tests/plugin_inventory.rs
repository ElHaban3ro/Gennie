//! Inventario del host real, sin cuenta, inferencia ni transporte externo.
use super::*;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    time::Duration,
};

fn rpc(socket: &std::path::Path, request: Value) -> Value {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    serde_json::to_writer(&mut stream, &request).unwrap();
    stream.write_all(b"\n").unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

#[test]
fn bot_mcp_inventory_is_independent_of_browser_and_assignments() {
    for (llm, plugins) in [(true, true), (true, false), (false, true), (false, false)] {
        let fixture = Fixture::new();
        fixture.seed_selection();
        let db = Database::open(&fixture.config.database_path, 500).unwrap();
        db.with_connection(|c| {
            c.execute("UPDATE modules SET active=?1 WHERE name='llm'", [llm])?;
            c.execute(
                "UPDATE modules SET active=?1 WHERE name='plugins'",
                [plugins],
            )?;
            Ok(())
        })
        .unwrap();
        db.close().unwrap();
        let mut backend = fixture.open();
        let launch = backend.mcp.as_ref().unwrap().launch();
        let list = rpc(
            &launch.socket,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        );
        let names = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(names.contains("plugin_mcp_catalog"), llm && plugins);
        assert_eq!(names.contains("plugin_mcp_run"), llm && plugins);
        assert!(!names.contains("plugin_build_start"));
        assert!(
            !names
                .iter()
                .any(|n| n.starts_with("browser_") || n.starts_with("assignments_"))
        );
        if llm && plugins {
            let specification = json!({"id":"inventory_fixture","name":"Fuente sintética","connection":{"type":"http","url":"https://fixture.invalid/mcp"},"timeout_seconds":1});
            backend.plugins.request(json!({"action":"mcp_save","expected_revision":0,"specification":specification})).unwrap();
            let definitions = json!({"echo":{"name":"echo","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"],"additionalProperties":false}}});
            // Catálogo guardado ficticio: la prueba no descubre ni conecta esa URL.
            backend.state.db.with_connection(|c| {
                c.execute("UPDATE plugin_mcp_sources SET enabled=1,tools=?1,allowed_tools='[\"echo\"]' WHERE id='inventory_fixture'",[definitions.to_string()])?;
                Ok(())
            }).unwrap();
            let catalogue = rpc(
                &launch.socket,
                json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"plugin_mcp_catalog","arguments":{"action":"get","server_id":"inventory_fixture"}}}),
            );
            assert_eq!(catalogue["result"]["isError"], false);
            assert_eq!(
                catalogue["result"]["structuredContent"]["server"]["tools"]["echo"]["name"],
                "echo"
            );
            let rejected = rpc(
                &launch.socket,
                json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"plugin_mcp_run","arguments":{"server_id":"inventory_fixture","tool":"echo","expected_revision":1,"arguments":{}}}}),
            );
            assert_eq!(
                rejected["result"]["structuredContent"]["status"],
                "invalid_arguments"
            );
            assert_eq!(rejected["result"]["structuredContent"]["executed"], false);
        }
        backend
            .state
            .db
            .with_connection(|c| {
                for table in [
                    "assignments",
                    "plugin_mcp_attempts",
                    "plugin_build_jobs",
                    "codex_conversation",
                    "presence_history",
                ] {
                    let count: i64 =
                        c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
                    assert_eq!(count, 0);
                }
                Ok(())
            })
            .unwrap();
        backend.close().unwrap();
        assert!(!launch.socket.exists());
    }
}

#[test]
fn web_plugin_creation_is_exposed_without_assignments() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute(
            "UPDATE modules SET active=1 WHERE name IN ('llm','plugins','browser')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();

    let mut backend = fixture.open();
    let launch = backend.mcp.as_ref().unwrap().launch();
    assert!(
        launch
            .tool_names
            .iter()
            .any(|name| name == "plugin_build_start")
    );
    assert!(
        !launch
            .tool_names
            .iter()
            .any(|name| name.starts_with("assignments_"))
    );
    backend.close().unwrap();
}

fn current_backend(fixture: &Fixture, assignments: bool) -> Backend {
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute(
            "UPDATE modules SET active=1 WHERE name IN ('llm','plugins','browser')",
            [],
        )?;
        c.execute(
            "UPDATE modules SET active=?1 WHERE name='assignments'",
            [assignments],
        )?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    Backend::open_backend(
        fixture.config.clone(),
        std::env::current_exe().unwrap().to_str().unwrap(),
        gennie_config::Secrets::default(),
        false,
        false,
    )
    .unwrap()
}

fn saved_script(backend: &Backend) -> Value {
    backend.plugins.request(json!({"action":"script_save","expected_revision":0,"bundle":{
        "format":"lab-js-v1","id":"demo","name":"Tablero","description":"Prueba local","origin":"https://example.test",
        "functions":[{"name":"read","description":"Lectura","parameters":{"limit":{"type":"integer","minimum":1,"maximum":3}},
            "source":"return {total:args.limit+40};"},
            {"name":"edit","description":"Cambio","parameters":{},"source":"await browser.click({selector:'button'});"},
            {"name":"track","description":"Seguimiento","monitoring":{"fields":["id","title"],"identity_field":"id"},
             "parameters":{"complete":{"type":"boolean"}},"source":"return {items:[{id:1,title:'Ejemplo'}],complete:args.complete};"}]
    }})).unwrap()
}

fn call_tool(backend: &Backend, name: &str, input: Value) -> Value {
    let socket = backend.mcp.as_ref().unwrap().launch().socket;
    rpc(&socket,json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":name,"arguments":input}}))["result"].clone()
}

#[test]
fn script_tools_obey_the_chat_permissions_and_keep_code_private() {
    let fixture = Fixture::new();
    let mut backend = current_backend(&fixture, false);
    let launch = backend.mcp.as_ref().unwrap().launch();
    for tool in [
        "plugin_script_catalog",
        "plugin_script_run",
        "plugin_script_build",
        "plugin_script_status",
    ] {
        assert!(launch.tool_names.iter().any(|name| name == tool));
    }
    assert!(
        !launch
            .tool_names
            .iter()
            .any(|name| name.starts_with("assignments_") || name == "plugin_build_start")
    );
    let saved = saved_script(&backend);
    assert_eq!(
        call_tool(&backend, "plugin_script_catalog", json!({}))["isError"],
        true
    );
    append_conversation(&backend, "script-chat", "Prueba");
    *backend.test_invocation.lock().unwrap() = Some("script-chat".into());
    let detail = call_tool(
        &backend,
        "plugin_script_catalog",
        json!({"plugin_id":"demo"}),
    );
    assert_eq!(detail["isError"], false, "{detail}");
    let plugin = &detail["structuredContent"]["plugin"];
    assert_eq!(plugin["key"], saved["key"]);
    assert_eq!(plugin["functions"][0]["verified"], false);
    assert!(!detail.to_string().contains("args.limit"));
    let mut input = json!({"plugin_id":"demo","function_name":"read","key":saved["key"],"expected_revision":1,"arguments":{"limit":4}});
    let result = call_tool(&backend, "plugin_script_run", input.clone());
    assert_eq!(
        result["structuredContent"]["status"], "invalid_arguments",
        "{result}"
    );
    assert_eq!(result["structuredContent"]["executed"], false);
    input["arguments"] = json!({"limit":2});
    input["key"] = json!(999);
    assert_eq!(
        call_tool(&backend, "plugin_script_run", input.clone())["structuredContent"]["status"],
        "revision_conflict"
    );
    let invalid = json!({"plugin_id":"demo","function_name":"edit","key":saved["key"],"expected_revision":1,"arguments":{"unknown":true}});
    assert_eq!(
        call_tool(&backend, "plugin_script_run", invalid)["structuredContent"]["status"],
        "invalid_arguments"
    );
    let mut employee = gennie_employees::load_by_id(&backend.state.db, "gennie").unwrap();
    employee.local_actions = false;
    gennie_employees::save(&backend.state.db, &employee).unwrap();
    assert_eq!(
        call_tool(&backend, "plugin_script_run", input)["isError"],
        true
    );
    assert_eq!(
        call_tool(&backend, "plugin_script_catalog", json!({}))["isError"],
        true
    );
    assert_eq!(
        backend
            .plugins
            .request(json!({"action":"script_get","id":"demo"}))
            .unwrap()["history"],
        json!([])
    );
    backend.close().unwrap();
}

#[test]
#[ignore = "Deno real, sin red, perfiles de prueba y una ejecución del calendario local"]
fn script_tools_and_assignment_runner_share_the_same_verified_revision() {
    use std::time::{Instant, SystemTime, UNIX_EPOCH};
    let fixture = Fixture::new();
    let mut backend = current_backend(&fixture, true);
    let saved = saved_script(&backend);
    let key = saved["key"].clone();
    append_conversation(&backend, "script-calendar", "Prueba");
    *backend.test_invocation.lock().unwrap() = Some("script-calendar".into());
    let names = backend.mcp.as_ref().unwrap().launch().tool_names;
    assert!(names.iter().any(|s| s == "assignments_prepare"));
    assert!(names.iter().any(|s| s == "assignments_construction_status"));
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let document=serde_json::from_value(json!({"title":"Consulta","description":"Leer el tablero local","kind":"one_time",
        "priority":"normal","status":"active","timezone":"Etc/UTC","notify_at":gennie_assignments::schedule::utc(now+4).unwrap(),
        "method":{"plugin_id":"demo","functions":["read"]},"applications":[{"name":"Tablero","kind":"web","url":"https://example.test/list"}],
        "authorization":{"scope":"Consultar el tablero","allowed_routes":["web"]}})).unwrap();
    let row = backend.assignments.create("script-demo", document).unwrap();
    let resolution = || {
        backend
            .assignments
            .get(row.id)
            .unwrap()
            .method_resolution
            .unwrap()
    };
    assert_eq!(resolution()["routes"][0]["status"], "verification_required");
    let target =
        json!({"kind":"script","plugin_id":"demo","key":key,"revision":1,"function":"read"});
    let config = json!({"action":"configure","configuration":{
        "assignment":{"id":row.id,"instance_id":row.instance_id,"revision":row.revision},
        "expected_policy_revision":0,"trigger":"delivery","target":target,"arguments":{"limit":2},
        "dst":{"repeated":"earlier","missing":"skip"},"misfire":"run_latest","max_lateness_minutes":1,"enabled":true
    }});
    let executor = backend.execution_control.as_ref().unwrap();
    assert!(executor.request(config.clone()).is_err());
    let input = json!({"plugin_id":"demo","key":key,"expected_revision":1,"function_name":"read","arguments":{"limit":1}});
    let result = call_tool(&backend, "plugin_script_run", input.clone());
    assert_eq!(result["structuredContent"]["data"]["total"], 41, "{result}");
    let resolution = resolution();
    assert_eq!(resolution["status"], "ready");
    assert_eq!(resolution["selected"]["target"], target);
    assert_eq!(resolution["execution_enabled"], false);
    let mut mismatch = row.document.clone();
    mismatch.applications[0].url = Some("https://other.test/".into());
    let other = backend
        .assignments
        .create("script-other", mismatch)
        .unwrap();
    assert_eq!(
        backend
            .assignments
            .get(other.id)
            .unwrap()
            .method_resolution
            .unwrap()["routes"][0]["status"],
        "origin_mismatch"
    );
    let mut wrong = config.clone();
    wrong["configuration"]["assignment"] =
        json!({"id":other.id,"instance_id":other.instance_id,"revision":other.revision});
    assert!(
        executor
            .request(wrong)
            .unwrap_err()
            .to_string()
            .contains("origen")
    );
    let policy = executor.request(config).unwrap();
    let id = policy["id"].clone();
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let rows = executor
            .request(json!({"action":"runs","policy_id":id}))
            .unwrap();
        if rows["runs"][0]["state"] == "succeeded" {
            break;
        }
        assert!(Instant::now() < deadline, "{rows}");
        std::thread::sleep(Duration::from_millis(100));
    }
    let detail = backend
        .plugins
        .request(json!({"action":"script_get","id":"demo"}))
        .unwrap();
    assert_eq!(detail["history"].as_array().unwrap().len(), 2);
    let mut edit = input.clone();
    edit["function_name"] = json!("edit");
    edit["arguments"] = json!({});
    let blocked = call_tool(&backend, "plugin_script_run", edit);
    assert_eq!(
        blocked["structuredContent"]["status"], "execution_failed",
        "{blocked}"
    );
    assert!(
        blocked["structuredContent"]["error"]
            .as_str()
            .unwrap()
            .contains("solo permite operaciones de lectura")
    );
    let mut track = input.clone();
    track["function_name"] = json!("track");
    for complete in [false, true] {
        track["arguments"] = json!({"complete":complete});
        let output = call_tool(&backend, "plugin_script_run", track.clone());
        assert_eq!(output["structuredContent"]["truncated"], !complete);
        let proof = backend
            .plugins
            .assignment_script(&track, true, false)
            .unwrap();
        assert_eq!(
            proof["status"],
            if complete {
                "ready"
            } else {
                "verification_required"
            }
        );
    }
    let history = backend
        .plugins
        .request(json!({"action":"script_get","id":"demo"}))
        .unwrap();
    assert_eq!(history["history"][1]["status"], "incomplete");
    let contract = backend
        .plugins
        .assignment_script(&track, true, false)
        .unwrap();
    assert_eq!(contract["monitoring_tracking"]["key"], "id");
    assert_eq!(contract["monitoring_fields"], json!(["id", "title"]));
    {
        use gennie_assignments::{
            execution::Runtime,
            monitoring::observations::{Coverage, Read},
        };
        let host = crate::executions::Host {
            plugins: backend.plugins.clone(),
            db: backend.state.db.clone(),
            execution_available: true,
            bot: None,
            guide: None,
        };
        let mut monitoring = row.document.clone();
        monitoring.method.as_mut().unwrap().functions = vec!["read".into(), "track".into()];
        let catalogue = backend.plugins.script_catalogue(&["demo".into()]).unwrap();
        for field in ["deadline", "title"] {
            monitoring.monitoring=Some(serde_json::from_value(json!({
                "version":"v1","source":{"name":"Tablero","scope":"Consultar el tablero","identity_field":"id","arguments":{"complete":true}},
                "conditions":[{"kind":"changed","field":field}],"options":["record"],"destination":"activity","share_with_guide":[]
            })).unwrap());
            let resolved = gennie_assignments::resolve_method(&monitoring, &catalogue).unwrap();
            assert_eq!(
                resolved["routes"][0]["status"],
                "reading_contract_unavailable"
            );
            if field == "deadline" {
                assert!(resolved["selected"].is_null());
                continue;
            }
            assert_eq!(resolved["selected"]["function"], "track");
            let target = serde_json::from_value(resolved["selected"]["target"].clone()).unwrap();
            let plan = monitoring.monitoring.as_ref().unwrap();
            for complete in [false, true] {
                let read = host
                    .observe(&target, &json!({"complete":complete}), plan, None, false)
                    .unwrap();
                let Read::Observed(batch) = read else {
                    panic!("Faltó la lectura de seguimiento")
                };
                if complete {
                    assert!(matches!(batch.coverage, Coverage::Complete));
                    assert_eq!(batch.rows.len(), 1);
                } else {
                    assert!(matches!(batch.coverage, Coverage::Incomplete));
                    assert!(batch.rows.is_empty());
                }
            }
        }
    }
    let updated=backend.plugins.request(json!({"action":"script_save","key":key,"expected_revision":1,"id":"demo","bundle":saved["bundle"]})).unwrap();
    assert_eq!(
        backend
            .plugins
            .assignment_script(&input, true, false)
            .unwrap()["status"],
        "revision_conflict"
    );
    assert_eq!(
        backend
            .assignments
            .get(row.id)
            .unwrap()
            .method_resolution
            .unwrap()["routes"][0]["status"],
        "verification_required"
    );
    backend.plugins.request(json!({"action":"script_delete","id":"demo","key":key,"expected_revision":updated["revision"]})).unwrap();
    assert_ne!(saved_script(&backend)["key"], key);
    assert_eq!(
        backend
            .plugins
            .assignment_script(&input, false, false)
            .unwrap()["status"],
        "revision_conflict"
    );
    backend.close().unwrap();
}

#[test]
fn script_tools_chat_boss_job_is_idempotent_and_rechecks_the_chat_before_planning() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute(
            "UPDATE modules SET active=1 WHERE name IN ('llm','plugins','browser')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();

    // La fixture histórica conserva la cola sin arrancar al planificador.
    let mut backend = fixture.open();
    prevent_delegation_inference(&backend.state.db);
    append_conversation(&backend, "job-first", "Preparar");
    *backend.test_invocation.lock().unwrap() = Some("job-first".into());
    let tools = gennie_plugins::script_tools(backend.plugins.clone());
    let call = |name: &str, input| {
        let tool = tools.iter().find(|t| t.definition["name"] == name).unwrap();
        (tool.call)(input, Default::default())
    };
    let build = "plugin_script_build";
    let status = "plugin_script_status";
    let mut input = json!({"plugin_id":"tasks","origin":"https://example.test","request_key":"first","objective":"Consultar tareas ficticias"});
    for id in ["ca2web_boss", "ca2web"] {
        let mut employee = gennie_employees::load_by_id(&backend.state.db, id).unwrap();
        employee.enabled = false;
        let mut employee = gennie_employees::save(&backend.state.db, &employee).unwrap();
        assert!(call(build, input.clone()).is_err());
        employee.enabled = true;
        gennie_employees::save(&backend.state.db, &employee).unwrap();
    }
    let job = call(build, input.clone()).unwrap();
    assert_eq!(job["status"], "queued");
    assert_eq!(call(build, input.clone()).unwrap(), job);
    let id = job["job_id"].as_i64().unwrap();
    assert!(backend.plugins.boss_job(id).is_err());
    input["objective"] = json!("Otro objetivo");
    assert!(call(build, input.clone()).is_err());
    input["request_key"] = json!("second");
    assert!(call(build, input).is_err());
    let query = json!({"job_id":id});
    assert_eq!(call(status, query.clone()).unwrap(), job);
    append_conversation(&backend, "job-second", "Otro chat");
    *backend.test_invocation.lock().unwrap() = Some("job-second".into());
    assert!(call(status, query).is_err());
    drop(tools);
    backend
        .state
        .db
        .with_connection(|c| {
            assert_eq!(
                c.execute("UPDATE plugin_boss_jobs SET chat_epoch=chat_epoch+1", [])?,
                1
            );
            Ok(())
        })
        .unwrap();
    backend.close().unwrap();
    drop(backend);

    // El worker real debe descartar el contexto caducado antes de contactar a Codex.
    let mut current = Backend::open_backend(
        fixture.config.clone(),
        std::env::current_exe().unwrap().to_str().unwrap(),
        gennie_config::Secrets::default(),
        false,
        false,
    )
    .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let state = current
            .state
            .db
            .with_connection(|c| {
                Ok(c.query_row(
                    "SELECT status FROM plugin_boss_jobs WHERE id=?1",
                    [id],
                    |r| r.get::<_, String>(0),
                )?)
            })
            .unwrap();
        if state == "blocked" {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{state}");
        std::thread::sleep(Duration::from_millis(30));
    }
    current.close().unwrap();
}

#[test]
fn script_tools_activate_only_the_verified_function_of_a_partial_plugin_from_chat() {
    use std::time::{SystemTime, UNIX_EPOCH};
    let fixture = Fixture::new();
    let mut backend = current_backend(&fixture, true);
    saved_script(&backend);
    append_conversation(&backend, "partial-chat", "Consultar");
    *backend.test_invocation.lock().unwrap() = Some("partial-chat".into());
    // Simula el recibo previo del Boss. La fecha futura evita entregas del bot.
    let generation = json!({"builder":"ca2web_boss","check":{"status":"partial"},"planning_activity":["PRIVATE"],
        "functions":[{"name":"read","included":true,"check":{"status":"match"}},
        {"name":"edit","included":true,"check":{"status":"inconclusive"}},
        {"name":"track","included":true,"check":{"status":"match"}}]});
    backend
        .state
        .db
        .with_connection(|c| {
            c.execute(
                "UPDATE plugin_scripts SET generation=?1 WHERE id='demo'",
                [generation.to_string()],
            )?;
            Ok(())
        })
        .unwrap();
    let detail = call_tool(
        &backend,
        "plugin_script_catalog",
        json!({"plugin_id":"demo"}),
    );
    let functions = &detail["structuredContent"]["plugin"]["functions"];
    assert!(!detail.to_string().contains("PRIVATE"));
    assert_eq!(functions[0]["verified"], true);
    assert_eq!(functions[1]["verified"], false);
    assert_eq!(functions[2]["verified"], false);
    let mut replayed = generation.clone();
    replayed["functions"][2]["monitoring_replayed"] = json!(true);
    backend
        .state
        .db
        .with_connection(|c| {
            c.execute(
                "UPDATE plugin_scripts SET generation=?1 WHERE id='demo'",
                [replayed.to_string()],
            )?;
            Ok(())
        })
        .unwrap();
    let catalogue = backend.plugins.script_catalogue(&["demo".into()]).unwrap();
    assert_eq!(catalogue[0]["functions"][2]["verified"], true);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let document=serde_json::from_value(json!({"title":"Revisar","description":"Consultar el tablero","kind":"one_time",
        "priority":"normal","status":"active","timezone":"Etc/UTC","notify_at":gennie_assignments::schedule::utc(now+3600).unwrap(),
        "method":{"plugin_id":"demo","functions":["edit","read"]},"applications":[{"name":"Tablero","kind":"web","url":"https://example.test/list"}],
        "authorization":{"scope":"Revisar el tablero","allowed_routes":["web"]}})).unwrap();
    let record = backend
        .assignments
        .create("script-partial", document)
        .unwrap();
    let resolution = backend
        .assignments
        .get(record.id)
        .unwrap()
        .method_resolution
        .unwrap();
    assert_eq!(resolution["selected"]["target"], functions[0]["target"]);
    let mut activate = json!({"assignment":{"id":record.id,"instance_id":record.instance_id,"revision":record.revision},
        "expected_policy_revision":0,"target":functions[1]["target"],"arguments":{}});
    assert_eq!(
        call_tool(&backend, "assignments_execution_activate", activate.clone())["isError"],
        true
    );
    activate["target"] = functions[0]["target"].clone();
    activate["arguments"] = json!({"limit":2});
    let receipt = call_tool(&backend, "assignments_execution_activate", activate);
    assert_eq!(
        receipt["structuredContent"]["execution_activated"], true,
        "{receipt}"
    );
    assert_eq!(receipt["structuredContent"]["state"], "active");
    let list = call_tool(
        &backend,
        "assignments_execution_policies",
        json!({"assignment_id":record.id}),
    );
    assert_eq!(
        list["structuredContent"]["policies"][0]["target"], functions[0]["target"],
        "{list}"
    );
    assert_eq!(
        backend
            .plugins
            .request(json!({"action":"script_get","id":"demo"}))
            .unwrap()["history"],
        json!([])
    );
    backend.close().unwrap();
}

#[test]
fn boss_inconclusive_result_survives_restart_without_duplicates_or_redirects() {
    let fixture = Fixture::new();
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute(
            "UPDATE modules SET active=1 WHERE name IN ('llm','plugins','browser')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    let mut backend = fixture.open();
    prevent_delegation_inference(&backend.state.db);
    let original: i64 = append_conversation(&backend, "boss-saved", "Preparar")
        .parse()
        .unwrap();
    let tools = gennie_plugins::script_tools(backend.plugins.clone());
    let build = tools
        .iter()
        .find(|t| t.definition["name"] == "plugin_script_build")
        .unwrap();
    for (thread, plugin) in [("boss-saved", "tasks"), ("boss-expired", "notes")] {
        if plugin == "notes" {
            append_conversation(&backend, thread, "Otra solicitud");
        }
        *backend.test_invocation.lock().unwrap() = Some(thread.into());
        let input = json!({"plugin_id":plugin,"origin":"https://example.test","request_key":"first","objective":"Consultar listas"});
        (build.call)(input, Default::default()).unwrap();
    }
    drop(tools);
    backend.state.db.with_connection(|c|{
        c.execute("UPDATE plugin_boss_jobs SET status='saved',generation=?1",[json!({"check":{"status":"inconclusive"}}).to_string()])?;
        c.execute("UPDATE presence_conversations SET delivery_epoch=delivery_epoch+1 WHERE provider_thread_id='boss-expired'",[])?;
        Ok(())
    }).unwrap();
    backend.close().unwrap();
    drop(backend);
    for pass in 0..2 {
        let mut current = Backend::open_backend(
            fixture.config.clone(),
            std::env::current_exe().unwrap().to_str().unwrap(),
            gennie_config::Secrets::default(),
            false,
            false,
        )
        .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            let done = current
                .state
                .db
                .with_connection(|c| {
                    Ok(c.query_row(
                        "SELECT (SELECT count(*) FROM plugin_boss_notices WHERE accepted=1)=2
                AND (SELECT count(*) FROM llm_delegation_updates WHERE state='discarded')=1
                AND (SELECT count(*) FROM llm_delegation_updates WHERE state='delivered')=1",
                        [],
                        |r| r.get::<_, bool>(0),
                    )?)
                })
                .unwrap();
            if done {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(20));
        }
        current.state.db.with_connection(|c|{
            let (count,chat,text)=c.query_row("SELECT count(*),max(h.conversation_id),max(h.text) FROM presence_history h JOIN presence_delegation_messages d ON d.message_id=h.id WHERE d.source_id='ca2web_boss'",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?)))?;
            assert_eq!((count,chat),(1,original));
            assert!(text.contains("todavía no pude comprobar") && !text.contains("Trabajo") && !text.contains("example.test"));
            // Simula pérdida de la confirmación después de que el bot aceptase el evento.
            if pass==0 {c.execute("UPDATE plugin_boss_notices SET accepted=0",[])?;}
            Ok(())
        }).unwrap();
        current.close().unwrap();
    }
}

#[test]
fn boss_verified_monitoring_resumes_only_the_requested_chat() {
    check_monitoring_request(true);
}

#[test]
fn boss_verified_preparation_does_not_schedule_without_permission() {
    check_monitoring_request(false);
}

fn check_monitoring_request(activate: bool) {
    let fixture = Fixture::new();
    // Preparar la cola sin iniciar el constructor externo.
    fixture.seed_selection();
    let db = Database::open(&fixture.config.database_path, 500).unwrap();
    db.with_connection(|c| {
        c.execute(
            "UPDATE modules SET active=1 WHERE name IN ('llm','plugins','browser','assignments')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    db.close().unwrap();
    let mut backend = fixture.open();
    backend
        .plugins
        .configure_boss_assignments(Arc::new(|_| Ok(())))
        .unwrap();
    prevent_delegation_inference(&backend.state.db);
    let chat = append_conversation(&backend, "watch", "Seguir y avisar")
        .parse()
        .unwrap();
    let origin = gennie_presence::delegation::origin(&backend.state.db, chat)
        .unwrap()
        .unwrap();
    let record=backend.assignments.create("watch",serde_json::from_value(json!({
        "title":"Prueba","description":"Seguir las tareas y avisar","kind":"goal","priority":"normal","status":"active","timezone":"Etc/UTC",
        "preparation":{"interval_minutes":10,"rationale":"Avisar de plazos","steps":[]},
        "applications":[{"name":"Tablero","kind":"web","url":"https://example.test/list"}],
        "authorization":{"scope":"Leer","allowed_routes":["web"]},
        "monitoring":{"version":"v1","source":{"name":"Tablero","scope":"Leer","identity_field":"id","arguments":{}},
        "conditions":[{"kind":"deadline","due_at_field":"due_at","status_field":"status","pending_value":"pending","notify_before_minutes":60}],
        "options":["record","notify_template"],"destination":"chat","share_with_guide":[]}
    })).unwrap()).unwrap();
    let prepared =
        super::super::prepare_boss_assignment(&backend.plugins, &record, Some(&origin)).unwrap();
    assert_eq!(prepared["activation_pending"], false);
    let scheduled =
        super::super::prepare_boss_request(&backend.plugins, &record, Some(&origin), activate)
            .unwrap();
    assert_eq!(scheduled["activation_pending"], activate);
    assert_eq!(scheduled["jobs"], prepared["jobs"]);
    let job = scheduled["jobs"][0]["job_id"].as_i64().unwrap();
    let plugin = scheduled["jobs"][0]["plugin_id"].as_str().unwrap();
    let generation=json!({"builder":"ca2web_boss","check":{"status":"match"},"functions":[{"name":"read","included":true,"check":{"status":"match"},"monitoring_replayed":true}]}).to_string();
    let bundle=json!({"format":"lab-js-v1","id":plugin,"origin":"https://example.test","name":"Tablero","description":"Leer tareas","functions":[{"name":"read","description":"Leer","parameters":{},"monitoring":{"identity_field":"id","fields":["id","due_at","status"]},"source":"return {items:[],complete:true};"}]}).to_string();
    backend
        .state
        .db
        .with_connection(|c| {
            c.execute(
                "INSERT INTO plugin_scripts(id,revision,bundle,generation) VALUES(?1,1,?2,?3)",
                (&plugin, &bundle, &generation),
            )?;
            c.execute(
                "UPDATE plugin_boss_jobs SET status='saved',generation=?1 WHERE id=?2",
                (&generation, job),
            )?;
            Ok(())
        })
        .unwrap();
    append_conversation(&backend, "other-watch", "Otra consulta");
    backend.close().unwrap();
    let mut current = Backend::open_backend(
        fixture.config.clone(),
        std::env::current_exe().unwrap().to_str().unwrap(),
        gennie_config::Secrets::default(),
        false,
        false,
    )
    .unwrap();
    let end = std::time::Instant::now() + Duration::from_secs(4);
    loop {
        let policies = current.assignments.execution_policies(record.id).unwrap();
        if !activate {
            let delivered=current.state.db.with_connection(|c|Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM presence_history WHERE conversation_id=?1 AND text LIKE '%Dejé la programación como estaba%')",
                [chat],|r|r.get::<_,bool>(0))?)).unwrap();
            if delivered {
                assert_eq!(policies["policies"], json!([]));
                assert!(
                    current
                        .assignments
                        .get(record.id)
                        .unwrap()
                        .document
                        .method
                        .is_none()
                );
                break;
            }
        } else if !policies["policies"].as_array().unwrap().is_empty() {
            let p = &policies["policies"][0];
            assert_eq!(p["enabled"], true);
            assert_eq!(p["current"], true);
            assert_eq!(p["configuration"]["delivery"]["conversation_id"], chat);
            assert_eq!(p["configuration"]["target"]["plugin_id"], plugin);
            assert_eq!(p["configuration"]["trigger"], "preparation");
            let delivered=current.state.db.with_connection(|c|Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM presence_history WHERE conversation_id=?1 AND text LIKE '%seguimiento activo%')",
                [chat],|r|r.get::<_,bool>(0))?)).unwrap();
            if delivered {
                let controller = current.execution_control.as_ref().unwrap();
                controller.request(json!({"action":"pause","policy_id":p["id"],"expected_revision":p["revision"]})).unwrap();
                assert!(
                    !super::super::boss_monitoring::activate(
                        &current.state.db,
                        &current.assignments,
                        &current.plugins,
                        controller.clone(),
                        job,
                        &origin
                    )
                    .unwrap()
                );
                let after = current.assignments.execution_policies(record.id).unwrap();
                assert_eq!(after["policies"][0]["enabled"], false);
                assert_eq!(after["policies"].as_array().unwrap().len(), 1);
                break;
            }
        }
        assert!(
            std::time::Instant::now() < end,
            "Sin programación {policies}"
        );
        std::thread::sleep(Duration::from_millis(30));
    }
    current.close().unwrap();
}
