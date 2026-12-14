//! Sonda explícita de una sola creación. El lote aporta un directorio nuevo por caso.
use gennie_browser::{BrowserModule, routines};
use gennie_core::{AppModule, AppState, Result};
use gennie_llm::delegation::{Origin, Update};
use gennie_plugins::{AgentSettings, BuildJournal, PluginsModule};
use serde_json::{Value, json};
use std::{
    env, fs,
    os::unix::fs::{DirBuilderExt, symlink},
    path::{Path, PathBuf},
    sync::Arc,
};

struct NoChat;
impl BuildJournal for NoChat {
    fn origin(&self) -> Result<i64> {
        Err("Sin conversación".into())
    }
    fn exists(&self, _: i64) -> Result<bool> {
        Ok(false)
    }
    fn target(&self, _: i64) -> Result<Origin> {
        Err("Sin destinatario".into())
    }
    fn deliver(&self, _: &Update) -> Result<()> {
        Err("Entrega no permitida".into())
    }
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let mode = args.next().ok_or("Falta el modo de prueba")?;
    if mode == "--mcp" {
        return gennie_mcp::bridge(Path::new(&args.next().ok_or("Falta el socket")?));
    }
    let fixture = mode == "--local-board";
    let replay = mode == "--replay" || fixture;
    if mode != "--public" && !replay {
        return Err("Usa --public, --replay o --local-board con una carpeta nueva".into());
    }
    let root = PathBuf::from(args.next().ok_or("Falta la carpeta de prueba")?);
    let case: Value = serde_json::from_reader(std::io::stdin().lock())?;
    if fixture {
        let addr: std::net::SocketAddr = case["origin"]
            .as_str()
            .and_then(|url| url.strip_prefix("http://"))
            .ok_or("La prueba manual requiere un servidor de loopback")?
            .parse()?;
        if !addr.ip().is_loopback() || case["id"] != "board" || addr.port() == 0 {
            return Err("La prueba de edición solo admite el tablero local".into());
        }
    }
    fs::DirBuilder::new().mode(0o700).create(&root)?;
    let database_path = root.join("test.sqlite3");
    let state = AppState {
        db: gennie_db::Database::open(&database_path, 500)?,
        config: Arc::new(gennie_config::Config {
            database_path,
            db_busy_timeout_ms: 500,
        }),
        shutdown: Default::default(),
    };
    let runtime = "runtime-patchright-1.64.2";
    let installed = PathBuf::from(env::var_os("HOME").ok_or("Falta HOME")?)
        .join("Library/Application Support/Gennie/browser");
    let storage = root.join("browser");
    fs::create_dir(&storage)?;
    for entry in [runtime, "browsers"] {
        symlink(installed.join(entry), storage.join(entry))?;
    }
    let browser = BrowserModule::new(storage.clone()).with_database(state.db.clone());
    let traces = gennie_employees::traces::Traces::default();
    let plugins = PluginsModule::with_traces(
        state.db.clone(),
        browser.controller(),
        Arc::new(NoChat),
        AgentSettings::shared(Arc::new(|| Ok(Default::default()))),
        env::current_exe()?,
        root.join("builds"),
        traces.clone(),
    )
    .without_legacy_web();
    let modules: &[&dyn AppModule] = &[
        &gennie_llm::LlmModule::default(),
        &gennie_presence::PresenceModule::default(),
        &gennie_employees::EmployeesModule,
        &browser,
        &plugins,
    ];
    for module in modules {
        state
            .db
            .migrate(module.migration_namespace(), module.migrations())?;
    }
    browser.start(&state)?;
    browser.controller().set_automation_allowed(true);
    let result = (|| -> Result<()> {
        plugins.start(&state)?;
        let api = plugins.controller();
        let id = &case["id"];
        let response = if replay {
            let saved = api.request(
                json!({"action":"script_save","expected_revision":0,"bundle":case["bundle"]}),
            )?;
            if saved["bundle"] != case["bundle"] || saved["revision"] != 1 {
                return Err("La importación cambió el paquete".into());
            }
            saved
        } else {
            api.request(
                json!({"action":"script_generate_boss","id":id,"objective":case["objective"]}),
            )?
        };
        fs::write(
            root.join(if replay {
                "import.json"
            } else {
                "generation.json"
            }),
            serde_json::to_vec_pretty(&response)?,
        )?;
        if !replay && response["status"] != "saved" {
            return Err("Sin paquete".into());
        }
        let stored = api.request(json!({"action":"script_get","id":id}))?;
        if stored["bundle"] != response["bundle"] || stored["generation"] != response["generation"]
        {
            return Err("La lectura del catálogo difiere de lo guardado".into());
        }
        let bundle = routines::decode(&serde_json::to_vec(&stored["bundle"])?)?;
        if bundle.origin != case["origin"] {
            return Err("Origen distinto al solicitado".into());
        }
        if fixture {
            // Solo la aplicación de prueba local. El resto de la sonda conserva read_only.
            let mut runs = vec![];
            for args in case["inputs"]
                .as_array()
                .ok_or("Faltan entradas del tablero")?
            {
                let result = api.request(json!({
                    "action":"script_run","id":id,"key":stored["key"],
                    "expected_revision":stored["revision"],"function":"renombrar","arguments":args
                }))?;
                runs.push(result);
            }
            let history = api.request(json!({"action":"script_get","id":id}))?;
            fs::write(root.join("runs.json"), serde_json::to_vec_pretty(&runs)?)?;
            fs::write(
                root.join("history.json"),
                serde_json::to_vec_pretty(&history["history"])?,
            )?;
            return Ok(());
        }
        if let Some(invalid) = case["invalid"].as_array() {
            let mut rejected = 0;
            for f in &bundle.functions {
                for args in invalid {
                    if routines::validate_saved_arguments(&f.parameters, args).is_ok() {
                        return Err("La validación previa aceptó una entrada inválida".into());
                    }
                    rejected += 1;
                }
            }
            fs::write(
                root.join("validation.json"),
                json!({"rejected":rejected}).to_string(),
            )?;
        }
        let mut runs = vec![];
        for f in bundle.functions {
            for args in case["inputs"].as_array().ok_or("Faltan pruebas")? {
                routines::validate_saved_arguments(&f.parameters, args)?;
                let mut steps = vec![];
                let result = routines::execute(
                    &browser.controller(),
                    &bundle.origin,
                    &f.source,
                    args.clone(),
                    Default::default(),
                    routines::ExecutionOptions {
                        collect_evidence: false,
                        read_only: true,
                    },
                    Some(&mut |s| steps.push(s.to_owned())),
                );
                let mut run = json!({"function":f.name,"args":args,"steps":steps});
                match result {
                    Ok(out) => run["data"] = out.result["data"].clone(),
                    Err(error) => run["error"] = json!(error.to_string()),
                }
                runs.push(run);
                fs::write(root.join("runs.json"), serde_json::to_vec_pretty(&runs)?)?;
            }
        }
        if runs.is_empty() || runs.iter().any(|run| run.get("error").is_some()) {
            return Err("Una o más ejecuciones fallaron. Consulta runs.json".into());
        }
        if !replay && response["generation"]["check"]["status"] != "match" {
            return Err("El Boss no confirmó todas las funciones".into());
        }
        Ok(())
    })();
    let stop = plugins.stop(&state);
    let closed = browser.stop(&state);
    state.db.close()?;
    fs::write(
        root.join("trace.json"),
        serde_json::to_vec(&json!({
            "boss":traces.for_employee("ca2web_boss"),"builder":traces.for_employee("ca2web")
        }))?,
    )?;
    closed?;
    // Perfil temporal creado por esta sonda. Los enlaces a la instalación no se siguen.
    fs::remove_dir_all(storage)?;
    stop?;
    result
}
