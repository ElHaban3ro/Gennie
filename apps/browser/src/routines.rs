use crate::{Controller, Result};
use gennie_mcp::CallContext;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const FORMAT: &str = "lab-js-v1";
pub const OUTPUT_LIMIT: usize = 256 * 1024;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Bundle {
    pub format: String,
    pub id: String,
    pub name: String,
    pub description: String,
    pub origin: String,
    pub functions: Vec<Routine>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Routine {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitoring: Option<Monitoring>,
    pub source: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Monitoring {
    pub fields: Vec<String>,
    pub identity_field: String,
}

impl Monitoring {
    /// Validación compartida por el banco y el catálogo. No persiste el contenido.
    pub fn collection_ids(&self, data: &Value) -> Result<HashSet<String>> {
        let rows = data["items"]
            .as_array()
            .ok_or("El seguimiento necesita un array items.")?;
        if data["complete"] != true {
            // Solo reenviar campos declarados en el contrato, nunca texto libre del sitio.
            let missing = self
                .fields
                .iter()
                .filter(|field| {
                    rows.iter().any(|row| row.get(*field).is_none())
                        || data["missing_fields"]
                            .as_array()
                            .is_some_and(|names| names.iter().any(|v| v == *field))
                })
                .cloned()
                .collect::<Vec<_>>();
            let reason = if missing.is_empty() {
                "Comprueba la carga, los filtros y el total de filas de cada lista.".to_owned()
            } else {
                format!(
                    "Investiga los campos sin acreditar en las filas o sus fichas: {}.",
                    missing.join(", ")
                )
            };
            return Err(format!(
                "La rutina devolvió cobertura incompleta con {} filas. {reason}",
                rows.len()
            )
            .into());
        }
        let mut ids = HashSet::new();
        for row in rows {
            let id = &row[&self.identity_field];
            if !(id.is_number()
                || id
                    .as_str()
                    .is_some_and(|v| !v.trim().is_empty() && !v.chars().any(char::is_control)))
            {
                return Err("Una fila no tiene una identidad válida.".into());
            }
            if !ids.insert(id.to_string()) {
                return Err("La colección contiene identificadores repetidos.".into());
            }
            if let Some(field) = self.fields.iter().find(|field| row.get(*field).is_none()) {
                return Err(format!("Falta el campo {field} en una fila de seguimiento.").into());
            }
        }
        Ok(ids)
    }
}

/// Los plugins manuales anteriores podían recibir argumentos sin describir el esquema.
pub fn validate_saved_arguments(parameters: &Value, arguments: &Value) -> Result<()> {
    let args = arguments
        .as_object()
        .ok_or("Los argumentos deben ser un objeto JSON")?;
    if parameters
        .as_object()
        .is_some_and(|fields| fields.is_empty())
    {
        return Ok(());
    }
    validate_arguments(parameters, args)
}

pub fn validate_arguments(
    parameters: &Value,
    arguments: &serde_json::Map<String, Value>,
) -> Result<()> {
    let parameters = parameters.as_object().ok_or("Parámetros inválidos")?;
    if arguments.keys().any(|name| !parameters.contains_key(name)) {
        return Err("Los argumentos incluyen parámetros que no declara la función".into());
    }
    for (name, definition) in parameters {
        let Some(argument) = arguments.get(name) else {
            if definition["required"] != false {
                return Err(format!("Falta el argumento obligatorio {name}").into());
            }
            continue;
        };
        let valid = match definition["type"].as_str() {
            Some("integer") => argument.is_i64() || argument.is_u64(),
            Some("number") => argument.is_number(),
            Some("boolean") => argument.is_boolean(),
            Some("string") => argument.is_string(),
            _ => false,
        };
        let outside_range = argument.as_f64().is_some_and(|number| {
            definition["minimum"]
                .as_f64()
                .is_some_and(|min| number < min)
                || definition["maximum"]
                    .as_f64()
                    .is_some_and(|max| number > max)
        });
        if !valid || outside_range {
            return Err(
                format!("El argumento {name} no cumple el tipo o el rango declarado").into(),
            );
        }
    }
    Ok(())
}

pub fn checked_source(source: &str) -> Result<&str> {
    if source.trim().is_empty() || source.len() > 96 * 1024 {
        return Err("Cada función necesita un cuerpo JavaScript propio de hasta 96 KiB".into());
    }
    Ok(source)
}

pub fn valid_origin(origin: &str) -> bool {
    let Some((scheme, host)) = origin.split_once("://") else {
        return false;
    };
    matches!(scheme, "https" | "http")
        && !host.is_empty()
        && host.contains(|c: char| c.is_ascii_alphanumeric())
        && host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-.:[]".contains(&c))
}

pub fn identifier(value: &str) -> bool {
    value.len() <= 64
        && value.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

pub fn decode(data: &[u8]) -> Result<Bundle> {
    if data.len() > OUTPUT_LIMIT {
        return Err("El plugin supera el límite de 256 KiB".into());
    }
    let bundle: Bundle = serde_json::from_slice(data)
        .map_err(|_| "El manifiesto debe incluir el JavaScript de cada rutina")?;
    bundle.validate()?;
    Ok(bundle)
}

impl Bundle {
    pub fn validate(&self) -> Result<()> {
        if self.format != FORMAT
            || !identifier(&self.id)
            || !valid_origin(&self.origin)
            || self.name.trim().is_empty()
            || self.name.chars().any(char::is_control)
            || self.name.chars().count() > 100
            || self.functions.is_empty()
        {
            return Err("El manifiesto del banco es inválido".into());
        }
        let mut names = HashSet::new();
        for function in &self.functions {
            checked_source(&function.source)?;
            if let Some(m) = &function.monitoring
                && (m.fields.is_empty()
                    || m.fields.len() > 64
                    || !m.fields.contains(&m.identity_field)
                    || m.fields.iter().any(|field| !identifier(field))
                    || m.fields.iter().collect::<HashSet<_>>().len() != m.fields.len())
            {
                return Err(
                    "El seguimiento necesita campos únicos y una identidad incluida en ellos"
                        .into(),
                );
            }
            if !identifier(&function.name)
                || !names.insert(function.name.as_str())
                || function.description.trim().is_empty()
                || !function.parameters.is_object()
            {
                return Err("Hay una rutina con nombre, descripción o parámetros inválidos".into());
            }
        }
        Ok(())
    }
}

const TIMEOUT: Duration = Duration::from_secs(60);
const LIMIT: u64 = 1024 * 1024;
const METHODS: &[&str] = &[
    "navigate",
    "read",
    "snapshot",
    "find",
    "wait_for",
    "click",
    "fill",
    "press",
    "scroll",
    "hover",
    "select_option",
    "check",
    "dialog",
    "tabs",
    "history",
    "follow",
    "select_treeitem",
    "inspect_popup",
    "dblclick",
    "drag_and_drop",
];

pub const BROWSER_API: &str = include_str!("routine-browser-api.txt");

pub fn read_only_method(method: &str) -> bool {
    matches!(
        method,
        "navigate"
            | "read"
            | "snapshot"
            | "find"
            | "wait_for"
            | "scroll"
            | "tabs"
            | "history"
            | "follow"
            | "select_treeitem"
            | "inspect_popup"
    )
}

pub struct Execution {
    pub result: Value,
    pub observations: Vec<Value>,
}

#[derive(Default)]
pub struct ExecutionOptions {
    pub collect_evidence: bool,
    pub read_only: bool,
}

pub fn execute(
    browser: &Controller,
    origin: &str,
    source: &str,
    args: Value,
    context: CallContext,
    options: ExecutionOptions,
    mut activity: Option<&mut dyn FnMut(&str)>,
) -> Result<Execution> {
    context.check()?;
    checked_source(source)?;
    if !valid_origin(origin) {
        return Err("Origen del manifiesto inválido".into());
    }

    let scratch = Scratch::new()?;
    let script = scratch.0.join("runner.mjs");
    fs::write(&script, include_str!("routine-runner.mjs"))?;
    let mut child = ChildGuard(
        Command::new("deno")
            .current_dir(&scratch.0)
            .env("DENO_DIR", scratch.0.join("cache"))
            .arg("run")
            .arg("--no-config")
            .arg("--no-lock")
            .arg("--no-prompt")
            .args([
                "--no-remote",
                "--no-npm",
                "--cached-only",
                "--deny-net",
                "--deny-import",
                "--deny-read",
                "--deny-write",
                "--deny-run",
                "--deny-ffi",
                "--deny-env",
                "--deny-sys",
            ])
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    "Para probar JavaScript instala Deno 2 y déjalo disponible en PATH"
                } else {
                    "No se pudo iniciar el proceso de prueba JavaScript"
                }
            })?,
    );
    let mut input = child
        .0
        .stdin
        .take()
        .ok_or("Falta la entrada de la rutina")?;
    let stdout = child
        .0
        .stdout
        .take()
        .ok_or("Falta la salida de la rutina")?;
    serde_json::to_writer(
        &mut input,
        &json!({"source":source,"args":args,"origin":origin,"methods":METHODS}),
    )?;
    input.write_all(b"\n")?;

    let (send, receive) = mpsc::sync_channel(1);
    let worker = thread::Builder::new()
        .name("gennie-routine-output".into())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = Vec::new();
                match (&mut reader).take(LIMIT + 1).read_until(b'\n', &mut line) {
                    Ok(n) if n > 0 && n as u64 <= LIMIT => {
                        if send.send(line).is_err() {
                            break;
                        }
                    }
                    _ => break,
                }
            }
        })?;

    let start = Instant::now();
    let mut session = RoutineBrowser {
        browser,
        origin,
        scope: format!(
            "routine:{}",
            scratch.0.file_name().unwrap_or_default().to_string_lossy()
        ),
        opened: false,
    };
    let result = (|| -> Result<Execution> {
        let mut calls = 0;
        let mut observations = Vec::new();
        // Las esperas intercaladas no deben agotar la muestra antes de la última fila.
        // El presupuesto incluye los dos corchetes y las comas del arreglo JSON.
        let mut evidence_budget = 16 * 1024 - 2;
        // Reservar el árbol, los encabezados y los filtros aun cuando haya fichas largas.
        let mut grid_budget = 32 * 1024;
        let mut scope_budget = 12 * 1024;
        let mut dialog_budget = 64 * 1024;
        let mut omitted_dialogs = 0usize;
        loop {
            context.check()?;
            if start.elapsed() >= TIMEOUT {
                return Err("La rutina alcanzó el límite de 60 segundos".into());
            }
            let line = match receive.recv_timeout(Duration::from_millis(100)) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("La rutina terminó sin entregar un resultado JSON válido".into());
                }
            };
            let message: Value = serde_json::from_slice(&line)?;
            if let Some(method) = message["method"].as_str() {
                calls += 1;
                if calls > 100 {
                    return Err("La rutina alcanzó el límite de operaciones del navegador".into());
                }
                if !METHODS.contains(&method) {
                    return Err(
                        "La rutina solicitó una operación de navegador fuera del contrato".into(),
                    );
                }
                // El banco usa el inicio del envío para impedir que se repitan efectos.
                if options.read_only && !read_only_method(method) {
                    return Err(format!(
                        "La comprobación delegada solo permite operaciones de lectura. Se rechazó browser.{method} antes de enviarla al navegador."
                    ).into());
                }
                if let Some(activity) = activity.as_deref_mut() {
                    activity(&format!("browser.{method} · inició"));
                }
                let reply = session.call(method, message["args"].clone(), &context);
                if let Some(activity) = activity.as_deref_mut() {
                    let message = match &reply {
                        Ok(_) => format!("browser.{method} · respondió"),
                        Err(error) => {
                            let detail: String = error
                                .to_string()
                                .chars()
                                .filter(|c| !c.is_control() || *c == '\n')
                                .take(500)
                                .collect();
                            format!("browser.{method} · falló · {detail}")
                        }
                    };
                    activity(&message);
                }
                let reply = match reply {
                    Ok(data) => {
                        if options.collect_evidence
                            && matches!(
                                method,
                                "read"
                                    | "find"
                                    | "snapshot"
                                    | "wait_for"
                                    | "select_treeitem"
                                    | "inspect_popup"
                            )
                        {
                            let mut sample = json!({"method":method,"arguments":message["args"],"response":data});
                            let is_grid = method == "read" && message["args"]["mode"] == "grid";
                            if is_grid
                                && let Some(rows) =
                                    sample["response"]["data"]["rows"].as_array_mut()
                            {
                                for row in rows {
                                    if let Some(cells) = row["cells"].as_array_mut() {
                                        cells.retain(|cell| cell["text"] != "");
                                    }
                                }
                            }
                            // Conservar una sola copia de la misma cuadrícula dentro de una selección.
                            let redundant = is_grid
                                && observations
                                    .iter()
                                    .rev()
                                    .take_while(|v: &&Value| {
                                        v["method"] != "select_treeitem"
                                            && !(v["method"] == "inspect_popup"
                                                && v["response"]["changed"] == true)
                                    })
                                    .any(|v| v == &sample);
                            let budget = if is_grid {
                                &mut grid_budget
                            } else if method == "inspect_popup" && data["kind"] == "dialog" {
                                &mut dialog_budget
                            } else if matches!(method, "select_treeitem" | "inspect_popup")
                                || data["heading"] == true
                                || data["tree_labels"].is_array()
                            {
                                &mut scope_budget
                            } else {
                                &mut evidence_budget
                            };
                            let size =
                                sample.to_string().len() + usize::from(!observations.is_empty());
                            if !redundant && size <= *budget {
                                *budget -= size;
                                observations.push(sample);
                            } else if method == "inspect_popup" && data["kind"] == "dialog" {
                                omitted_dialogs += 1;
                            }
                        }
                        json!({"data":data})
                    }
                    Err(error) => json!({"error":error.to_string()}),
                };
                serde_json::to_writer(&mut input, &reply)?;
                input.write_all(b"\n")?;
            } else if let Some(result) = message.get("result") {
                if omitted_dialogs > 0 {
                    observations
                        .push(json!({"method":"evidence_limit","omitted_dialogs":omitted_dialogs}));
                }
                return finish_execution(result, observations);
            } else if let Some(error) = message["error"].as_str() {
                return Err(error.to_owned().into());
            } else {
                return Err("La rutina devolvió un mensaje inválido".into());
            }
        }
    })();
    drop(input);
    drop(receive);
    drop(child);
    let _ = worker.join();
    result
}

fn finish_execution(result: &Value, observations: Vec<Value>) -> Result<Execution> {
    if let Some(object) = result.as_object()
        && object.len() == 1
        && let Some(detail) = object
            .get("error")
            .or_else(|| object.get("impedimento"))
            .and_then(Value::as_str)
    {
        let detail: String = detail
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .take(300)
            .collect();
        let detail = detail.trim();
        return Err(if detail.is_empty() {
            "La rutina devolvió un error sin detalle"
        } else {
            detail
        }
        .to_owned()
        .into());
    }
    Ok(Execution {
        result: json!({"status":"ok","data":result,"executed":true}),
        observations,
    })
}

struct RoutineBrowser<'a> {
    browser: &'a Controller,
    origin: &'a str,
    scope: String,
    opened: bool,
}

impl RoutineBrowser<'_> {
    fn call(&mut self, method: &str, mut args: Value, context: &CallContext) -> Result<Value> {
        context.check()?;
        let controller = self.browser.clone();
        let schema = match method {
            "inspect_popup" => interaction_schema(
                json!({"selector":{"type":"string","minLength":1,"maxLength":1000},
                    "show_completed":{"type":"boolean"},"page_id":{"type":"string","maxLength":100}}),
                &["selector"],
            ),
            "select_treeitem" => interaction_schema(
                json!({
                    "tree":{"type":"string","minLength":1,"maxLength":1000},
                    "label":{"type":"string","minLength":1,"maxLength":300},
                    "page_id":{"type":"string","maxLength":100}
                }),
                &["tree", "label"],
            ),
            "follow" => interaction_schema(
                json!({
                    "selector":{"type":"string","minLength":1,"maxLength":1000},
                    "new_tab":{"type":"boolean"},
                    "page_id":{"type":"string","maxLength":100}
                }),
                &["selector"],
            ),
            "dblclick" => interaction_schema(
                json!({
                    "selector":{"type":"string","minLength":1,"maxLength":1000},
                    "page_id":{"type":"string","maxLength":100}
                }),
                &["selector"],
            ),
            "drag_and_drop" => interaction_schema(
                json!({
                    "source":{"type":"string","minLength":1,"maxLength":1000},
                    "destination":{"type":"string","minLength":1,"maxLength":1000},
                    "page_id":{"type":"string","maxLength":100}
                }),
                &["source", "destination"],
            ),
            _ => {
                let name = format!("browser_{method}");
                let tool = crate::tools(controller.clone())
                    .into_iter()
                    .find(|tool| tool.definition["name"] == name)
                    .ok_or("Herramienta web no disponible")?;
                tool.definition["inputSchema"].clone()
            }
        };
        crate::validate_arguments(&schema, &args)?;
        if !self.opened {
            self.browser.check_runtime()?;
            self.opened = true;
        }
        args["method"] = json!(method);
        args["scope"] = json!(self.scope);
        controller.automate_with_policy(args, context.clone(), true, Some(self.origin))
    }
}

impl Drop for RoutineBrowser<'_> {
    fn drop(&mut self) {
        if self.opened {
            let _ = self.browser.release_scope(&self.scope);
        }
    }
}

fn interaction_schema(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let dir =
            std::env::temp_dir().join(format!("gennie-routine-{}-{stamp}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    #[ignore = "Deno y Chromium reales, con un catálogo temporal en loopback"]
    fn routine_keeps_the_last_read_after_repeated_waits() -> Result<()> {
        let scratch = Scratch::new()?;
        let mut server = ChildGuard(Command::new("node")
            .args(["-e", r#"
                const server = require('node:http').createServer((_, res) => {
                    res.setHeader('content-type','text/html');
                    res.end(Array.from({length: 7}, (_, i) => '<p id="r'+i+'">dato '+i+'</p>').join(''));
                });
                server.listen(0, '127.0.0.1', () => console.log(server.address().port));
            "#])
            .stdout(Stdio::piped()).spawn()?);
        let mut port = String::new();
        BufReader::new(server.0.stdout.take().unwrap()).read_line(&mut port)?;
        let origin = format!("http://127.0.0.1:{}", port.trim().parse::<u16>()?);
        let browser = Controller::with_runtime(
            scratch.0.join("browser"),
            scratch.0.join("profile"),
            PathBuf::from(std::env::var_os("HOME").ok_or("Falta HOME")?)
                .join("Library/Application Support/Gennie/browser"),
            false,
        );
        browser.inner.enabled.store(true, Ordering::Release);
        browser.set_automation_allowed(true);
        let result = execute(
            &browser,
            &origin,
            r#"await browser.navigate({url:origin + "/"});
               const rows = [];
               for (let i=0; i<7; i++) {
                 const selector = '#r'+i;
                 await browser.wait_for({kind:"element",selector,state:"visible"});
                 rows.push((await browser.read({selector})).data);
               }
               return rows;"#,
            json!({}),
            CallContext::default(),
            ExecutionOptions {
                collect_evidence: true,
                read_only: true,
            },
            None,
        );
        browser.stop()?;
        let result = result?;
        assert_eq!(result.result["data"][6], "dato 6");
        let read_values = result
            .observations
            .iter()
            .filter(|event| event["method"] == "read")
            .map(|event| event["response"]["data"].clone())
            .collect::<Vec<_>>();
        assert_eq!(json!(read_values), result.result["data"]);
        Ok(())
    }

    #[test]
    #[ignore = "requiere el runtime local de Patchright"]
    fn routine_shares_background_browser_without_switching_mode() -> Result<()> {
        let scratch = Scratch::new()?;
        let runtime = PathBuf::from(std::env::var_os("HOME").ok_or("Falta HOME")?)
            .join("Library/Application Support/Gennie/browser");
        let browser = Controller::with_runtime(
            scratch.0.join("browser"),
            scratch.0.join("profile"),
            runtime,
            false,
        );
        browser.inner.enabled.store(true, Ordering::Release);
        browser.set_automation_allowed(true);
        let result = (|| -> Result<()> {
            let exploration = json!({"method":"open","scope":"build:fixture"});
            let before = browser.automate(exploration.clone())?;
            assert_eq!(before["background"], true);
            let mut routine = RoutineBrowser {
                browser: &browser,
                origin: "https://example.test",
                scope: "routine:fixture".into(),
                opened: false,
            };
            let tabs = routine.call("tabs", json!({"action":"list"}), &CallContext::default())?;
            assert!(tabs["page_id"].is_string());
            assert_ne!(tabs["page_id"], before["page_id"]);
            let error = routine
                .call(
                    "navigate",
                    json!({"url":"about:blank"}),
                    &CallContext::default(),
                )
                .unwrap_err();
            assert_eq!(
                error.to_string(),
                "La pestaña o el enlace está fuera del origen declarado por la rutina."
            );
            drop(routine);
            assert_eq!(browser.automate(exploration)?, before);
            Ok(())
        })();
        browser.stop()?;
        result
    }

    #[test]
    fn javascript_error_only_results_fail_before_the_bank_marks_them_executed() -> Result<()> {
        for field in ["error", "impedimento"] {
            let result = json!({(field):"La condición esperada no se cumplió dentro del plazo."});
            let outcome = finish_execution(&result, Vec::new()).err();
            assert_eq!(
                outcome.map(|err| err.to_string()).as_deref(),
                result[field].as_str()
            );
        }
        let result = json!({"items":[{"error":"Campo de un registro"}]});
        assert_eq!(
            finish_execution(&result, Vec::new())?.result["data"],
            result
        );
        let result = json!({"error":"Campo de datos","items":[]});
        assert_eq!(
            finish_execution(&result, Vec::new())?.result["data"],
            result
        );
        Ok(())
    }

    #[test]
    fn wait_for_rejects_invalid_kind_and_timeout_before_opening_browser() -> Result<()> {
        let scratch = Scratch::new()?;
        let browser = Controller::for_benchmark(
            scratch.0.join("browser"),
            scratch.0.join("profile"),
            scratch.0.join("missing-runtime"),
            gennie_db::Database::memory()?,
        )?;
        let mut session = RoutineBrowser {
            browser: &browser,
            origin: "https://example.test",
            scope: "routine:wait-test".into(),
            opened: false,
        };
        let context = CallContext::default();
        for (kind, timeout, field) in [
            ("selector", 12000, "$.kind"),
            ("selector", 8000, "$.kind"),
            ("element", 12000, "$.timeout_ms"),
        ] {
            let error = session
                .call(
                    "wait_for",
                    json!({"kind":kind,"selector":"input[name=q]","state":"visible","timeout_ms":timeout}),
                    &context,
                )
                .unwrap_err();
            assert!(error.to_string().contains(field), "{error}");
            assert!(!session.opened);
        }
        let error = session
            .call(
                "read",
                json!({"selector":".subject","mode":"html"}),
                &context,
            )
            .unwrap_err();
        assert!(error.to_string().contains("$.mode"), "{error}");
        assert!(!session.opened);
        let error = session
            .call(
                "wait_for",
                json!({"kind":"element","selector":"input[name=q]","state":"visible","timeout_ms":8000}),
                &context,
            )
            .unwrap_err();
        assert!(
            error.to_string().contains("Falta preparar Patchright"),
            "{error}"
        );
        Ok(())
    }
}
